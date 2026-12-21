use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// FSB5 메타데이터(샘플 헤더 + 이름 테이블) 상한 (64 MiB, 거짓 매직 OOM 방지)
const MAX_FSB5_TABLE_BYTES: usize = 64 * 1024 * 1024;
/// 단일 FSB5 샘플 오디오 데이터 상한 (512 MiB)
const MAX_FSB5_SAMPLE_BYTES: u64 = 512 * 1024 * 1024;

/// FMOD `.bank` 파일 내부 FSB5 컨테이너의 개별 샘플 인덱스
#[derive(Debug, Clone)]
pub struct FsbSampleRef {
    pub name: String,
    pub norm_name: String,
    pub bank_path: PathBuf,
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
pub fn index_bank_file(bank_path: &Path) -> Vec<FsbSampleRef> {
    let mut results = Vec::new();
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
    let file_len = meta.len();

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
                if let Some((samples, total_fsb_len)) = parse_fsb5_at(&mut file, bank_path, fsb_abs, file_len) {
                    results.extend(samples);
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

    results
}

fn parse_fsb5_at(
    file: &mut File,
    bank_path: &Path,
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
            bank_path: bank_path.to_path_buf(),
            header_bytes: header_bytes.clone(),
            sample_header_bytes: sh_bytes.clone(),
            data_abs_offset,
            data_size: sample_data_size,
        });
    }

    Some((out, total_fsb_len))
}

/// 게임 `StreamingAssets`의 `BGM.bank` / `Master.bank`에서 모든 FSB5 샘플 인덱싱
pub fn index_game_banks(game_root: &Path) -> Vec<FsbSampleRef> {
    let sa_dir = game_root.join("UNBEATABLE_Data").join("StreamingAssets");
    let mut all = Vec::new();
    for bank_name in ["BGM.bank", "Master.bank"] {
        let p = sa_dir.join(bank_name);
        if p.is_file() {
            all.extend(index_bank_file(&p));
        }
    }
    all
}

/// 곡의 `audio_key` 및 `title`과 가장 잘 맞는 FSB5 샘플 매칭
pub fn find_matching_sample<'a>(
    samples: &'a [FsbSampleRef],
    audio_key: &str,
    title: &str,
) -> Option<&'a FsbSampleRef> {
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
        if let Some(s) = samples.iter().find(|s| s.norm_name == stem_norm) {
            return Some(s);
        }
    }
    if title_norm.len() >= 3 {
        if let Some(s) = samples.iter().find(|s| s.norm_name == title_norm) {
            return Some(s);
        }
    }

    // 2. 부분 일치 (원본 UnbeatableScanner.cs 로직 동일)
    for sample in samples {
        if sample.norm_name.is_empty() {
            continue;
        }
        if !stem_norm.is_empty() && sample.norm_name.contains(&stem_norm) {
            return Some(sample);
        }
        if title_norm.len() >= 3 && sample.norm_name.contains(&title_norm) {
            return Some(sample);
        }
    }
    None
}

/// 단일 샘플 FSB5 헤더/샘플헤더를 조립하고 원본 `.bank` 파일을 샘플 데이터 오프셋으로 연다.
fn prepare_single_sample_fsb(sample: &FsbSampleRef) -> Result<(File, Vec<u8>, Vec<u8>), String> {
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

    let mut file = File::open(&sample.bank_path)
        .map_err(|e| format!("뱅크 파일 열기 실패 ({}): {e}", sample.bank_path.display()))?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("뱅크 메타데이터 실패: {e}"))?
        .len();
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
        assert!(index_bank_file(&path).is_empty());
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
        assert!(index_bank_file(&path2).is_empty());
        let _ = fs::remove_file(&path2);
    }

    #[test]
    fn synthetic_fsb5_streams_single_sample_and_matches_extract() {
        let payload = b"OGG_FAKE_AUDIO_BYTES_12345";
        let bank_bytes = build_synthetic_fsb5("waiting_track", payload);
        let bank_path = make_temp_bank("valid", &bank_bytes);
        let out_path = make_temp_bank("single_out", b"");

        let samples = index_bank_file(&bank_path);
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
}
