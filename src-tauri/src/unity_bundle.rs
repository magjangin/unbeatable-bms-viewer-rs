use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

pub const CLASS_TEXT_ASSET: i32 = 49;
pub const CLASS_MONO_BEHAVIOUR: i32 = 114;

/// Unity 내장 CommonString 테이블 (offset & 0x8000_0000 일 때 사용)
fn common_string(offset: u32) -> &'static str {
    match offset {
        0 => "AABB",
        5 => "AnimationClip",
        19 => "AnimationCurve",
        34 => "AnimationState",
        49 => "Array",
        55 => "Base",
        60 => "BitField",
        69 => "bitset",
        76 => "bool",
        81 => "char",
        86 => "ColorRGBA",
        96 => "Component",
        106 => "data",
        111 => "deque",
        117 => "double",
        124 => "dynamic_array",
        138 => "FastPropertyName",
        155 => "first",
        161 => "float",
        167 => "Font",
        172 => "GameObject",
        183 => "Generic Mono",
        196 => "GradientNEW",
        208 => "GUID",
        213 => "GUIStyle",
        222 => "int",
        226 => "list",
        231 => "long long",
        241 => "map",
        245 => "Matrix4x4f",
        256 => "MdFour",
        263 => "MonoBehaviour",
        277 => "MonoScript",
        288 => "m_ByteSize",
        299 => "m_Curve",
        307 => "m_EditorClassIdentifier",
        331 => "m_EditorHideFlags",
        349 => "m_Enabled",
        359 => "m_ExtensionPtr",
        374 => "m_GameObject",
        387 => "m_Index",
        395 => "m_IsArray",
        405 => "m_IsStatic",
        416 => "m_MetaFlag",
        427 => "m_Name",
        434 => "m_ObjectHideFlags",
        452 => "m_PrefabInternal",
        469 => "m_PrefabParentObject",
        490 => "m_Script",
        499 => "m_StaticEditorFlags",
        519 => "m_Type",
        526 => "m_Version",
        536 => "Object",
        543 => "pair",
        548 => "PPtr<Component>",
        564 => "PPtr<GameObject>",
        581 => "PPtr<Material>",
        596 => "PPtr<MonoBehaviour>",
        616 => "PPtr<MonoScript>",
        633 => "PPtr<Object>",
        646 => "PPtr<Prefab>",
        659 => "PPtr<Sprite>",
        672 => "PPtr<TextAsset>",
        688 => "PPtr<Texture>",
        702 => "PPtr<Texture2D>",
        718 => "PPtr<Transform>",
        734 => "Prefab",
        741 => "Quaternionf",
        753 => "Rectf",
        759 => "RectInt",
        767 => "RectOffset",
        778 => "second",
        785 => "set",
        789 => "short",
        795 => "size",
        800 => "SInt16",
        807 => "SInt32",
        814 => "SInt64",
        821 => "SInt8",
        827 => "staticvector",
        840 => "string",
        847 => "TextAsset",
        857 => "TextMesh",
        866 => "Texture",
        874 => "Texture2D",
        884 => "Transform",
        894 => "TypelessData",
        907 => "UInt16",
        914 => "UInt32",
        921 => "UInt64",
        928 => "UInt8",
        934 => "unsigned int",
        947 => "unsigned long long",
        966 => "unsigned short",
        981 => "vector",
        988 => "Vector2f",
        997 => "Vector3f",
        1006 => "Vector4f",
        1015 => "m_ScriptingClassIdentifier",
        1042 => "Gradient",
        1051 => "Type*",
        1057 => "int2_storage",
        1070 => "int3_storage",
        1083 => "BoundsInt",
        1093 => "m_CorrespondingSourceObject",
        1121 => "m_PrefabInstance",
        1138 => "m_PrefabAsset",
        1152 => "FileSize",
        1161 => "Hash128",
        _ => "",
    }
}

struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
    big_endian: bool,
}

impl<'a> BinReader<'a> {
    fn new(data: &'a [u8], big_endian: bool) -> Self {
        Self {
            data,
            pos: 0,
            big_endian,
        }
    }

