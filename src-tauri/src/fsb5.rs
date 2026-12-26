use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::unity_bundle::{SerializedFile, UnityBundle};

/// FSB5 메타데이터(샘플 헤더 + 이름 테이블) 상한 (64 MiB, 거짓 매직 OOM 방지)
const MAX_FSB5_TABLE_BYTES: usize = 64 * 1024 * 1024;
/// 단일 FSB5 샘플 오디오 데이터 상한 (512 MiB)
const MAX_FSB5_SAMPLE_BYTES: u64 = 512 * 1024 * 1024;

/// 오디오 뱅크가 있는 곳
#[derive(Debug, Clone)]
pub enum BankSource {
    File(PathBuf),
    /// DLC 음원은 `.dlc` 번들 안의 TextAsset에 뱅크째로 들어 있다.
    Asset { bundle: PathBuf, path_id: i64 },
}

/// 뱅크의 샘플과 오디오 테이블
#[derive(Debug, Default)]
pub struct BankIndex {
    pub samples: Vec<FsbSampleRef>,
    /// 게임 곡 이름의 해시 → `samples` 번호
    keys: HashMap<u64, usize>,
}

impl BankIndex {
    pub fn extend(&mut self, other: BankIndex) {
        let base = self.samples.len();
        self.samples.extend(other.samples);
        for (key, sample) in other.keys {
            self.keys.entry(key).or_insert(base + sample);
        }
    }

    /// 게임 곡 이름(`Rhythm.BeatmapIndex.Song.name`)의 샘플 번호. 게임이 `getSoundInfo`로 찾는 것과 같다.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.keys.get(&hash_key(name)).copied()
    }
}

/// FMOD가 오디오 테이블에 쓰는 해시(Bob Jenkins lookup3의 hashlittle2). 대소문자를 가린다.
pub fn hash_key(key: &str) -> u64 {
    let mut rest = key.as_bytes();
    let mut a = 0xDEAD_BEEF_u32.wrapping_add(rest.len() as u32);
    let (mut b, mut c) = (a, a);
    let word = |block: &[u8], at: usize| {
        let mut bytes = [0u8; 4];
        for (to, from) in bytes.iter_mut().zip(block.iter().skip(at)) {
            *to = *from;
        }
        u32::from_le_bytes(bytes)
    };
    if !rest.is_empty() {
        while rest.len() > 12 {
            a = a.wrapping_add(word(rest, 0));
            b = b.wrapping_add(word(rest, 4));
            c = c.wrapping_add(word(rest, 8));
            a = a.wrapping_sub(c) ^ c.rotate_left(4);
            c = c.wrapping_add(b);
            b = b.wrapping_sub(a) ^ a.rotate_left(6);
            a = a.wrapping_add(c);
            c = c.wrapping_sub(b) ^ b.rotate_left(8);
            b = b.wrapping_add(a);
            a = a.wrapping_sub(c) ^ c.rotate_left(16);
            c = c.wrapping_add(b);
            b = b.wrapping_sub(a) ^ a.rotate_left(19);
            a = a.wrapping_add(c);
            c = c.wrapping_sub(b) ^ b.rotate_left(4);
            b = b.wrapping_add(a);
            rest = &rest[12..];
        }
        a = a.wrapping_add(word(rest, 0));
        b = b.wrapping_add(word(rest, 4));
        c = c.wrapping_add(word(rest, 8));
        c = (c ^ b).wrapping_sub(b.rotate_left(14));
        a = (a ^ c).wrapping_sub(c.rotate_left(11));
        b = (b ^ a).wrapping_sub(a.rotate_left(25));
        c = (c ^ b).wrapping_sub(b.rotate_left(16));
        a = (a ^ c).wrapping_sub(c.rotate_left(4));
        b = (b ^ a).wrapping_sub(a.rotate_left(14));
        c = (c ^ b).wrapping_sub(b.rotate_left(24));
    }
    u64::from(b) << 32 | u64::from(c)
}

