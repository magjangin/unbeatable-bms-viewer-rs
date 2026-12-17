use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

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
    let b = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64_le(buf: &[u8], off: usize) -> Option<u64> {
    let b = buf.get(off..off + 8)?;
    Some(u64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

/// `.bank` 파일에서 모든 FSB5 헤더/샘플 메타데이터만 빠르게 인덱싱 (오디오 데이터 본체는 읽지 않음)
pub fn index_bank_file(bank_path: &Path) -> Vec<FsbSampleRef> {
    let mut results = Vec::new();
    let Ok(mut file) = File::open(bank_path) else {
        return results;
    };
    let Ok(meta) = file.metadata() else {
        return results;
    };
    let file_len = meta.len();

    // 4MB 청크 스트리밍으로 "FSB5" 매직 탐색 (데이터 영역은 건너뜀)
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    let mut buf = vec![0u8; CHUNK_SIZE + 64];
    let mut pos: u64 = 0;

    while pos < file_len {
        if file.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
        let to_read = ((file_len - pos) as usize).min(CHUNK_SIZE);
        let Ok(n) = file.read(&mut buf[..to_read]) else {
            break;
        };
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
    if fsb_abs + 60 > file_len {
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
    let meta_total = header_size as u64 + shdr_size as u64 + name_size as u64;
    let total_fsb_len = meta_total + data_size;
    if fsb_abs + total_fsb_len > file_len + 64 {
        return None;
    }

    // 헤더 + 샘플 헤더 + 이름 테이블 읽기
    file.seek(SeekFrom::Start(fsb_abs + header_size as u64)).ok()?;
    let mut table_buf = vec![0u8; shdr_size + name_size];
    file.read_exact(&mut table_buf).ok()?;

    let shdr_buf = &table_buf[..shdr_size];
    let name_buf = &table_buf[shdr_size..];

    let mut raw_samples: Vec<(Vec<u8>, u64)> = Vec::with_capacity(num_samples);
    let mut cur = 0usize;
    for _ in 0..num_samples {
        if cur + 8 > shdr_buf.len() {
            return None;
        }
        let start = cur;
        let packed = read_u64_le(shdr_buf, cur)?;
        cur += 8;

        let mut has_next = (packed & 1) != 0;
        let data_off = ((packed >> 6) & 0x0FFF_FFFF) * 16;

        while has_next {
            if cur + 4 > shdr_buf.len() {
                return None;
            }
            let chdr = read_u32_le(shdr_buf, cur)?;
            cur += 4;
            has_next = (chdr & 1) != 0;
            let csize = ((chdr >> 1) & 0x00FF_FFFF) as usize;
            if cur + csize > shdr_buf.len() {
                return None;
            }
            cur += csize;
        }

        raw_samples.push((shdr_buf[start..cur].to_vec(), data_off));
    }

    let data_base_abs = fsb_abs + meta_total;
    let header_bytes = hdr64[..header_size].to_vec();
    let mut out = Vec::with_capacity(num_samples);

    for i in 0..num_samples {
        let name = if name_size >= num_samples * 4 {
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
        let norm_name = normalize_key(&name);

        out.push(FsbSampleRef {
            name,
            norm_name,
            bank_path: bank_path.to_path_buf(),
            header_bytes: header_bytes.clone(),
            sample_header_bytes: sh_bytes.clone(),
            data_abs_offset: data_base_abs + data_off,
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

/// 멀티샘플 FSB5에서 해당 샘플 1개만 담은 독립 FSB5 바이너리 재조립
pub fn extract_single_sample_fsb(sample: &FsbSampleRef) -> Result<Vec<u8>, String> {
    if sample.data_size == 0 || sample.sample_header_bytes.len() < 8 {
        return Err("샘플 오디오 데이터가 비어 있습니다.".into());
    }

    let mut file = File::open(&sample.bank_path)
        .map_err(|e| format!("뱅크 파일 열기 실패 ({}): {e}", sample.bank_path.display()))?;
    file.seek(SeekFrom::Start(sample.data_abs_offset))
        .map_err(|e| format!("뱅크 시크 실패: {e}"))?;

    let mut audio_data = vec![0u8; sample.data_size as usize];
    file.read_exact(&mut audio_data)
        .map_err(|e| format!("샘플 데이터 읽기 실패: {e}"))?;

    let mut hdr = sample.header_bytes.clone();
    let mut shdr = sample.sample_header_bytes.clone();

    // 단일 샘플 FSB5 헤더 필드 갱신
    // [8..12] num_samples = 1
    hdr[8..12].copy_from_slice(&1u32.to_le_bytes());
    // [12..16] shdr_size
    hdr[12..16].copy_from_slice(&(shdr.len() as u32).to_le_bytes());
    // [16..20] name_size = 0
    hdr[16..20].copy_from_slice(&0u32.to_le_bytes());
    // [20..24] data_size
    hdr[20..24].copy_from_slice(&(audio_data.len() as u32).to_le_bytes());

    // 샘플 헤더 첫 8바이트에서 data_offset(bits 6..34)을 0으로 초기화
    let packed = read_u64_le(&shdr, 0).unwrap_or(0);
    let new_packed = packed & !(0x0FFF_FFFFu64 << 6);
    shdr[0..8].copy_from_slice(&new_packed.to_le_bytes());

    let mut out = Vec::with_capacity(hdr.len() + shdr.len() + audio_data.len());
    out.extend_from_slice(&hdr);
    out.extend_from_slice(&shdr);
    out.extend_from_slice(&audio_data);
    Ok(out)
}

#[allow(dead_code)]
pub fn write_temp_fsb(sample: &FsbSampleRef, path: &Path) -> Result<(), String> {
    let bytes = extract_single_sample_fsb(sample)?;
    fs::write(path, bytes).map_err(|e| format!("임시 FSB 저장 실패: {e}"))
}