    fn align4(&mut self) {
        let rem = self.pos & 3;
        if rem != 0 {
            self.pos = (self.pos + (4 - rem)).min(self.data.len());
        }
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.pos.checked_add(n).is_none_or(|e| e > self.data.len()) {
            return Err(format!(
                "바이너리 EOF: pos={} need={} len={}",
                self.pos,
                n,
                self.data.len()
            ));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8, String> {
        Ok(self.read_u8()? as i8)
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let b = self.read_bytes(2)?;
        Ok(if self.big_endian {
            u16::from_be_bytes([b[0], b[1]])
        } else {
            u16::from_le_bytes([b[0], b[1]])
        })
    }

    fn read_i16(&mut self) -> Result<i16, String> {
        Ok(self.read_u16()? as i16)
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let b = self.read_bytes(4)?;
        Ok(if self.big_endian {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        })
    }

    fn read_i32(&mut self) -> Result<i32, String> {
        Ok(self.read_u32()? as i32)
    }

    /// 개수 필드(i32)를 읽고, 음수이거나 남은 바이트로 담을 수 없는 값이면 오류를 돌려준다.
    /// (손상된 파일의 거대한 개수가 `Vec::with_capacity`에서 프로세스를 중단시키지 않도록)
    fn read_count_i32(&mut self, min_elem_size: usize, what: &str) -> Result<usize, String> {
        let raw = self.read_i32()?;
        if raw < 0 {
            return Err(format!("{what} 개수가 음수입니다: {raw}"));
        }
        self.check_count(raw as usize, min_elem_size, what)
    }

    /// 개수 필드(u32)를 읽고 남은 바이트 기준으로 검증한다.
    fn read_count_u32(&mut self, min_elem_size: usize, what: &str) -> Result<usize, String> {
        let raw = self.read_u32()? as usize;
        self.check_count(raw, min_elem_size, what)
    }

    fn check_count(&self, count: usize, min_elem_size: usize, what: &str) -> Result<usize, String> {
        let remaining = self.data.len().saturating_sub(self.pos);
        match count.checked_mul(min_elem_size.max(1)) {
            Some(need) if need <= remaining => Ok(count),
            _ => Err(format!(
                "{what} 개수가 남은 데이터보다 큽니다: {count} (남은 {remaining} 바이트)"
            )),
        }
    }

    fn read_u64(&mut self) -> Result<u64, String> {
        let b = self.read_bytes(8)?;
        Ok(if self.big_endian {
            u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
        } else {
            u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
        })
    }

    fn read_i64(&mut self) -> Result<i64, String> {
        Ok(self.read_u64()? as i64)
    }

    fn read_f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    fn read_f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_bits(self.read_u64()?))
    }

    fn read_cstring(&mut self) -> Result<String, String> {
        let start = self.pos;
        while self.pos < self.data.len() && self.data[self.pos] != 0 {
            self.pos += 1;
        }
        let s = String::from_utf8_lossy(&self.data[start..self.pos]).to_string();
        if self.pos < self.data.len() {
            self.pos += 1;
        }
        Ok(s)
    }
}

const MAX_COMP_BLOCK_UNCOMP: usize = 512 * 1024 * 1024;
const MAX_TYPE_TREE_DEPTH: usize = 128;

fn decompress_block(
    compressed: &[u8],
    uncompressed_size: usize,
    comp_type: u32,
) -> Result<Vec<u8>, String> {
    match comp_type {
        0 => Ok(compressed.to_vec()),
        1 => {
            // UnityFS LZMA 블록은 5바이트 props 뒤에 바로 원시 스트림이 오고, .lzma 파일 헤더의
            // 8바이트 압축 해제 크기 필드가 없다. 크기는 블록 정보에서 받은 값을 넘겨준다.
            if compressed.len() < 5 {
                return Err(format!(
                    "LZMA 블록이 너무 짧습니다: {} 바이트 (최소 5바이트 props 필요)",
                    compressed.len()
                ));
            }
            if uncompressed_size > MAX_COMP_BLOCK_UNCOMP {
                return Err(format!(
                    "LZMA 블록 크기가 상한을 초과했습니다: {uncompressed_size} 바이트"
                ));
            }
            let mut out = Vec::new();
            out.try_reserve_exact(uncompressed_size).map_err(|e| {
                format!("LZMA 출력 버퍼 할당 실패 ({uncompressed_size} 바이트): {e}")
            })?;
            let mut cursor = Cursor::new(compressed);
            let options = lzma_rs::decompress::Options {
                unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(
                    uncompressed_size as u64,
                )),
                ..Default::default()
            };
            lzma_rs::lzma_decompress_with_options(&mut cursor, &mut out, &options)
                .map_err(|e| format!("LZMA 압축 해제 실패: {e}"))?;
            if out.len() != uncompressed_size {
                return Err(format!(
                    "LZMA 압축 해제 크기 불일치: {} / {uncompressed_size}",
                    out.len()
                ));
            }
            Ok(out)
        }
        // LZ4 최대 압축률(약 255:1)과 상한(512 MiB)을 넘는 크기는 손상된 블록 정보로 보고 거부한다.
        2 | 3
            if uncompressed_size > MAX_COMP_BLOCK_UNCOMP
                || uncompressed_size > compressed.len().saturating_mul(255).saturating_add(64) =>
        {
            Err(format!(
                "LZ4 블록 크기가 비정상입니다: {} → {uncompressed_size}",
                compressed.len()
            ))
        }
        2 | 3 => lz4_flex::block::decompress(compressed, uncompressed_size)
            .map_err(|e| format!("LZ4 압축 해제 실패: {e}")),
        other => Err(format!("지원하지 않는 UnityFS 압축 방식: {other}")),
    }
}

