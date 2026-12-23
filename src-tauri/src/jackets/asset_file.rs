//! 자켓이나 곡 표를 꺼내려고 여는 번들 또는 `.assets` 파일 하나.
//!
//! 번들을 통째로 풀지 않고 필요한 조각만 읽으므로 수백 MB짜리 번들에서도 바로 한 장을 꺼낸다.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::pixels::{self, Pixels};
use super::reader::Reader;

const TEXTURE_2D: i32 = 28;
const TEXT_ASSET: i32 = 49;
const MONO_BEHAVIOUR: i32 = 114;
const SPRITE: i32 = 213;

const MAX_READ: u64 = 512 * 1024 * 1024;
const CACHED_BLOCKS: usize = 16;

/// Unity에 들어 있는 공용 글자 모음. 형식 정보의 이름 위치에 맨 윗비트가 서 있으면 여기서 읽는다.
const COMMON_STRINGS: &str = "\
    AABB\0AnimationClip\0AnimationCurve\0AnimationState\0Array\0Base\0BitField\0bitset\0bool\0\
    char\0ColorRGBA\0Component\0data\0deque\0double\0dynamic_array\0FastPropertyName\0first\0\
    float\0Font\0GameObject\0Generic Mono\0GradientNEW\0GUID\0GUIStyle\0int\0list\0long long\0\
    map\0Matrix4x4f\0MdFour\0MonoBehaviour\0MonoScript\0m_ByteSize\0m_Curve\0\
    m_EditorClassIdentifier\0m_EditorHideFlags\0m_Enabled\0m_ExtensionPtr\0m_GameObject\0\
    m_Index\0m_IsArray\0m_IsStatic\0m_MetaFlag\0m_Name\0m_ObjectHideFlags\0m_PrefabInternal\0\
    m_PrefabParentObject\0m_Script\0m_StaticEditorFlags\0m_Type\0m_Version\0Object\0pair\0\
    PPtr<Component>\0PPtr<GameObject>\0PPtr<Material>\0PPtr<MonoBehaviour>\0PPtr<MonoScript>\0\
    PPtr<Object>\0PPtr<Prefab>\0PPtr<Sprite>\0PPtr<TextAsset>\0PPtr<Texture>\0PPtr<Texture2D>\0\
    PPtr<Transform>\0Prefab\0Quaternionf\0Rectf\0RectInt\0RectOffset\0second\0set\0short\0size\0\
    SInt16\0SInt32\0SInt64\0SInt8\0staticvector\0string\0TextAsset\0TextMesh\0Texture\0\
    Texture2D\0Transform\0TypelessData\0UInt16\0UInt32\0UInt64\0UInt8\0unsigned int\0\
    unsigned long long\0unsigned short\0vector\0Vector2f\0Vector3f\0Vector4f\0\
    m_ScriptingClassIdentifier\0Gradient\0Type*\0int2_storage\0int3_storage\0BoundsInt\0\
    m_CorrespondingSourceObject\0m_PrefabInstance\0m_PrefabAsset\0FileSize\0Hash128\0";

#[derive(Clone, Copy)]
struct Block {
    start: u64,
    size: usize,
    packed_start: u64,
    packed_size: usize,
    kind: u32,
}

/// 파일 자체이거나, 압축된 조각으로 나뉜 번들의 내용물.
struct Source {
    file: File,
    len: u64,
    blocks: Vec<Block>,
    cached: VecDeque<(usize, Arc<Vec<u8>>)>,
}

impl Source {
    fn read_raw(&mut self, offset: u64, size: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        out.try_reserve_exact(size)
            .map_err(|_| "파일 읽기에 필요한 메모리가 모자랍니다.".to_string())?;
        out.resize(size, 0);
        self.file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.file.read_exact(&mut out))
            .map_err(|e| format!("파일 읽기 실패: {e}"))?;
        Ok(out)
    }

    fn read(&mut self, offset: u64, size: usize) -> Result<Vec<u8>, String> {
        let end = offset
            .checked_add(size as u64)
            .filter(|end| *end <= self.len && size as u64 <= MAX_READ)
            .ok_or("자료 범위를 벗어났습니다.")?;
        if self.blocks.is_empty() {
            return self.read_raw(offset, size);
        }
        let mut out = Vec::with_capacity(size);
        let mut at = offset;
        let mut index = self
            .blocks
            .partition_point(|b| b.start + b.size as u64 <= offset);
        while at < end {
            let Block {
                start,
                size,
                packed_start,
                kind,
                ..
            } = *self.blocks.get(index).ok_or("번들 조각이 모자랍니다.")?;
            let from = (at - start) as usize;
            let take = (size - from).min((end - at) as usize);
            if kind == 0 {
                // 압축하지 않은 번들은 전체가 한 조각(수백 MB)이라 쓸 만큼만 읽는다.
                out.extend(self.read_raw(packed_start + from as u64, take)?);
            } else {
                out.extend_from_slice(&self.block(index)?[from..from + take]);
            }
            at += take as u64;
            index += 1;
        }
        Ok(out)
    }

    fn block(&mut self, index: usize) -> Result<Arc<Vec<u8>>, String> {
        if let Some((_, data)) = self.cached.iter().find(|(i, _)| *i == index) {
            return Ok(data.clone());
        }
        let Block {
            size,
            packed_start,
            packed_size,
            kind,
            ..
        } = self.blocks[index];
        let packed = self.read_raw(packed_start, packed_size)?;
        let data = Arc::new(unpack(&packed, size, kind)?);
        if self.cached.len() >= CACHED_BLOCKS {
            self.cached.pop_front();
        }
        self.cached.push_back((index, data.clone()));
        Ok(data)
    }
}