/// 뱅크의 오디오 테이블(`STBL`)에서 (FSB5 위치, [(곡 이름 해시, 그 안의 샘플 번호)])를 읽는다.
/// 샘플 이름은 65개가 똑같이 `audio`라서 이름만으로는 어느 곡인지 알 수 없다.
fn read_sound_table<R: Read + Seek>(r: &mut R, len: u64) -> Option<(u64, Vec<(u64, usize)>)> {
    let body = |r: &mut R, at: u64, size: u32| {
        if size as usize > MAX_FSB5_TABLE_BYTES || at.checked_add(size.into())? > len {
            return None;
        }
        r.seek(SeekFrom::Start(at)).ok()?;
        let mut data = Vec::new();
        data.try_reserve_exact(size as usize).ok()?;
        data.resize(size as usize, 0);
        r.read_exact(&mut data).ok()?;
        Some(data)
    };
    let (mut banks, mut table) = (None, None);
    let mut pos = 0u64;
    while pos.checked_add(12).is_some_and(|e| e <= len) && (banks.is_none() || table.is_none()) {
        let head = body(r, pos, 12)?;
        let (tag, size, kind) = (&head[..4], read_u32_le(&head, 4)?, &head[8..]);
        if pos == 0 && (tag != b"RIFF" || kind != b"FEV ") {
            return None;
        }
        if tag == b"RIFF" || (tag == b"LIST" && kind == b"PROJ") {
            pos = pos.checked_add(12)?; // 안쪽 조각을 이어서 본다
            continue;
        }
        match tag {
            b"SNDH" => banks = Some(body(r, pos.checked_add(8)?, size)?),
            b"STBL" => table = Some(body(r, pos.checked_add(8)?, size)?),
            _ => {}
        }
        pos = pos
            .checked_add(8)?
            .checked_add(u64::from(size))?
            .checked_add(u64::from(size & 1))?;
    }
    let (banks, table) = (banks?, table?);

    // STBL: u32 1, u32 음원 묶음 번호, u16 개수, u64 해시(오름차순), u16 개수, u24 샘플 번호
    let bank = read_u32_le(&table, 4)? as usize;
    let u16_at = |at: usize| Some(u16::from_le_bytes(table.get(at..at + 2)?.try_into().ok()?));
    let count = usize::from(u16_at(8)?);
    let numbers = 10 + count * 8 + 2;
    if usize::from(u16_at(numbers - 2)?) != count {
        return None;
    }
    // SNDH: u16 표시, u16 칸 크기(8), 묶음마다 u32 위치, u32 크기
    let fsb = read_u32_le(&banks, bank.checked_mul(8)?.checked_add(4)?)?;
    let keys = (0..count)
        .map(|i| {
            let n = table.get(numbers + i * 3..numbers + i * 3 + 3)?;
            let sample = u32::from_le_bytes([n[0], n[1], n[2], 0]) as usize;
            Some((read_u64_le(&table, 10 + i * 8)?, sample))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((fsb.into(), keys))
}

/// FMOD `.bank` 파일 내부 FSB5 컨테이너의 개별 샘플 인덱스
#[derive(Debug, Clone)]
pub struct FsbSampleRef {
    pub name: String,
    pub norm_name: String,
    pub bank: Arc<BankSource>,
    pub header_bytes: Vec<u8>,        // 60 or 64 bytes (original FSB5 header)
    pub sample_header_bytes: Vec<u8>, // 8 bytes packed + chunk headers/data
    pub data_abs_offset: u64,
    pub data_size: u64,
}

pub fn normalize_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let end = off.checked_add(4)?;
    let b = buf.get(off..end)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64_le(buf: &[u8], off: usize) -> Option<u64> {
    let end = off.checked_add(8)?;
    let b = buf.get(off..end)?;
    Some(u64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

/// `.bank` 파일에서 모든 FSB5 헤더/샘플 메타데이터만 빠르게 인덱싱 (오디오 데이터 본체는 읽지 않음)
pub fn index_bank_file(bank_path: &Path) -> BankIndex {
    let results = BankIndex::default();
    let mut file = match File::open(bank_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!(
                "[unbeatable-bms-viewer-rs] 뱅크 파일 열기 실패 ({}): {e}",
                bank_path.display()
            );
            return results;
        }
    };
    let meta = match file.metadata() {
        Ok(m) => m,
        Err(e) => {
            eprintln!(
                "[unbeatable-bms-viewer-rs] 뱅크 메타데이터 조회 실패 ({}): {e}",
                bank_path.display()
            );
            return results;
        }
    };
    index_bank(&mut file, meta.len(), BankSource::File(bank_path.to_path_buf()))
}

/// 뱅크 하나의 샘플과 오디오 테이블을 읽는다.
pub fn index_bank<R: Read + Seek>(file: &mut R, file_len: u64, source: BankSource) -> BankIndex {
    let bank = Arc::new(source);
    let mut results = BankIndex::default();
    let mut starts = HashMap::new(); // FSB5 위치 → (첫 샘플 번호, 개수)

    // 4MB 청크 스트리밍으로 "FSB5" 매직 탐색 (데이터 영역은 건너뜀)
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut pos: u64 = 0;

    while pos < file_len {
        if file.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
        let to_read = ((file_len - pos) as usize).min(CHUNK_SIZE);
        if file.read_exact(&mut buf[..to_read]).is_err() {
            break;
        }
        let n = to_read;
        if n < 4 {
            break;
        }

        let mut i = 0usize;
        let mut jumped_to: Option<u64> = None;
        while i + 4 <= n {
            if &buf[i..i + 4] == b"FSB5" {
                let fsb_abs = pos + i as u64;
                if let Some((samples, total_fsb_len)) = parse_fsb5_at(file, &bank, fsb_abs, file_len) {
                    starts.insert(fsb_abs, (results.samples.len(), samples.len()));
                    results.samples.extend(samples);
                    let next_pos = fsb_abs.saturating_add(total_fsb_len.max(4));
                    if next_pos > pos + n as u64 {
                        jumped_to = Some(next_pos);
                        break;
                    } else {
                        i = (next_pos - pos) as usize;
                        continue;
                    }
                }
            }
            i += 1;
        }

        if let Some(next_p) = jumped_to {
            pos = next_p;
        } else if n < CHUNK_SIZE {
            break;
        } else {
            // 경계 걸침 방지용 3바이트 오버랩
            pos = pos + (n as u64) - 3;
        }
    }

    if let Some((fsb, keys)) = read_sound_table(file, file_len) {
        if let Some(&(first, count)) = starts.get(&fsb) {
            results.keys = keys
                .into_iter()
                .filter(|(_, sample)| *sample < count)
                .map(|(key, sample)| (key, first + sample))
                .collect();
        }
    }
    results
}

fn parse_fsb5_at<R: Read + Seek>(
    file: &mut R,
    bank: &Arc<BankSource>,
    fsb_abs: u64,
    file_len: u64,
) -> Option<(Vec<FsbSampleRef>, u64)> {
    if fsb_abs.checked_add(60)? > file_len {
        return None;
    }
    file.seek(SeekFrom::Start(fsb_abs)).ok()?;
    let mut hdr64 = [0u8; 64];
    let read_len = ((file_len - fsb_abs) as usize).min(64);
    file.read_exact(&mut hdr64[..read_len]).ok()?;

    if &hdr64[0..4] != b"FSB5" {
        return None;
    }
    let version = read_u32_le(&hdr64, 4)?;
    if version > 1 {
        return None;
    }
    let header_size: usize = if version == 0 { 64 } else { 60 };
    if read_len < header_size {
        return None;
    }

    let num_samples = read_u32_le(&hdr64, 8)? as usize;
    let shdr_size = read_u32_le(&hdr64, 12)? as usize;
    let name_size = read_u32_le(&hdr64, 16)? as usize;
    let data_size = read_u32_le(&hdr64, 20)? as u64;

    if num_samples == 0 || num_samples > 100_000 {
        return None;
    }
    // 각 FSB5 샘플 헤더는 최소 8바이트 packed 필드
    let min_shdr_size = num_samples.checked_mul(8)?;
    if shdr_size < min_shdr_size {
        return None;
    }
    let table_len = shdr_size.checked_add(name_size)?;
    if table_len > MAX_FSB5_TABLE_BYTES {
        return None;
    }
    let meta_total = (header_size as u64)
        .checked_add(shdr_size as u64)?
        .checked_add(name_size as u64)?;
    let meta_end = fsb_abs.checked_add(meta_total)?;
    if meta_end > file_len {
        return None;
    }
    let total_fsb_len = meta_total.checked_add(data_size)?;
    if fsb_abs.checked_add(total_fsb_len)? > file_len.saturating_add(64) {
        return None;
    }

    // 헤더 + 샘플 헤더 + 이름 테이블 읽기 (거짓 매직 OOM 방지: try_reserve_exact)
    file.seek(SeekFrom::Start(fsb_abs.checked_add(header_size as u64)?))
        .ok()?;
    let mut table_buf = Vec::new();
    table_buf.try_reserve_exact(table_len).ok()?;
    table_buf.resize(table_len, 0);
    file.read_exact(&mut table_buf).ok()?;

    let shdr_buf = &table_buf[..shdr_size];
    let name_buf = &table_buf[shdr_size..];

    let mut raw_samples: Vec<(Vec<u8>, u64)> = Vec::with_capacity(num_samples);
    let mut cur = 0usize;
    for _ in 0..num_samples {
        if cur.checked_add(8).is_none_or(|e| e > shdr_buf.len()) {
            return None;
        }
        let start = cur;
        let packed = read_u64_le(shdr_buf, cur)?;
        cur += 8;

        let mut has_next = (packed & 1) != 0;
        let data_off = ((packed >> 6) & 0x0FFF_FFFF) * 16;
        if data_off > data_size {
            return None;
        }

        while has_next {
            if cur.checked_add(4).is_none_or(|e| e > shdr_buf.len()) {
                return None;
            }
            let chdr = read_u32_le(shdr_buf, cur)?;
            cur += 4;
            has_next = (chdr & 1) != 0;
            let csize = ((chdr >> 1) & 0x00FF_FFFF) as usize;
            if cur.checked_add(csize).is_none_or(|e| e > shdr_buf.len()) {
                return None;
            }
            cur += csize;
        }

        raw_samples.push((shdr_buf[start..cur].to_vec(), data_off));
    }

    let data_base_abs = meta_end;
    let header_bytes = hdr64[..header_size].to_vec();
    let name_table_min = num_samples.checked_mul(4)?;
    let mut out = Vec::with_capacity(num_samples);

    for i in 0..num_samples {
        let name = if name_size >= name_table_min {
            let noff = read_u32_le(name_buf, i * 4).unwrap_or(0) as usize;
            if noff < name_buf.len() {
                let end = name_buf[noff..]
                    .iter()
                    .position(|&b| b == 0)
                    .map(|p| noff + p)
                    .unwrap_or(name_buf.len());
                String::from_utf8_lossy(&name_buf[noff..end]).to_string()
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let (ref sh_bytes, data_off) = raw_samples[i];
        let next_off = if i + 1 < num_samples {
            raw_samples[i + 1].1
        } else {
            data_size
        };
        let sample_data_size = next_off.saturating_sub(data_off);
        let data_abs_offset = data_base_abs.checked_add(data_off)?;
        let norm_name = normalize_key(&name);

        out.push(FsbSampleRef {
            name,
            norm_name,
            bank: bank.clone(),
            header_bytes: header_bytes.clone(),
            sample_header_bytes: sh_bytes.clone(),
            data_abs_offset,
            data_size: sample_data_size,
        });
    }

    Some((out, total_fsb_len))
}

/// 게임 `StreamingAssets`의 `BGM.bank` / `Master.bank`에서 모든 FSB5 샘플과 오디오 테이블 인덱싱
pub fn index_game_banks(game_root: &Path) -> BankIndex {
    let sa_dir = game_root.join("UNBEATABLE_Data").join("StreamingAssets");
    let mut all = BankIndex::default();
    for bank_name in ["BGM.bank", "Master.bank"] {
        let p = sa_dir.join(bank_name);
        if p.is_file() {
            all.extend(index_bank_file(&p));
        }
    }
    all
}

/// 오디오 테이블에 없는 곡을 샘플 이름으로 찾는다. `audio_key` 및 `title`과 가장 잘 맞는 샘플의 번호를 돌려준다.
pub fn find_matching_sample(samples: &[FsbSampleRef], audio_key: &str, title: &str) -> Option<usize> {
    let target_stem = Path::new(audio_key)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let raw_stem_norm = normalize_key(target_stem);
    let stem_norm = if matches!(raw_stem_norm.as_str(), "audio" | "song" | "music" | "bgm") {
        String::new()
    } else {
        raw_stem_norm
    };
    let title_norm = normalize_key(title);

    // 1. 정확 일치 우선
    if !stem_norm.is_empty() {
        if let Some(i) = samples.iter().position(|s| s.norm_name == stem_norm) {
            return Some(i);
        }
    }
    if title_norm.len() >= 3 {
        if let Some(i) = samples.iter().position(|s| s.norm_name == title_norm) {
            return Some(i);
        }
    }

    // 2. 부분 일치 (원본 UnbeatableScanner.cs 로직 동일)
    samples.iter().position(|sample| {
        (!stem_norm.is_empty() && sample.norm_name.contains(&stem_norm))
            || (title_norm.len() >= 3 && sample.norm_name.contains(&title_norm))
    })
}

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

fn open_bank(source: &BankSource) -> Result<(Box<dyn ReadSeek>, u64), String> {
    match source {
        BankSource::File(path) => {
            let file = File::open(path)
                .map_err(|e| format!("뱅크 파일 열기 실패 ({}): {e}", path.display()))?;
            let len = file
                .metadata()
                .map_err(|e| format!("뱅크 메타데이터 실패: {e}"))?
                .len();
            Ok((Box::new(file), len))
        }
        BankSource::Asset { bundle, path_id } => {
            let opened = UnityBundle::open_assets_only(bundle)?;
            let bytes = opened
                .main_assets_entry()
                .and_then(|entry| opened.entry_bytes(entry))
                .ok_or("DLC 번들에 에셋 파일이 없습니다.")?;
            let file = SerializedFile::parse(bytes)?;
            let bank = file
                .objects
                .iter()
                .find(|o| o.path_id == *path_id)
                .and_then(|o| file.text_asset_slice(o))
                .ok_or("DLC 번들에서 오디오 뱅크를 찾지 못했습니다.")?
                .to_vec();
            let len = bank.len() as u64;
            Ok((Box::new(Cursor::new(bank)), len))
        }
    }
}

/// 원본 뱅크(샘플 데이터 위치), FSB5 헤더, 샘플 헤더
type SingleSample = (Box<dyn ReadSeek>, Vec<u8>, Vec<u8>);

/// 단일 샘플 FSB5 헤더/샘플헤더를 조립하고 원본 뱅크를 샘플 데이터 오프셋으로 연다.
fn prepare_single_sample_fsb(sample: &FsbSampleRef) -> Result<SingleSample, String> {
    if sample.data_size == 0 || sample.sample_header_bytes.len() < 8 {
        return Err("샘플 오디오 데이터가 비어 있습니다.".into());
    }
    if sample.header_bytes.len() < 24 {
        return Err("FSB5 헤더가 손상되었습니다.".into());
    }
    if sample.data_size > MAX_FSB5_SAMPLE_BYTES {
        return Err(format!(
            "샘플 오디오 크기가 비정상적으로 큽니다: {} 바이트",
            sample.data_size
        ));
    }
    let shdr_len_u32 = u32::try_from(sample.sample_header_bytes.len())
        .map_err(|_| "FSB5 샘플 헤더 크기가 u32 범위를 초과했습니다.".to_string())?;
    let data_len_u32 = u32::try_from(sample.data_size)
        .map_err(|_| "FSB5 샘플 데이터 크기가 u32 범위를 초과했습니다.".to_string())?;

    let (mut file, file_len) = open_bank(&sample.bank)?;
    let sample_end = sample
        .data_abs_offset
        .checked_add(sample.data_size)
        .ok_or_else(|| "샘플 오프셋이 오버플로되었습니다.".to_string())?;
    if sample_end > file_len {
        return Err(format!(
            "샘플 데이터가 뱅크 파일 범위를 벗어났습니다 ({sample_end} > {file_len})."
        ));
    }
    file.seek(SeekFrom::Start(sample.data_abs_offset))
        .map_err(|e| format!("뱅크 시크 실패: {e}"))?;

    let mut hdr = sample.header_bytes.clone();
    let mut shdr = sample.sample_header_bytes.clone();

    // 단일 샘플 FSB5 헤더 필드 갱신
    // [8..12] num_samples = 1
    hdr[8..12].copy_from_slice(&1u32.to_le_bytes());
    // [12..16] shdr_size
    hdr[12..16].copy_from_slice(&shdr_len_u32.to_le_bytes());
    // [16..20] name_size = 0
    hdr[16..20].copy_from_slice(&0u32.to_le_bytes());
    // [20..24] data_size
    hdr[20..24].copy_from_slice(&data_len_u32.to_le_bytes());

    // 샘플 헤더 첫 8바이트에서 data_offset(bits 6..34)을 0으로 초기화
    let packed = read_u64_le(&shdr, 0).unwrap_or(0);
    let new_packed = packed & !(0x0FFF_FFFFu64 << 6);
    shdr[0..8].copy_from_slice(&new_packed.to_le_bytes());

    Ok((file, hdr, shdr))
}

/// 멀티샘플 FSB5에서 해당 샘플 1개만 담은 독립 FSB5 바이너리를 메모리에 재조립
#[cfg_attr(not(test), allow(dead_code))]
pub fn extract_single_sample_fsb(sample: &FsbSampleRef) -> Result<Vec<u8>, String> {
    let (mut file, hdr, shdr) = prepare_single_sample_fsb(sample)?;
    let data_len = sample.data_size as usize;
    let total_len = hdr
        .len()
        .checked_add(shdr.len())
        .and_then(|v| v.checked_add(data_len))
        .ok_or_else(|| "FSB5 출력 크기가 오버플로되었습니다.".to_string())?;

    let mut out = Vec::new();
    out.try_reserve_exact(total_len)
        .map_err(|e| format!("FSB5 버퍼 할당 실패 ({total_len} 바이트): {e}"))?;
    out.extend_from_slice(&hdr);
    out.extend_from_slice(&shdr);

    let mut limited = (&mut file).take(sample.data_size);
    let copied = io::copy(&mut limited, &mut out)
        .map_err(|e| format!("샘플 데이터 읽기 실패: {e}"))?;
    if copied != sample.data_size {
        return Err(format!(
            "샘플 데이터 읽기 길이 불일치: {copied} / {}",
            sample.data_size
        ));
    }
    Ok(out)
}

/// 멀티샘플 FSB5에서 해당 샘플 1개만 파일로 스트리밍 추출 (전체 오디오 버퍼 이중 할당 방지)
pub fn write_single_sample_fsb(sample: &FsbSampleRef, path: &Path) -> Result<(), String> {
    let (mut file, hdr, shdr) = prepare_single_sample_fsb(sample)?;
    let out_file = fs::File::create(path).map_err(|e| format!("임시 FSB 생성 실패: {e}"))?;
    let mut writer = BufWriter::new(out_file);
    writer
        .write_all(&hdr)
        .map_err(|e| format!("임시 FSB 헤더 쓰기 실패: {e}"))?;
    writer
        .write_all(&shdr)
        .map_err(|e| format!("임시 FSB 샘플 헤더 쓰기 실패: {e}"))?;
    let copied = io::copy(&mut (&mut file).take(sample.data_size), &mut writer)
        .map_err(|e| format!("임시 FSB 데이터 쓰기 실패: {e}"))?;
    if copied != sample.data_size {
        return Err(format!(
            "임시 FSB 데이터 길이 불일치: {copied} / {}",
            sample.data_size
        ));
    }
    writer
        .flush()
        .map_err(|e| format!("임시 FSB 플러시 실패: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_bank(tag: &str, bytes: &[u8]) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "unbeatable_fsb5_test_{}_{}_{}.bank",
            std::process::id(),
            tag,
            ts
        ));
        fs::write(&path, bytes).unwrap();
        path
    }

    fn build_synthetic_fsb5(sample_name: &str, payload: &[u8]) -> Vec<u8> {
        let mut name_buf = Vec::new();
        name_buf.extend_from_slice(&4u32.to_le_bytes());
        name_buf.extend_from_slice(sample_name.as_bytes());
        name_buf.push(0);

        let shdr = (10u64 << 6).to_le_bytes(); // data_off = 10 * 16 = 160
        let mut data = vec![0xAAu8; 160];
        data.extend_from_slice(payload);

        let mut hdr = [0u8; 60];
        hdr[0..4].copy_from_slice(b"FSB5");
        hdr[4..8].copy_from_slice(&1u32.to_le_bytes());
        hdr[8..12].copy_from_slice(&1u32.to_le_bytes()); // num_samples
        hdr[12..16].copy_from_slice(&(shdr.len() as u32).to_le_bytes());
        hdr[16..20].copy_from_slice(&(name_buf.len() as u32).to_le_bytes());
        hdr[20..24].copy_from_slice(&(data.len() as u32).to_le_bytes());

        let mut out = Vec::new();
        out.extend_from_slice(b"RIFFjunk");
        out.extend_from_slice(&hdr);
        out.extend_from_slice(&shdr);
        out.extend_from_slice(&name_buf);
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn corrupt_fsb5_headers_are_rejected_without_oom() {
        let mut bad = [0u8; 60];
        bad[0..4].copy_from_slice(b"FSB5");
        bad[4..8].copy_from_slice(&1u32.to_le_bytes());
        bad[8..12].copy_from_slice(&100u32.to_le_bytes()); // num_samples=100
        bad[12..16].copy_from_slice(&16u32.to_le_bytes()); // shdr_size < 100*8
        bad[16..20].copy_from_slice(&0u32.to_le_bytes());
        bad[20..24].copy_from_slice(&0u32.to_le_bytes());

        let path = make_temp_bank("bad_shdr", &bad);
        assert!(index_bank_file(&path).samples.is_empty());
        let _ = fs::remove_file(&path);

        // data_off > data_size
        let mut bad_off = [0u8; 68];
        bad_off[0..4].copy_from_slice(b"FSB5");
        bad_off[4..8].copy_from_slice(&1u32.to_le_bytes());
        bad_off[8..12].copy_from_slice(&1u32.to_le_bytes());
        bad_off[12..16].copy_from_slice(&8u32.to_le_bytes());
        bad_off[16..20].copy_from_slice(&0u32.to_le_bytes());
        bad_off[20..24].copy_from_slice(&16u32.to_le_bytes());
        bad_off[60..68].copy_from_slice(&(100u64 << 6).to_le_bytes());

        let path2 = make_temp_bank("bad_off", &bad_off);
        assert!(index_bank_file(&path2).samples.is_empty());
        let _ = fs::remove_file(&path2);
    }

    #[test]
    fn synthetic_fsb5_streams_single_sample_and_matches_extract() {
        let payload = b"OGG_FAKE_AUDIO_BYTES_12345";
        let bank_bytes = build_synthetic_fsb5("waiting_track", payload);
        let bank_path = make_temp_bank("valid", &bank_bytes);
        let out_path = make_temp_bank("single_out", b"");

        let samples = index_bank_file(&bank_path).samples;
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].name, "waiting_track");

        let in_mem = extract_single_sample_fsb(&samples[0]).unwrap();
        write_single_sample_fsb(&samples[0], &out_path).unwrap();
        let on_disk = fs::read(&out_path).unwrap();

        assert_eq!(in_mem, on_disk);
        assert_eq!(&on_disk[..4], b"FSB5");
        assert!(on_disk.ends_with(payload));
        // data_offset 비트 6..34가 0으로 초기화됨
        let packed = read_u64_le(&on_disk, 60).unwrap();
        assert_eq!((packed >> 6) & 0x0FFF_FFFF, 0);

        let _ = fs::remove_file(&bank_path);
        let _ = fs::remove_file(&out_path);
    }

    /// 게임의 Master.bank와 DLC 뱅크 표에 실제로 있는 값
    #[test]
    fn hash_key_matches_game_table() {
        for (key, hash) in [
            ("RETUNED AC", 0x35b8_8a73_068e_13e9),
            ("Familiar", 0x2864_b364_3451_13cb),
            ("NO SIGNAL postergirlxoxo VIP", 0x6271_1a22_7c81_f9a3),
            ("ch4_dream1", 0x684a_12f9_9073_3f06),
        ] {
            assert_eq!(hash_key(key), hash, "{key}");
        }
    }

    fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out.resize(out.len().next_multiple_of(2), 0);
        out
    }

    /// 이름이 모두 `audio`인 샘플 셋을 게임 곡 이름으로 가려낸다.
    #[test]
    fn sound_table_picks_sample_by_game_name() {
        let mut fsb = b"FSB5".to_vec();
        for v in [1u32, 3, 24, 18, 48] {
            fsb.extend(v.to_le_bytes());
        }
        fsb.resize(60, 0);
        for i in 0..3u64 {
            fsb.extend((i << 6).to_le_bytes());
        }
        for _ in 0..3 {
            fsb.extend(12u32.to_le_bytes());
        }
        fsb.extend(b"audio\0");
        for i in 1..=3u8 {
            fsb.extend([i; 16]);
        }

        let mut keys = [("apb", 2u32), ("Stolen", 0), ("brawl 2", 1)].map(|(k, n)| (hash_key(k), n));
        keys.sort();
        let mut table = [1u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
        table.extend(3u16.to_le_bytes());
        table.extend(keys.iter().flat_map(|k| k.0.to_le_bytes()));
        table.extend(3u16.to_le_bytes());
        table.extend(keys.iter().flat_map(|k| k.1.to_le_bytes()[..3].to_vec()));
        table.extend([4, 0, 0, 0]);

        let build = |offset: u32| {
            let mut banks = vec![5, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            banks.extend(offset.to_le_bytes());
            banks.extend((fsb.len() as u32).to_le_bytes());
            let proj = [
                b"PROJ".to_vec(),
                chunk(b"LIST", b"EVTSjunk123"),
                chunk(b"SNDH", &banks),
                chunk(b"STBL", &table),
            ];
            let body = [
                b"FEV ".to_vec(),
                chunk(b"FMT ", &[0; 8]),
                chunk(b"LIST", &proj.concat()),
                chunk(b"SND ", &[&[0; 6][..], &fsb].concat()),
            ];
            chunk(b"RIFF", &body.concat())
        };
        let probe = build(0);
        let offset = probe.windows(4).position(|w| w == b"FSB5").unwrap() as u32;
        let path = make_temp_bank("table", &build(offset));
        let index = index_bank_file(&path);
        assert_eq!(index.samples.len(), 3);
        assert_eq!(index.find("apb"), Some(2));
        assert_eq!(index.find("Stolen"), Some(0));
        assert_eq!(index.find("stolen"), None);
        let one = extract_single_sample_fsb(&index.samples[2]).unwrap();
        assert!(one.ends_with(&[3; 16]));

        // 다른 뱅크와 합쳐도 번호가 맞는다.
        let mut all = BankIndex::default();
        all.extend(index_bank_file(&path));
        all.extend(index);
        assert_eq!((all.samples.len(), all.find("brawl 2")), (6, Some(1)));
        let _ = fs::remove_file(&path);
    }
}