#[derive(Debug, Clone)]
pub struct BundleEntry {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

pub struct UnityBundle {
    pub data: Vec<u8>,
    pub entries: Vec<BundleEntry>,
}

impl UnityBundle {
    /// SerializedFile 영역만 필요한 경우 대용량 `.resS`/`.resource`를 디스크에서 읽지 않고 스트리밍 오픈
    pub fn open_assets_only(path: &Path) -> Result<Self, String> {
        let mut file =
            File::open(path).map_err(|e| format!("번들 열기 실패 ({}): {e}", path.display()))?;
        let file_len_u64 = file
            .metadata()
            .map_err(|e| format!("번들 메타데이터 실패: {e}"))?
            .len();
        let file_len = usize::try_from(file_len_u64)
            .map_err(|_| "번들 크기가 메모리 주소 범위를 초과했습니다.".to_string())?;

        let head_len = file_len.min(512);
        let mut head = vec![0u8; head_len];
        file.read_exact(&mut head)
            .map_err(|e| format!("번들 헤더 읽기 실패: {e}"))?;

        let mut r = BinReader::new(&head, true);
        let sig = r.read_cstring()?;
        if sig != "UnityFS" {
            return Err(format!("UnityFS 시그니처가 아닙니다: {sig}"));
        }
        let format_ver = r.read_u32()?;
        let _unity_ver = r.read_cstring()?;
        let _unity_rev = r.read_cstring()?;
        let _bundle_size = r.read_i64()?;
        let comp_info_size = r.read_u32()? as usize;
        let uncomp_info_size = r.read_u32()? as usize;
        let flags = r.read_u32()?;

        if format_ver >= 7 {
            let rem = r.pos & 15;
            if rem != 0 {
                r.pos = r
                    .pos
                    .checked_add(16 - rem)
                    .ok_or("번들 헤더 정렬 오프셋이 오버플로되었습니다.")?;
            }
        }

        let header_end = r.pos;
        if header_end > file_len {
            return Err("번들 헤더가 파일보다 큽니다.".into());
        }
        let comp_type = flags & 0x3F;
        let info_at_end = (flags & 0x80) != 0;

        let (info_offset, blocks_start) = if info_at_end {
            if file_len < comp_info_size || file_len - comp_info_size < header_end {
                return Err("번들 블록 정보 영역이 잘렸거나 헤더와 겹칩니다.".into());
            }
            (file_len - comp_info_size, header_end)
        } else {
            let info_end = header_end
                .checked_add(comp_info_size)
                .ok_or("번들 블록 정보 오프셋이 오버플로되었습니다.")?;
            if info_end > file_len {
                return Err("번들 헤더 블록 정보가 잘렸습니다.".into());
            }
            (header_end, info_end)
        };

        file.seek(SeekFrom::Start(info_offset as u64))
            .map_err(|e| format!("블록 정보 시크 실패: {e}"))?;
        let mut info_comp = Vec::new();
        info_comp
            .try_reserve_exact(comp_info_size)
            .map_err(|e| format!("블록 정보 버퍼 할당 실패: {e}"))?;
        info_comp.resize(comp_info_size, 0);
        file.read_exact(&mut info_comp)
            .map_err(|e| format!("블록 정보 읽기 실패: {e}"))?;

        let info_bytes = decompress_block(&info_comp, uncomp_info_size, comp_type)?;
        let mut ir = BinReader::new(&info_bytes, true);
        let _hash = ir.read_bytes(16)?;
        let block_count = ir.read_count_u32(10, "블록")?;
        let mut blocks = Vec::with_capacity(block_count);
        let mut total_uncomp = 0usize;
        for _ in 0..block_count {
            let u_sz = ir.read_u32()? as usize;
            let c_sz = ir.read_u32()? as usize;
            let b_flags = ir.read_u16()?;
            total_uncomp = total_uncomp
                .checked_add(u_sz)
                .ok_or("번들 압축 해제 총 크기가 오버플로되었습니다.")?;
            blocks.push((u_sz, c_sz, (b_flags & 0x3F) as u32));
        }

        let dir_count = ir.read_count_u32(21, "디렉터리 엔트리")?;
        let mut entries = Vec::with_capacity(dir_count);
        for _ in 0..dir_count {
            let offset = ir.read_u64()?;
            let size = ir.read_u64()?;
            let _e_flags = ir.read_u32()?;
            let name = ir.read_cstring()?;
            entries.push(BundleEntry { name, offset, size });
        }

        let needed_end: usize = entries
            .iter()
            .find(|e| {
                let l = e.name.to_ascii_lowercase();
                !l.ends_with(".ress") && !l.ends_with(".resource")
            })
            .and_then(|e| e.offset.checked_add(e.size))
            .and_then(|end| usize::try_from(end).ok())
            .unwrap_or(total_uncomp);

        let mut cur = blocks_start;
        if (flags & 0x200) != 0 {
            let rem = cur & 15;
            if rem != 0 {
                cur = cur
                    .checked_add(16 - rem)
                    .ok_or("데이터 블록 정렬 오프셋이 오버플로되었습니다.")?;
            }
        }
        if cur > file_len {
            return Err("데이터 블록 시작 오프셋이 파일 범위를 초과했습니다.".into());
        }
        file.seek(SeekFrom::Start(cur as u64))
            .map_err(|e| format!("데이터 블록 시크 실패: {e}"))?;

        let mut data = Vec::new();
        data.try_reserve(needed_end.min(total_uncomp))
            .map_err(|e| format!("번들 데이터 버퍼 할당 실패: {e}"))?;
        let mut comp_buf = Vec::new();
        for (u_sz, c_sz, b_comp) in blocks {
            if data.len() >= needed_end {
                break;
            }
            let next_cur = cur
                .checked_add(c_sz)
                .ok_or("데이터 블록 오프셋이 오버플로되었습니다.")?;
            if next_cur > file_len {
                return Err(format!(
                    "데이터 블록 크기가 파일 범위를 초과합니다: {next_cur} > {file_len}"
                ));
            }
            cur = next_cur;
            if comp_buf.capacity() < c_sz {
                comp_buf
                    .try_reserve(c_sz - comp_buf.len())
                    .map_err(|e| format!("압축 블록 버퍼 할당 실패: {e}"))?;
            }
            comp_buf.resize(c_sz, 0);
            file.read_exact(&mut comp_buf)
                .map_err(|e| format!("번들 데이터 블록 읽기 실패: {e}"))?;
            let decomp = decompress_block(&comp_buf, u_sz, b_comp)?;
            data.try_reserve(decomp.len())
                .map_err(|e| format!("번들 데이터 버퍼 확장 실패: {e}"))?;
            data.extend_from_slice(&decomp);
        }

        Ok(Self { data, entries })
    }