fn unpack(packed: &[u8], size: usize, kind: u32) -> Result<Vec<u8>, String> {
    if size as u64 > MAX_READ {
        return Err("번들 조각이 너무 큽니다.".into());
    }
    let data = match kind {
        0 => packed.to_vec(),
        1 => {
            // 크기 정보가 없는 LZMA 자료라 풀린 크기를 따로 알려 준다.
            let mut out = Vec::new();
            out.try_reserve_exact(size)
                .map_err(|_| "번들 조각을 풀 메모리가 모자랍니다.".to_string())?;
            let options = lzma_rs::decompress::Options {
                unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(size as u64)),
                ..Default::default()
            };
            lzma_rs::lzma_decompress_with_options(&mut &packed[..], &mut out, &options)
                .map_err(|e| format!("LZMA 풀기 실패: {e:?}"))?;
            out
        }
        2 | 3 => {
            lz4_flex::block::decompress(packed, size).map_err(|e| format!("LZ4 풀기 실패: {e}"))?
        }
        _ => return Err(format!("모르는 압축 방식입니다: {kind}")),
    };
    if data.len() != size {
        return Err("번들 조각의 크기가 맞지 않습니다.".into());
    }
    Ok(data)
}

struct Entry {
    name: String,
    offset: u64,
    size: u64,
}

struct Node {
    level: u8,
    is_array: bool,
    kind: String,
    name: String,
    size: usize,
    align: bool,
}

struct Object {
    id: i64,
    start: u64,
    size: usize,
    class: i32,
    kind: usize,
}

/// 에셋 파일 하나의 목차
struct Serialized {
    entry: usize,
    unity_major: u32,
    /// 형식마다의 칸 배치. 형식 정보가 없는 파일이면 비어 있다.
    layouts: Vec<Vec<Node>>,
    objects: Vec<Object>,
    externals: Vec<String>,
}

pub struct AssetFile {
    path: PathBuf,
    source: Source,
    entries: Vec<Entry>,
    parsed: HashMap<usize, Arc<Serialized>>,
    texture_names: Option<HashMap<String, usize>>,
}

impl AssetFile {
    pub fn open(path: &Path) -> Result<Self, String> {
        // 표준 라이브러리는 읽는 동안에도 게임이나 Steam 업데이트가 이 파일을 고치거나 지울 수 있게 연다.
        let mut file = File::open(path).map_err(|e| format!("파일 열기 실패: {e}"))?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let mut head = Vec::new();
        file.by_ref()
            .take(256)
            .read_to_end(&mut head)
            .map_err(|e| e.to_string())?;
        let mut source = Source {
            file,
            len,
            blocks: Vec::new(),
            cached: VecDeque::new(),
        };
        let entries = if head.starts_with(b"UnityFS\0") {
            read_directory(&head, &mut source)?
        } else {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            vec![Entry {
                name,
                offset: 0,
                size: len,
            }]
        };
        Ok(Self {
            path: path.to_path_buf(),
            source,
            entries,
            parsed: HashMap::new(),
            texture_names: None,
        })
    }