    pub fn entry_bytes(&self, entry: &BundleEntry) -> Option<&[u8]> {
        let start = usize::try_from(entry.offset).ok()?;
        let len = usize::try_from(entry.size).ok()?;
        let end = start.checked_add(len)?;
        self.data.get(start..end)
    }

    /// `.resS` / `.resource`가 아닌 첫 SerializedFile 엔트리 반환
    pub fn main_assets_entry(&self) -> Option<&BundleEntry> {
        self.entries.iter().find(|e| {
            let lower = e.name.to_ascii_lowercase();
            !lower.ends_with(".ress") && !lower.ends_with(".resource")
        })
    }

    #[allow(dead_code)]
    pub fn find_resource_bytes(&self, source_path: &str, offset: u64, size: u64) -> Option<&[u8]> {
        let file_name = source_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(source_path);
        let entry = self
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(file_name))
            .or_else(|| {
                self.entries.iter().find(|e| {
                    let l = e.name.to_ascii_lowercase();
                    l.ends_with(".ress") || l.ends_with(".resource")
                })
            })?;
        let base = self.entry_bytes(entry)?;
        let start = usize::try_from(offset).ok()?;
        let len = usize::try_from(size).ok()?;
        let end = start.checked_add(len)?;
        base.get(start..end)
    }
}

#[derive(Debug, Clone)]
pub struct TypeTreeNode {
    pub level: u8,
    pub type_name: String,
    pub field_name: String,
    pub meta_flag: u32,
}

#[derive(Debug, Clone)]
pub struct SerializedType {
    pub class_id: i32,
    pub nodes: Vec<TypeTreeNode>,
}

#[derive(Debug, Clone)]
pub struct ObjectInfo {
    pub path_id: i64,
    pub byte_start: usize,
    pub byte_size: usize,
    pub type_id: usize,
    pub class_id: i32,
}

#[derive(Debug, Clone)]
pub enum AssetValue {
    #[allow(dead_code)]
    Bool(bool),
    Int(i64),
    UInt(u64),
    #[allow(dead_code)]
    Float(f64),
    String(String),
    Bytes(Vec<u8>),
    #[allow(dead_code)]
    Array(Vec<AssetValue>),
    Object(HashMap<String, AssetValue>),
}

impl AssetValue {
    pub fn get(&self, key: &str) -> Option<&AssetValue> {
        match self {
            AssetValue::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            AssetValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            AssetValue::Int(v) => Some(*v),
            AssetValue::UInt(v) => Some(*v as i64),
            AssetValue::Float(v) => Some(*v as i64),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            AssetValue::UInt(v) => Some(*v),
            AssetValue::Int(v) if *v >= 0 => Some(*v as u64),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            AssetValue::Bytes(b) => Some(b.as_slice()),
            AssetValue::String(s) => Some(s.as_bytes()),
            _ => None,
        }
    }
}

pub struct SerializedFile<'a> {
    data: &'a [u8],
    big_endian: bool,
    pub types: Vec<SerializedType>,
    pub objects: Vec<ObjectInfo>,
}

fn resolve_tt_str(buf: &[u8], offset: u32) -> String {
    if (offset & 0x8000_0000) != 0 {
        return common_string(offset & 0x7FFF_FFFF).to_string();
    }
    let idx = offset as usize;
    if idx >= buf.len() {
        return String::new();
    }
    let end = buf[idx..]
        .iter()
        .position(|&b| b == 0)
        .map(|p| idx + p)
        .unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[idx..end]).to_string()
}