    /// 안에 든 에셋 파일들의 이름(`.resS`·`.resource` 제외)
    #[allow(dead_code)]
    pub fn entry_names(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| !is_resource(&e.name))
            .map(|e| e.name.clone())
            .collect()
    }

    /// 자켓을 꺼내 위아래를 바로 세우고, 짧은 변이 `short_side` 이하가 되게 줄인다. 없으면 `None`.
    /// `asset`은 [`super::JacketRef::asset`] 참고.
    pub fn read_jacket(&mut self, asset: &str, short_side: u32) -> Result<Option<Pixels>, String> {
        let Some((file, mut index)) = self.find(asset)? else {
            return Ok(None);
        };
        let typed = !file.layouts.is_empty();
        if file.objects[index].class == SPRITE {
            let data = self.object(&file, index)?;
            let texture = if typed {
                let fields = read_fields(&file.layouts[file.objects[index].kind], &data)?;
                fields.int("m_RD.texture.m_PathID").unwrap_or(0)
            } else {
                sprite_texture(&data)?
            };
            match file.objects.iter().position(|o| o.id == texture) {
                Some(found) => index = found,
                None => return Ok(None),
            }
        }
        if file.objects[index].class != TEXTURE_2D {
            return Ok(None);
        }
        let data = self.object(&file, index)?;
        let texture = if typed {
            typed_texture(&file.layouts[file.objects[index].kind], &data)?
        } else {
            untyped_texture(&data, file.unity_major)?
        };
        let Some((width, height)) = pixels::valid_size(texture.width, texture.height) else {
            return Ok(None);
        };
        let raw = if texture.inline.is_empty() {
            match self.read_stream(&texture.path, texture.offset, texture.size)? {
                Some(raw) => raw,
                None => return Ok(None),
            }
        } else {
            texture.inline
        };
        Ok(pixels::decode(&raw, width, height, texture.format)
            .map(|bgra| pixels::shrink(&bgra, width, height, short_side, true)))
    }

    /// 이름이 같은 TextAsset의 본문. 형식 정보가 없는 파일에서도 읽힌다.
    #[allow(dead_code)]
    pub fn read_text(&mut self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let file = self.main()?;
        for (index, object) in file.objects.iter().enumerate() {
            if object.class != TEXT_ASSET
                || self.object_name(&file, index)?.as_deref() != Some(name)
            {
                continue;
            }
            let data = self.object(&file, index)?;
            let mut r = Reader::new(&data);
            r.text()?;
            let length = r.count(1)?;
            return Ok(Some(r.take(length)?.to_vec()));
        }
        Ok(None)
    }

    /// MonoBehaviour들의 바이트를 머리말(28바이트) 뒤부터, 곧 이름 문자열부터 넘긴다. `visit`이 false를 돌려주면 멈춘다.
    #[allow(dead_code)]
    pub fn read_behaviours(
        &mut self,
        entry: Option<&str>,
        max_bytes: usize,
        mut visit: impl FnMut(&[u8]) -> bool,
    ) -> Result<(), String> {
        let file = match entry {
            Some(name) => match self
                .entries
                .iter()
                .position(|e| e.name.eq_ignore_ascii_case(name))
            {
                Some(index) => self.serialized(index)?,
                None => return Ok(()),
            },
            None => self.main()?,
        };
        for (index, object) in file.objects.iter().enumerate() {
            if object.class != MONO_BEHAVIOUR || object.size < 32 || object.size > max_bytes {
                continue;
            }
            let data = self.object(&file, index)?;
            if !visit(&data[28..]) {
                break;
            }
        }
        Ok(())
    }

    /// 다른 오브젝트를 가리키는 값의 파일 번호(1부터)를 파일 이름으로 바꾼다.
    #[allow(dead_code)]
    pub fn referenced_file(&mut self, entry: &str, file_id: i32) -> Option<String> {
        let index = self
            .entries
            .iter()
            .position(|e| e.name.eq_ignore_ascii_case(entry))?;
        let file = self.serialized(index).ok()?;
        let path = file
            .externals
            .get(usize::try_from(file_id).ok()?.checked_sub(1)?)?;
        Some(file_name(path).to_string())
    }

    fn main(&mut self) -> Result<Arc<Serialized>, String> {
        let index = self
            .entries
            .iter()
            .position(|e| !is_resource(&e.name))
            .ok_or("번들 안에 에셋 파일이 없습니다.")?;
        self.serialized(index)
    }

    fn serialized(&mut self, entry: usize) -> Result<Arc<Serialized>, String> {
        if let Some(found) = self.parsed.get(&entry) {
            return Ok(found.clone());
        }
        let Entry { offset, size, .. } = self.entries[entry];
        let head = self.source.read(offset, size.min(48) as usize)?;
        let metadata = Header::parse(&head)?;
        let data = self.source.read(offset, metadata.end.min(size) as usize)?;
        let parsed = Arc::new(metadata.read(&data, entry)?);
        self.parsed.insert(entry, parsed.clone());
        Ok(parsed)
    }

    fn object(&mut self, file: &Serialized, index: usize) -> Result<Vec<u8>, String> {
        let object = &file.objects[index];
        let entry = &self.entries[file.entry];
        if object
            .start
            .checked_add(object.size as u64)
            .is_none_or(|end| end > entry.size)
        {
            return Err("오브젝트가 파일 밖에 있습니다.".into());
        }
        self.source.read(entry.offset + object.start, object.size)
    }

    /// 이름이 맨 앞에 있어 전체를 읽지 않아도 된다.
    fn object_name(&mut self, file: &Serialized, index: usize) -> Result<Option<String>, String> {
        let object = &file.objects[index];
        let head = self.source.read(
            self.entries[file.entry].offset + object.start,
            object.size.min(512),
        )?;
        Ok(Reader::new(&head).text().ok())
    }

    fn find(&mut self, asset: &str) -> Result<Option<(Arc<Serialized>, usize)>, String> {
        if let Some((entry, id)) = asset
            .rsplit_once('#')
            .and_then(|(e, id)| Some((e, id.parse::<i64>().ok()?)))
        {
            let file = if entry.is_empty() {
                self.main()?
            } else {
                match self
                    .entries
                    .iter()
                    .position(|e| e.name.eq_ignore_ascii_case(entry))
                {
                    Some(index) => self.serialized(index)?,
                    None => return Ok(None),
                }
            };
            let index = file.objects.iter().position(|o| o.id == id);
            return Ok(index.map(|i| (file, i)));
        }
        let file = self.main()?;
        if asset.is_empty() {
            let index = file.objects.iter().position(|o| o.class == TEXTURE_2D);
            return Ok(index.map(|i| (file, i)));
        }
        if self.texture_names.is_none() {
            let mut names = HashMap::new();
            for (index, object) in file.objects.iter().enumerate() {
                if object.class == TEXTURE_2D {
                    if let Some(name) = self.object_name(&file, index)? {
                        names.entry(name.to_lowercase()).or_insert(index);
                    }
                }
            }
            self.texture_names = Some(names);
        }
        let index = self
            .texture_names
            .as_ref()
            .and_then(|n| n.get(&asset.to_lowercase()).copied());
        Ok(index.map(|i| (file, i)))
    }

    /// 그림은 같은 번들이나 옆의 `.resS`에 따로 있을 수 있다.
    fn read_stream(
        &mut self,
        path: &str,
        offset: u64,
        size: u64,
    ) -> Result<Option<Vec<u8>>, String> {
        let name = file_name(path);
        if name.is_empty() || size == 0 || size > MAX_READ {
            return Ok(None);
        }
        if !self.source.blocks.is_empty() {
            let Some(entry) = self
                .entries
                .iter()
                .find(|e| file_name(&e.name).eq_ignore_ascii_case(name))
            else {
                return Ok(None);
            };
            if offset.checked_add(size).is_none_or(|end| end > entry.size) {
                return Ok(None);
            }
            return self
                .source
                .read(entry.offset + offset, size as usize)
                .map(Some);
        }
        let Ok(mut file) = File::open(self.path.with_file_name(name)) else {
            return Ok(None);
        };
        let mut raw = vec![0; size as usize];
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut raw))
            .map_err(|e| format!("그림 파일 읽기 실패: {e}"))?;
        Ok(Some(raw))
    }
}