impl<'a> SerializedFile<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        let mut r = BinReader::new(data, true);
        let _meta_size = r.read_u32()?;
        let _file_size = r.read_u32()? as u64;
        let version = r.read_u32()?;
        let mut data_offset = r.read_u32()? as usize;
        let big_endian = r.read_u8()? != 0;
        let _reserved = r.read_bytes(3)?;

        if version >= 22 {
            let _meta_size_64 = r.read_u32()?;
            let _file_size_64 = r.read_u64()?;
            data_offset = usize::try_from(r.read_u64()?)
                .map_err(|_| "SerializedFile data_offset이 주소 범위를 초과했습니다.".to_string())?;
            let _unk = r.read_i64()?;
        }

        r.big_endian = big_endian;
        let _unity_version = r.read_cstring()?;
        let _target_platform = r.read_i32()?;
        let enable_type_tree = r.read_u8()? != 0;

        let type_count = r.read_count_i32(20, "SerializedType")?;
        let mut types = Vec::with_capacity(type_count);
        for _ in 0..type_count {
            let class_id = r.read_i32()?;
            let _is_stripped = if version >= 16 { r.read_u8()? } else { 0 };
            let script_type_index = if version >= 17 { r.read_i16()? } else { -1 };
            if class_id == CLASS_MONO_BEHAVIOUR || script_type_index >= 0 {
                let _script_id = r.read_bytes(16)?;
            }
            let _old_type_hash = r.read_bytes(16)?;

            let mut nodes = Vec::new();
            if enable_type_tree {
                let min_node_bytes = if version >= 19 { 32 } else { 24 };
                let node_count = r.read_count_i32(min_node_bytes, "TypeTree 노드")?;
                let str_buf_size = r.read_count_i32(1, "TypeTree 문자열 버퍼")?;
                let mut raw_nodes = Vec::with_capacity(node_count);
                for _ in 0..node_count {
                    let _ver = r.read_u16()?;
                    let level = r.read_u8()?;
                    let _type_flags = r.read_u8()?;
                    let type_str_off = r.read_u32()?;
                    let name_str_off = r.read_u32()?;
                    let _byte_size = r.read_i32()?;
                    let _index = r.read_i32()?;
                    let meta_flag = r.read_u32()?;
                    if version >= 19 {
                        let _ref_type_hash = r.read_u64()?;
                    }
                    raw_nodes.push((level, type_str_off, name_str_off, meta_flag));
                }
                let str_buf = r.read_bytes(str_buf_size)?;
                for (level, t_off, n_off, meta_flag) in raw_nodes {
                    nodes.push(TypeTreeNode {
                        level,
                        type_name: resolve_tt_str(str_buf, t_off),
                        field_name: resolve_tt_str(str_buf, n_off),
                        meta_flag,
                    });
                }
                if version >= 21 {
                    let dep_count = r.read_count_i32(4, "타입 의존성")?;
                    let _deps = r.read_bytes(dep_count * 4)?;
                }
            }
            types.push(SerializedType { class_id, nodes });
        }

        let obj_count = r.read_count_i32(20, "오브젝트")?;
        let mut objects = Vec::with_capacity(obj_count);
        for _ in 0..obj_count {
            r.align4();
            let path_id = r.read_i64()?;
            let byte_start = if version >= 22 {
                usize::try_from(r.read_u64()?)
                    .map_err(|_| "오브젝트 byte_start가 주소 범위를 초과했습니다.".to_string())?
            } else {
                r.read_u32()? as usize
            };
            let byte_size = r.read_u32()? as usize;
            let type_id = usize::try_from(r.read_i32()?).unwrap_or(usize::MAX);
            let abs_byte_start = data_offset
                .checked_add(byte_start)
                .ok_or("오브젝트 시작 오프셋이 오버플로되었습니다.")?;
            let class_id = types.get(type_id).map(|t| t.class_id).unwrap_or(0);
            objects.push(ObjectInfo {
                path_id,
                byte_start: abs_byte_start,
                byte_size,
                type_id,
                class_id,
            });
        }

        Ok(Self {
            data,
            big_endian,
            types,
            objects,
        })
    }

    pub fn objects_of_class(&self, class_id: i32) -> impl Iterator<Item = &ObjectInfo> {
        self.objects.iter().filter(move |o| o.class_id == class_id)
    }

    pub fn read_object(&self, obj: &ObjectInfo) -> Result<AssetValue, String> {
        let stype = self
            .types
            .get(obj.type_id)
            .ok_or_else(|| format!("잘못된 type_id: {}", obj.type_id))?;
        if stype.nodes.is_empty() {
            return Err(format!("TypeTree가 비어 있습니다 (class_id={})", obj.class_id));
        }
        let end = obj
            .byte_start
            .checked_add(obj.byte_size)
            .ok_or("오브젝트 오프셋 오버플로")?;
        if end > self.data.len() {
            return Err("오브젝트 데이터 범위 초과".into());
        }
        let slice = &self.data[obj.byte_start..end];
        let mut r = BinReader::new(slice, self.big_endian);
        let (val, _) = read_node(&mut r, &stype.nodes, 0)?;
        Ok(val)
    }

    /// TypeTree가 없는 Unity 6 .assets 파일용 TextAsset 직접 바이너리 리더
    pub fn read_text_asset_direct(&self, obj: &ObjectInfo) -> Result<(String, Vec<u8>), String> {
        let end = obj
            .byte_start
            .checked_add(obj.byte_size)
            .ok_or("오브젝트 오프셋 오버플로")?;
        if end > self.data.len() {
            return Err("오브젝트 데이터 범위 초과".into());
        }
        let slice = &self.data[obj.byte_start..end];
        let mut r = BinReader::new(slice, self.big_endian);
        let name_len = r.read_i32()?;
        if !(0..=4096).contains(&name_len) {
            return Err(format!("비정상 TextAsset m_Name 길이: {name_len}"));
        }
        let name = String::from_utf8_lossy(r.read_bytes(name_len as usize)?).to_string();
        r.align4();
        let script_len = r.read_i32()?;
        if !(0..=32 * 1024 * 1024).contains(&script_len) {
            return Err(format!("비정상 TextAsset m_Script 길이: {script_len}"));
        }
        let script = r.read_bytes(script_len as usize)?.to_vec();
        Ok((name, script))
    }

    /// TextAsset 본문을 복사하지 않고 돌려준다. 오디오 뱅크처럼 글이 아닌 큰 자료(수십 MB)를 읽을 때 쓴다.
    pub fn text_asset_slice(&self, obj: &ObjectInfo) -> Option<&'a [u8]> {
        let data: &'a [u8] = self.data;
        let slice = data.get(obj.byte_start..obj.byte_start.checked_add(obj.byte_size)?)?;
        let mut r = BinReader::new(slice, self.big_endian);
        let name_len = usize::try_from(r.read_i32().ok()?).ok()?;
        r.read_bytes(name_len).ok()?;
        r.align4();
        let len = usize::try_from(r.read_i32().ok()?).ok()?;
        r.read_bytes(len).ok()
    }

    /// TypeTree 우선, 실패 시 직접 바이너리 리더로 TextAsset 읽기
    pub fn read_text_asset(&self, obj: &ObjectInfo) -> Result<(String, Vec<u8>), String> {
        if let Ok(val) = self.read_object(obj) {
            let name = val
                .get("m_Name")
                .and_then(AssetValue::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(bytes) = val.get("m_Script").and_then(AssetValue::as_bytes) {
                return Ok((name, bytes.to_vec()));
            }
        }
        self.read_text_asset_direct(obj)
    }
}