fn is_resource(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".ress") || lower.ends_with(".resource")
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// 번들의 조각 목록과 파일 목록을 읽는다.
fn read_directory(head: &[u8], source: &mut Source) -> Result<Vec<Entry>, String> {
    let mut r = Reader::big_endian(head);
    r.cstring()?; // UnityFS
    let version = r.u32()?;
    r.cstring()?;
    r.cstring()?;
    r.skip(8)?;
    let packed_size = r.u32()? as usize;
    let size = r.u32()? as usize;
    let flags = r.u32()?;
    if version >= 7 {
        r.align(16);
    }
    let header_end = r.position() as u64;
    let at_end = flags & 0x80 != 0;
    let info_at = if at_end {
        source
            .len
            .checked_sub(packed_size as u64)
            .ok_or("번들이 잘렸습니다.")?
    } else {
        header_end
    };
    if (packed_size as u64) > MAX_READ
        || info_at
            .checked_add(packed_size as u64)
            .is_none_or(|end| end > source.len)
    {
        return Err("번들이 잘렸습니다.".into());
    }
    let info = unpack(&source.read_raw(info_at, packed_size)?, size, flags & 0x3F)?;

    let mut packed_at = if at_end {
        header_end
    } else {
        header_end
            .checked_add(packed_size as u64)
            .ok_or("번들이 잘렸습니다.")?
    };
    if flags & 0x200 != 0 {
        packed_at = packed_at.next_multiple_of(16);
    }
    let mut r = Reader::big_endian(&info);
    r.skip(16)?;
    let mut at = 0u64;
    let mut blocks = Vec::new();
    for _ in 0..r.count(10)? {
        let (size, packed_size, flags) = (r.u32()?, r.u32()?, r.u16()?);
        blocks.push(Block {
            start: at,
            size: size as usize,
            packed_start: packed_at,
            packed_size: packed_size as usize,
            kind: (flags & 0x3F) as u32,
        });
        at = at
            .checked_add(size as u64)
            .ok_or("번들 크기가 넘쳤습니다.")?;
        packed_at = packed_at
            .checked_add(packed_size as u64)
            .ok_or("번들 크기가 넘쳤습니다.")?;
    }
    if packed_at > source.len || blocks.is_empty() {
        return Err("번들이 잘렸습니다.".into());
    }
    let mut entries = Vec::new();
    for _ in 0..r.count(21)? {
        let (offset, size) = (r.u64()?, r.u64()?);
        r.skip(4)?;
        let name = r.cstring()?;
        if offset.checked_add(size).is_none_or(|end| end > at) {
            return Err(format!("번들 안 파일의 위치가 이상합니다: {name}"));
        }
        entries.push(Entry { name, offset, size });
    }
    source.blocks = blocks;
    source.len = at;
    Ok(entries)
}

struct Header {
    version: u32,
    start: usize,
    end: u64,
    data: u64,
}

impl Header {
    fn parse(head: &[u8]) -> Result<Self, String> {
        let mut r = Reader::big_endian(head);
        let mut metadata = r.u32()? as u64;
        r.skip(4)?;
        let version = r.u32()?;
        let mut data = r.u32()? as u64;
        if !(17..=30).contains(&version) {
            return Err(format!("지원하지 않는 에셋 파일 판입니다: {version}"));
        }
        if r.take(4)?[0] != 0 {
            return Err("빅엔디언 에셋 파일은 읽지 않습니다.".into());
        }
        if version >= 22 {
            metadata = r.u32()? as u64;
            r.skip(8)?;
            data = r.u64()?;
            r.skip(8)?;
        }
        let start = r.position();
        let end = (start as u64)
            .checked_add(metadata)
            .ok_or("에셋 파일의 목차가 너무 큽니다.")?;
        if end > MAX_READ {
            return Err("에셋 파일의 목차가 너무 큽니다.".into());
        }
        Ok(Self {
            version,
            start,
            end,
            data,
        })
    }

    fn read(&self, data: &[u8], entry: usize) -> Result<Serialized, String> {
        let mut r = Reader::new(data);
        r.skip(self.start)?;
        let unity = r.cstring()?;
        r.skip(4)?;
        let typed = r.u8()? != 0;
        let mut classes = Vec::new();
        let mut layouts = Vec::new();
        for _ in 0..r.count(20)? {
            classes.push(self.read_type(&mut r, typed, &mut layouts)?);
        }
        let mut objects = Vec::new();
        for _ in 0..r.count(20)? {
            r.align(4);
            let id = r.i64()?;
            let start = if self.version >= 22 {
                r.u64()?
            } else {
                r.u32()? as u64
            };
            let size = r.u32()? as usize;
            let kind = r.u32()? as usize;
            let class = *classes
                .get(kind)
                .ok_or("오브젝트의 형식 번호가 이상합니다.")?;
            let abs_start = self
                .data
                .checked_add(start)
                .ok_or("오브젝트 위치가 넘쳤습니다.")?;
            objects.push(Object {
                id,
                start: abs_start,
                size,
                class,
                kind,
            });
        }
        for _ in 0..r.count(12)? {
            r.skip(4)?;
            r.align(4);
            r.skip(8)?;
        }
        let mut externals = Vec::new();
        for _ in 0..r.count(22)? {
            r.cstring()?;
            r.skip(16 + 4)?;
            externals.push(r.cstring()?);
        }
        Ok(Serialized {
            entry,
            unity_major: unity
                .split('.')
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            layouts,
            objects,
            externals,
        })
    }