fn subtree_end(nodes: &[TypeTreeNode], start: usize) -> usize {
    let base_level = nodes[start].level;
    let mut i = start + 1;
    while i < nodes.len() && nodes[i].level > base_level {
        i += 1;
    }
    i
}

fn read_node(
    r: &mut BinReader<'_>,
    nodes: &[TypeTreeNode],
    idx: usize,
) -> Result<(AssetValue, usize), String> {
    read_node_depth(r, nodes, idx, 0)
}

fn read_node_depth(
    r: &mut BinReader<'_>,
    nodes: &[TypeTreeNode],
    idx: usize,
    depth: usize,
) -> Result<(AssetValue, usize), String> {
    if depth > MAX_TYPE_TREE_DEPTH {
        return Err(format!("TypeTree 중첩 깊이가 상한({MAX_TYPE_TREE_DEPTH})을 초과했습니다."));
    }
    let node = &nodes[idx];
    let end = subtree_end(nodes, idx);
    let align = (node.meta_flag & 0x4000) != 0;

    let val = match node.type_name.as_str() {
        "SInt8" => AssetValue::Int(r.read_i8()? as i64),
        "UInt8" | "char" => AssetValue::UInt(r.read_u8()? as u64),
        "SInt16" | "short" => AssetValue::Int(r.read_i16()? as i64),
        "UInt16" | "unsigned short" => AssetValue::UInt(r.read_u16()? as u64),
        "SInt32" | "int" => AssetValue::Int(r.read_i32()? as i64),
        "UInt32" | "unsigned int" | "Type*" => AssetValue::UInt(r.read_u32()? as u64),
        "SInt64" | "long long" => AssetValue::Int(r.read_i64()?),
        "UInt64" | "unsigned long long" | "FileSize" => AssetValue::UInt(r.read_u64()?),
        "float" => AssetValue::Float(r.read_f32()? as f64),
        "double" => AssetValue::Float(r.read_f64()?),
        "bool" => AssetValue::Bool(r.read_u8()? != 0),
        "string" => {
            let len = r.read_count_i32(1, "string")?;
            let bytes = r.read_bytes(len)?;
            let s = String::from_utf8_lossy(bytes).to_string();
            r.align4();
            AssetValue::String(s)
        }
        "TypelessData" => {
            let len = r.read_count_i32(1, "TypelessData")?;
            let bytes = r.read_bytes(len)?.to_vec();
            AssetValue::Bytes(bytes)
        }
        "Array" => {
            let raw_len = r.read_i32()?;
            if raw_len < 0 {
                return Err(format!("Array 개수가 음수입니다: {raw_len}"));
            }
            let len = raw_len as usize;
            let elem_idx = idx + 2;
            if elem_idx < end {
                let elem_type = nodes[elem_idx].type_name.as_str();
                if matches!(elem_type, "UInt8" | "SInt8" | "char") {
                    let bytes = r.read_bytes(len)?.to_vec();
                    if align {
                        r.align4();
                    }
                    return Ok((AssetValue::Bytes(bytes), end));
                }
                r.check_count(len, 1, "Array")?;
                let mut items = Vec::with_capacity(len.min(65536));
                for i in 0..len {
                    let before_pos = r.pos;
                    let (v, _) = read_node_depth(r, nodes, elem_idx, depth + 1)?;
                    if i == 0 && r.pos == before_pos && len > 0 {
                        return Err("TypeTree Array 원소가 데이터를 소비하지 않습니다.".into());
                    }
                    items.push(v);
                }
                AssetValue::Array(items)
            } else {
                AssetValue::Array(Vec::new())
            }
        }
        _ => {
            let mut map = HashMap::new();
            let mut c = idx + 1;
            while c < end {
                let child_name = nodes[c].field_name.clone();
                let (cv, next_c) = read_node_depth(r, nodes, c, depth + 1)?;
                map.insert(child_name, cv);
                c = next_c;
            }
            AssetValue::Object(map)
        }
    };

    if align {
        r.align4();
    }
    Ok((val, end))
}