    fn read_type(
        &self,
        r: &mut Reader,
        typed: bool,
        layouts: &mut Vec<Vec<Node>>,
    ) -> Result<i32, String> {
        let class = r.i32()?;
        r.skip(1 + 2)?;
        if class == MONO_BEHAVIOUR {
            r.skip(16)?;
        }
        r.skip(16)?;
        if !typed {
            return Ok(class);
        }
        let node_size = if self.version >= 19 { 32 } else { 24 };
        let count = r.count(node_size)?;
        let text_size = r.count(1)?;
        let nodes = r.take(count * node_size)?;
        let texts = r.take(text_size)?;
        let mut layout = Vec::with_capacity(count);
        for raw in nodes.chunks_exact(node_size) {
            let mut n = Reader::new(raw);
            n.skip(2)?;
            let (level, flags) = (n.u8()?, n.u8()?);
            let (kind, name) = (n.u32()?, n.u32()?);
            let size = n.i32()?;
            n.skip(4)?;
            let meta = n.u32()?;
            layout.push(Node {
                level,
                is_array: flags & 1 != 0,
                kind: node_text(texts, kind),
                name: node_text(texts, name),
                size: usize::try_from(size).unwrap_or(0),
                align: meta & 0x4000 != 0,
            });
        }
        layouts.push(layout);
        if self.version >= 21 {
            let dependencies = r.count(4)?;
            r.skip(dependencies * 4)?;
        }
        Ok(class)
    }
}

fn node_text(texts: &[u8], at: u32) -> String {
    let (bytes, at) = if at & 0x8000_0000 != 0 {
        (COMMON_STRINGS.as_bytes(), (at & 0x7FFF_FFFF) as usize)
    } else {
        (texts, at as usize)
    };
    let tail = bytes.get(at..).unwrap_or_default();
    let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
    String::from_utf8_lossy(&tail[..end]).into_owned()
}

enum Field {
    Int(i64),
    Text(String),
    Bytes(Vec<u8>),
}

#[derive(Default)]
struct Fields(HashMap<String, Field>);

impl Fields {
    fn int(&self, name: &str) -> Option<i64> {
        match self.0.get(name) {
            Some(Field::Int(v)) => Some(*v),
            _ => None,
        }
    }
}

/// 형식 정보대로 읽어 배열 안에 있지 않은 칸만 `m_RD.texture.m_PathID` 같은 이름으로 모은다.
fn read_fields(nodes: &[Node], data: &[u8]) -> Result<Fields, String> {
    let mut fields = Fields::default();
    let mut r = Reader::new(data);
    if !nodes.is_empty() {
        read_node(nodes, 0, "", &mut r, Some(&mut fields), 0)?;
    }
    Ok(fields)
}

fn children_end(nodes: &[Node], at: usize) -> usize {
    nodes[at + 1..]
        .iter()
        .position(|n| n.level <= nodes[at].level)
        .map_or(nodes.len(), |n| at + 1 + n)
}

fn read_node(
    nodes: &[Node],
    at: usize,
    path: &str,
    r: &mut Reader,
    mut out: Option<&mut Fields>,
    depth: usize,
) -> Result<(), String> {
    if depth > 64 {
        return Err("형식 정보가 너무 깊습니다.".into());
    }
    let node = &nodes[at];
    let end = children_end(nodes, at);
    if node.kind == "string" {
        let text = r.text()?;
        if let Some(out) = out {
            out.0.insert(path.to_string(), Field::Text(text));
        }
        return Ok(());
    }
    if node.is_array || node.kind == "TypelessData" {
        // 배열은 개수 칸과 원소 칸을 자식으로 둔다.
        let item = at + 2;
        if item >= end {
            return Err("배열의 원소 형식이 없습니다.".into());
        }
        let plain =
            children_end(nodes, item) == item + 1 && !nodes[item].align && nodes[item].size > 0;
        if plain {
            let size = nodes[item].size;
            let count = r.count(size)?;
            let bytes = r.take(count * size)?;
            if let (Some(out), 1) = (out, size) {
                out.0.insert(path.to_string(), Field::Bytes(bytes.to_vec()));
            }
        } else {
            for _ in 0..r.count(1)? {
                read_node(nodes, item, path, r, None, depth + 1)?;
            }
        }
    } else if end == at + 1 {
        let bytes = r.take(node.size)?;
        if let (Some(out), 1..=8) = (out, node.size) {
            let mut value = [0; 8];
            value[..node.size].copy_from_slice(bytes);
            let shift = 64 - node.size * 8;
            out.0.insert(
                path.to_string(),
                Field::Int((i64::from_le_bytes(value) << shift) >> shift),
            );
        }
    } else {
        let mut child = at + 1;
        while child < end {
            // vector·map은 이름이 "Array"인 칸 하나로 싸여 있어 바깥 이름을 그대로 쓴다.
            let name = &nodes[child].name;
            let inner = match (path.is_empty(), name.as_str()) {
                (_, "Array") => path.to_string(),
                (true, _) => name.clone(),
                (false, _) => format!("{path}.{name}"),
            };
            read_node(nodes, child, &inner, r, out.as_deref_mut(), depth + 1)?;
            child = children_end(nodes, child);
        }
    }
    if node.align {
        r.align(4);
    }
    Ok(())
}