#[cfg(test)]
mod lzma_block_tests {
    use super::*;

    /// lzma-rs로 압축한 .lzma(13바이트 헤더)에서 8바이트 크기 필드를 빼 UnityFS 블록 배치(5바이트 props + 원시 스트림)를 만든다.
    fn unity_lzma_block(plain: &[u8]) -> Vec<u8> {
        let mut lzma = Vec::new();
        let options = lzma_rs::compress::Options {
            unpacked_size: lzma_rs::compress::UnpackedSize::WriteToHeader(Some(plain.len() as u64)),
        };
        lzma_rs::lzma_compress_with_options(&mut Cursor::new(plain), &mut lzma, &options).unwrap();
        let mut block = lzma[..5].to_vec();
        block.extend_from_slice(&lzma[13..]);
        block
    }

    #[test]
    fn unityfs_lzma_block_without_size_header_round_trips() {
        let plain: Vec<u8> = (0..50_000u32)
            .flat_map(|i| ((i * 7919) % 251).to_le_bytes())
            .collect();
        let block = unity_lzma_block(&plain);
        let out = decompress_block(&block, plain.len(), 1).expect("UnityFS LZMA 블록 해제");
        assert_eq!(out, plain);
    }

    #[test]
    fn corrupt_sizes_return_errors_instead_of_aborting() {
        assert!(decompress_block(&[0u8; 4], usize::MAX / 2, 1).is_err());
        assert!(decompress_block(&[0u8; 16], usize::MAX / 2, 2).is_err());
        let mut r = BinReader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0, 0], false);
        assert!(r.read_count_i32(4, "test").is_err());
        let mut r = BinReader::new(&[0x10, 0x00, 0x00, 0x00, 0, 0, 0, 0], false);
        assert!(r.read_count_i32(4, "test").is_err());
        let mut r = BinReader::new(&[0x01, 0x00, 0x00, 0x00, 0, 0, 0, 0], false);
        assert_eq!(r.read_count_i32(4, "test"), Ok(1));
        let mut r = BinReader::new(&[1, 2, 3], false);
        assert!(r.read_bytes(usize::MAX).is_err());
    }

    #[test]
    fn read_node_rejects_negative_lengths() {
        let neg_len = (-1i32).to_le_bytes();
        for type_name in ["string", "TypelessData", "Array"] {
            let nodes = vec![TypeTreeNode {
                level: 0,
                type_name: type_name.to_string(),
                field_name: "f".to_string(),
                meta_flag: 0,
            }];
            let mut r = BinReader::new(&neg_len, false);
            assert!(
                read_node(&mut r, &nodes, 0).is_err(),
                "{type_name} should reject negative length"
            );
        }
    }

    #[test]
    fn read_node_rejects_zero_byte_array_and_excessive_depth() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&10_000i32.to_le_bytes());
        let nodes = vec![
            TypeTreeNode {
                level: 0,
                type_name: "Array".into(),
                field_name: "arr".into(),
                meta_flag: 0,
            },
            TypeTreeNode {
                level: 1,
                type_name: "int".into(),
                field_name: "size".into(),
                meta_flag: 0,
            },
            TypeTreeNode {
                level: 1,
                type_name: "EmptyStruct".into(),
                field_name: "data".into(),
                meta_flag: 0,
            },
        ];
        let mut r = BinReader::new(&buf, false);
        assert!(read_node(&mut r, &nodes, 0).is_err());

        let deep_nodes: Vec<TypeTreeNode> = (0..=130u8)
            .map(|lv| TypeTreeNode {
                level: lv,
                type_name: "Node".into(),
                field_name: format!("n{lv}"),
                meta_flag: 0,
            })
            .collect();
        let mut r2 = BinReader::new(&[], false);
        assert!(read_node(&mut r2, &deep_nodes, 0).is_err());
    }

    #[test]
    fn decompress_block_rejects_huge_uncomp_size() {
        assert!(decompress_block(&[0u8; 64], MAX_COMP_BLOCK_UNCOMP + 1, 1).is_err());
        assert!(decompress_block(&[0u8; 10 * 1024 * 1024], MAX_COMP_BLOCK_UNCOMP + 1, 2).is_err());
    }
}