struct Texture {
    width: i64,
    height: i64,
    format: i32,
    inline: Vec<u8>,
    path: String,
    offset: u64,
    size: u64,
}

fn typed_texture(nodes: &[Node], data: &[u8]) -> Result<Texture, String> {
    let mut fields = read_fields(nodes, data)?;
    let int = |name: &str| fields.int(name).unwrap_or(0);
    let (width, height, format) = (
        int("m_Width"),
        int("m_Height"),
        int("m_TextureFormat") as i32,
    );
    let (offset, size) = (
        int("m_StreamData.offset").max(0) as u64,
        int("m_StreamData.size").max(0) as u64,
    );
    let path = match fields.0.remove("m_StreamData.path") {
        Some(Field::Text(path)) => path,
        _ => String::new(),
    };
    let inline = match fields.0.remove("image data") {
        Some(Field::Bytes(bytes)) => bytes,
        _ => Vec::new(),
    };
    Ok(Texture {
        width,
        height,
        format,
        inline,
        path,
        offset,
        size,
    })
}

/// 형식 정보가 없는 Texture2D를 칸 순서대로 직접 읽는다(Unity 2022.2 이후).
fn untyped_texture(data: &[u8], unity_major: u32) -> Result<Texture, String> {
    let mut r = Reader::new(data);
    r.text()?; // m_Name
    if unity_major < 6000 {
        r.skip(4)?; // m_ForcedFallbackFormat (Unity 6에서 없어졌다)
    }
    r.skip(4)?; // m_DownscaleFallback, m_IsAlphaChannelOptional
    let (width, height) = (r.i32()? as i64, r.i32()? as i64);
    r.skip(8)?; // m_CompleteImageSize, m_MipsStripped
    let format = r.i32()?;
    r.skip(8)?; // m_MipCount, m_IsReadable·m_IsPreProcessed·m_IgnoreMipmapLimit
    r.text()?; // m_MipmapLimitGroupName
    r.skip(8 + 8 + 24 + 8)?; // 스트리밍 밉맵, 이미지 수·차원, GLTextureSettings, 라이트맵·색 공간
    let blob = r.count(1)?;
    r.skip(blob)?;
    r.align(4);
    let inline = r.count(1)?;
    let inline = r.take(inline)?.to_vec();
    r.align(4);
    let (offset, size) = (r.u64()?, r.u32()? as u64);
    let path = r.text()?;
    Ok(Texture {
        width,
        height,
        format,
        inline,
        path,
        offset,
        size,
    })
}

/// 형식 정보가 없는 Sprite에서 원본 텍스처의 PathId를 읽는다. 다른 파일의 텍스처면 0.
fn sprite_texture(data: &[u8]) -> Result<i64, String> {
    let mut r = Reader::new(data);
    r.text()?; // m_Name
    r.skip(16 + 8 + 16 + 4 + 8 + 4)?; // m_Rect, m_Offset, m_Border, m_PixelsToUnits, m_Pivot, m_Extrude
    r.skip(1)?; // m_IsPolygon
    r.align(4);
    r.skip(16 + 8)?; // m_RenderDataKey
    for _ in 0..r.count(4)? {
        r.text()?; // m_AtlasTags
    }
    r.skip(12)?; // m_SpriteAtlas
    let (file, id) = r.pointer()?; // m_RD.texture
    Ok(if file == 0 { id } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(level: u8, kind: &str, name: &str, size: usize, is_array: bool, align: bool) -> Node {
        Node {
            level,
            is_array,
            kind: kind.into(),
            name: name.into(),
            size,
            align,
        }
    }

    #[test]
    fn common_strings_match_unity_offsets() {
        let text = |at: u32| node_text(b"own\0name\0", at | 0x8000_0000);
        assert_eq!(text(0), "AABB");
        assert_eq!(text(427), "m_Name");
        assert_eq!(text(840), "string");
        assert_eq!(text(894), "TypelessData");
        assert_eq!(text(1161), "Hash128");
        assert_eq!(node_text(b"own\0name\0", 4), "name");
    }

    #[test]
    fn typed_fields_skip_arrays_and_keep_nested_names() {
        let nodes = [
            node(0, "Texture2D", "Base", 0, false, false),
            node(1, "string", "m_Name", 0, false, false),
            node(2, "Array", "Array", 0, true, true),
            node(3, "int", "size", 4, false, false),
            node(3, "char", "data", 1, false, false),
            node(1, "vector", "m_List", 0, false, false),
            node(2, "Array", "Array", 0, true, false),
            node(3, "int", "size", 4, false, false),
            node(3, "PPtr<Object>", "data", 0, false, false),
            node(4, "int", "m_FileID", 4, false, false),
            node(4, "SInt64", "m_PathID", 8, false, false),
            node(1, "bool", "m_Flag", 1, false, true),
            node(1, "StreamingInfo", "m_StreamData", 0, false, false),
            node(2, "UInt32", "size", 4, false, false),
            node(2, "SInt64", "offset", 8, false, false),
            node(1, "TypelessData", "image data", 0, true, true),
            node(2, "int", "size", 4, false, false),
            node(2, "UInt8", "data", 1, false, false),
        ];
        let mut data = Vec::new();
        data.extend(3i32.to_le_bytes());
        data.extend(b"abc\0");
        data.extend(1i32.to_le_bytes());
        data.extend([9; 12]);
        data.extend([1, 0, 0, 0]);
        data.extend(77u32.to_le_bytes());
        data.extend((-5i64).to_le_bytes());
        data.extend(2i32.to_le_bytes());
        data.extend([7, 8, 0, 0]);

        let fields = read_fields(&nodes, &data).unwrap();

        assert!(matches!(fields.0.get("m_Name"), Some(Field::Text(t)) if t == "abc"));
        assert_eq!(fields.int("m_Flag"), Some(1));
        assert_eq!(fields.int("m_StreamData.size"), Some(77));
        assert_eq!(fields.int("m_StreamData.offset"), Some(-5));
        assert!(matches!(fields.0.get("image data"), Some(Field::Bytes(b)) if b == &[7, 8]));
        assert_eq!(fields.0.len(), 5);
        assert!(read_fields(&nodes, &data[..20]).is_err());
    }

    #[test]
    fn broken_files_are_errors() {
        let dir = std::env::temp_dir().join(format!("hwa-asset-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, bytes) in [
            ("empty", &b""[..]),
            ("short.bundle", b"UnityFS\0\0\0\0\x08x"),
            ("zero.assets", &[0u8; 64]),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let read = AssetFile::open(&path)
                .and_then(|mut f| f.read_jacket("", 112).map(|p| p.is_some()));
            assert!(read.is_err(), "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn blocks_are_joined_across_edges() {
        let path = std::env::temp_dir().join(format!("hwa-blocks-{}", std::process::id()));
        let packed = lz4_flex::block::compress(b"def");
        std::fs::write(&path, [b"abcgh", packed.as_slice()].concat()).unwrap();
        let block = |start, size, packed_start, packed_size, kind| Block {
            start,
            size,
            packed_start,
            packed_size,
            kind,
        };
        let mut source = Source {
            file: File::open(&path).unwrap(),
            len: 8,
            blocks: vec![
                block(0, 3, 0, 3, 0),
                block(3, 3, 5, packed.len(), 2),
                block(6, 2, 3, 2, 0),
            ],
            cached: VecDeque::new(),
        };
        assert_eq!(source.read(1, 6).unwrap(), b"bcdefg");
        assert_eq!(source.read(3, 3).unwrap(), b"def");
        assert_eq!(source.read(8, 0).unwrap(), b"");
        assert!(source.read(5, 4).is_err());
        drop(source);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn v22_object_offset_overflow_is_rejected() {
        let mut data = Vec::new();
        data.extend([0u8; 48]); // header placeholder (version 22)
        data.extend(b"2022.3.0f1\0");
        data.extend(0u32.to_le_bytes()); // target platform
        data.push(0); // enable type tree = false
        data.extend(1i32.to_le_bytes()); // type count
        data.extend(28i32.to_le_bytes()); // class id
        data.extend([0u8; 3]); // stripped + script type idx
        data.extend([0u8; 16]); // type hash
        data.extend(1i32.to_le_bytes()); // object count
        data.resize(data.len().next_multiple_of(4), 0);
        data.extend(1i64.to_le_bytes()); // path id
        data.extend(10u64.to_le_bytes()); // byte start
        data.extend(4u32.to_le_bytes()); // byte size
        data.extend(0u32.to_le_bytes()); // type index
        let header = Header {
            version: 22,
            start: 48,
            end: data.len() as u64,
            data: u64::MAX - 4,
        };
        assert!(header.read(&data, 0).is_err());
    }
}
