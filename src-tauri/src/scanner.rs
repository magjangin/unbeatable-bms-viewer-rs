use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::{Tag, TagType};
use rayon::prelude::*;

use crate::bms_exporter;
use crate::covers::{self, TableSong};
use crate::fsb5::{self, BankIndex, BankSource, FsbSampleRef};
use crate::jackets::{self, ListRow};
use crate::models::{
    ChartSlot, ExtractBatchResult, ExtractOptions, ParsedChart, SongEntry, SongExportResult,
};
use crate::osu_parser::{self, OsuHeader};
use crate::unity_bundle::{SerializedFile, UnityBundle, CLASS_TEXT_ASSET};

pub const DEFAULT_GAME_PATH: &str = r"H:\steam\steamapps\common\UNBEATABLE";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 작업 종료/패닉 시에도 임시 `.fsb` 파일을 확실히 정리하는 RAII 가드
struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn sibling_temp_path(target: &Path, ext: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut os = OsString::from(target.as_os_str());
    os.push(format!(".{}.{}.tmp.{}", std::process::id(), seq, ext));
    PathBuf::from(os)
}

const FFMPEG_TIMEOUT: Duration = Duration::from_secs(120);

/// 같은 디렉터리 임시 파일에 먼저 기록한 뒤 원자적으로 교체한다. 실패·패닉 시 임시 파일을 정리한다.
pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = TempFileGuard(sibling_temp_path(path, "part"));
    fs::write(&temp.0, bytes).map_err(|e| format!("임시 파일 쓰기 실패: {e}"))?;
    fs::rename(&temp.0, path).map_err(|e| format!("파일 교체 실패: {e}"))
}

fn unique_temp_path(ext: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "unbeatable_bms_rs_{}_{}_{}.{}",
        std::process::id(),
        ts,
        seq,
        ext
    ))
}

pub fn normalize_game_root(input: Option<&str>) -> PathBuf {
    let raw = input.map(str::trim).filter(|s| !s.is_empty());
    let p = match raw {
        Some(s) => PathBuf::from(s),
        None => PathBuf::from(DEFAULT_GAME_PATH),
    };
    if p.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case("UNBEATABLE_Data"))
        .unwrap_or(false)
    {
        if let Some(parent) = p.parent() {
            return parent.to_path_buf();
        }
    }
    p
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    let c_default = PathBuf::from(r"C:\ffmpeg\bin\ffmpeg.exe");
    if c_default.is_file() {
        return Some(c_default);
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let cand = dir.join("ffmpeg.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(local);
        for sub in [
            r"MuseDashBmsViewer\ffmpeg\ffmpeg.exe",
            r"MuseDashBgmTool\ffmpeg\ffmpeg.exe",
            r"YouTubeTool\ffmpeg\ffmpeg.exe",
        ] {
            let cand = base.join(sub);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// 파일·폴더 이름을 Windows/macOS/Linux 모두에서 안전하게 만든다.
/// - 금지 문자(`<>:"/\|?*`)와 제어 문자 → `_`
/// - 120자 제한 후 끝의 공백·마침표 제거, 비면 기본 이름
/// - 예약 장치 이름(CON, PRN, AUX, NUL, COM1-9, LPT1-9; 대소문자·확장자 무관)은 이름 뒤에 `_`
pub fn sanitize_file_name(name: &str) -> String {
    let invalid = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let mut s: String = name
        .chars()
        .map(|c| {
            if invalid.contains(&c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    if s.chars().count() > 120 {
        s = s.chars().take(120).collect();
    }
    s = s
        .trim()
        .trim_end_matches(['.', ' '])
        .to_string();
    if s.is_empty() {
        s = "untitled".to_string();
    }
    if is_reserved_device_name(&s) {
        let stem_end = s.find('.').unwrap_or(s.len());
        s.insert(stem_end, '_');
    }
    s
}

/// Windows 예약 장치 이름인지 (`con`, `Com7.bms`, `LPT9.txt` 등)
fn is_reserved_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    match (stem.get(..3), stem.get(3..)) {
        (Some("COM" | "LPT"), Some(n)) => {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        }
        _ => false,
    }
}

fn difficulty_order(diff: &str) -> u32 {
    match diff.to_ascii_lowercase().as_str() {
        "beginner" => 0,
        "easy" => 1,
        "normal" => 2,
        "hard" => 3,
        "unbeatable" => 4,
        "star" => 5,
        _ => 10,
    }
}

/// 파일 하나에서 찾은 채보, DLC에 든 음원, 경고
type AssetScan = (Vec<(OsuHeader, ChartSlot)>, BankIndex, Vec<String>);

fn scan_assets_file(
    path: &Path,
    is_bundle: bool,
    source_group: &str,
) -> AssetScan {
    let mut out = Vec::new();
    let mut banks = BankIndex::default();
    let mut warnings = Vec::new();
    let file_str = path.to_string_lossy().to_string();

    if is_bundle {
        let bundle = match UnityBundle::open_assets_only(path) {
            Ok(b) => b,
            Err(e) => {
                let msg = format!("번들 열기 실패 ({}): {e}", path.display());
                eprintln!("[unbeatable-bms-viewer-rs] {msg}");
                warnings.push(msg);
                return (out, banks, warnings);
            }
        };
        let Some(entry) = bundle.main_assets_entry() else {
            let msg = format!("번들에 SerializedFile 엔트리가 없습니다 ({})", path.display());
            eprintln!("[unbeatable-bms-viewer-rs] {msg}");
            warnings.push(msg);
            return (out, banks, warnings);
        };
        let Some(bytes) = bundle.entry_bytes(entry) else {
            let msg = format!(
                "번들 엔트리 범위를 벗어났습니다 ({} :: {})",
                path.display(),
                entry.name
            );
            eprintln!("[unbeatable-bms-viewer-rs] {msg}");
            warnings.push(msg);
            return (out, banks, warnings);
        };
        let sf = match SerializedFile::parse(bytes) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("SerializedFile 파싱 실패 ({}): {e}", path.display());
                eprintln!("[unbeatable-bms-viewer-rs] {msg}");
                warnings.push(msg);
                return (out, banks, warnings);
            }
        };
        collect_osu_text_assets(&sf, &file_str, source_group, true, &mut out);
        for info in sf.objects_of_class(CLASS_TEXT_ASSET) {
            if let Some(bank) = sf.text_asset_slice(info).filter(|b| b.starts_with(b"RIFF")) {
                let source = BankSource::Asset {
                    bundle: path.to_path_buf(),
                    path_id: info.path_id,
                };
                banks.extend(fsb5::index_bank(&mut Cursor::new(bank), bank.len() as u64, source));
            }
        }
    } else {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                let msg = format!("에셋 파일 읽기 실패 ({}): {e}", path.display());
                eprintln!("[unbeatable-bms-viewer-rs] {msg}");
                warnings.push(msg);
                return (out, banks, warnings);
            }
        };
        let sf = match SerializedFile::parse(&bytes) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("SerializedFile 파싱 실패 ({}): {e}", path.display());
                eprintln!("[unbeatable-bms-viewer-rs] {msg}");
                warnings.push(msg);
                return (out, banks, warnings);
            }
        };
        collect_osu_text_assets(&sf, &file_str, source_group, false, &mut out);
    }

    (out, banks, warnings)
}

/// 비트맵 텍스트인지 본문 전체에서 `[HitObjects]`를 찾아 판단한다. 게임에는 `osu file format` 줄 없이
/// `//output from TaroNuke's unity editor`로 시작하는 비트맵이 많고, 그 `[HitObjects]`는 1600바이트 뒤에도 있어
/// 앞부분만 보면 조용히 빠진다.
fn is_beatmap_text(bytes: &[u8]) -> bool {
    const MARKER: &[u8] = b"[HitObjects]";
    !bytes[..bytes.len().min(256)].contains(&0) // 오디오 뱅크 같은 이진 자료는 바로 제외
        && bytes.windows(MARKER.len()).any(|w| w == MARKER)
}

fn collect_osu_text_assets(
    sf: &SerializedFile<'_>,
    file_str: &str,
    source_group: &str,
    is_bundle: bool,
    out: &mut Vec<(OsuHeader, ChartSlot)>,
) {
    for info in sf.objects_of_class(CLASS_TEXT_ASSET) {
        // DLC 오디오 뱅크(수십 MB)를 글로 바꾸느라 시간을 쓰지 않는다.
        if sf.text_asset_slice(info).is_some_and(|b| b.starts_with(b"RIFF")) {
            continue;
        }
        let Ok((name, bytes)) = sf.read_text_asset(info) else {
            continue;
        };
        if !is_beatmap_text(&bytes) {
            continue;
        }

        let full_text = String::from_utf8_lossy(&bytes).into_owned();
        let fallback_name = if name.is_empty() {
            format!("chart_{}", info.path_id)
        } else {
            name.clone()
        };
        let header = osu_parser::parse_header(&full_text, &fallback_name);
        let slot_name = if name.is_empty() {
            header.title.clone()
        } else {
            name
        };

        let slot = ChartSlot {
            name: slot_name,
            difficulty: header.version.clone(),
            source_file: file_str.to_string(),
            source_group: source_group.to_string(),
            is_bundle,
            path_id: info.path_id,
            raw_osu_text: full_text,
        };
        out.push((header, slot));
    }
}

/// 게임 폴더 병렬 스캔 (`resources.assets` + `StreamingAssets/DLC/*.dlc` + FSB5 오디오 뱅크)
#[cfg_attr(not(test), allow(dead_code))]
pub fn scan_library(game_root: &Path) -> Result<(Vec<SongEntry>, Vec<FsbSampleRef>), String> {
    let (songs, samples, _warnings) = scan_library_with_warnings(game_root)?;
    Ok((songs, samples))
}

/// 게임 폴더 병렬 스캔 결과 (곡 목록, FSB5 샘플 목록, 경고)
pub type ScanLibraryResult = Result<(Vec<SongEntry>, Vec<FsbSampleRef>, Vec<String>), String>;

/// 게임 폴더 병렬 스캔 + 번들/에셋 파싱 경고 반환
pub fn scan_library_with_warnings(game_root: &Path) -> ScanLibraryResult {
    if !game_root.is_dir() {
        return Err(format!(
            "게임 폴더를 찾을 수 없습니다: {}",
            game_root.display()
        ));
    }
    let data_dir = game_root.join("UNBEATABLE_Data");
    if !data_dir.is_dir() {
        return Err(format!(
            "UNBEATABLE_Data 폴더가 없습니다: {}",
            data_dir.display()
        ));
    }

    let mut targets: Vec<(PathBuf, bool, String)> = Vec::new();

    let res_assets = data_dir.join("resources.assets");
    if res_assets.is_file() {
        targets.push((res_assets, false, "본편".to_string()));
    }

    let mut scan_warnings: Vec<String> = Vec::new();
    let dlc_dir = data_dir.join("StreamingAssets").join("DLC");
    if dlc_dir.is_dir() {
        let mut dlcs: Vec<PathBuf> = match fs::read_dir(&dlc_dir) {
            Ok(entries) => entries
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("dlc"))
                            .unwrap_or(false)
                })
                .collect(),
            Err(e) => {
                scan_warnings.push(format!("DLC 폴더 읽기 실패 ({}): {e}", dlc_dir.display()));
                Vec::new()
            }
        };
        dlcs.sort();
        for dlc in dlcs {
            let group_name = dlc
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("DLC")
                .to_string();
            targets.push((dlc, true, format!("DLC: {group_name}")));
        }
    }

    // 차트 스캔, 자켓 짝 찾기, FSB5 뱅크 인덱싱을 병렬 실행
    let ((per_file_results, tables), mut audio) = rayon::join(
        || {
            rayon::join(
                || {
                    targets
                        .par_iter()
                        .map(|(p, is_bun, grp)| scan_assets_file(p, *is_bun, grp))
                        .collect::<Vec<_>>()
                },
                || {
                    targets
                        .par_iter()
                        .map(|(p, _, _)| (p.to_string_lossy().into_owned(), covers::read(p)))
                        .collect::<Vec<_>>()
                },
            )
        },
        || fsb5::index_game_banks(game_root),
    );

    // 곡별 그룹핑 (Title 기준 대소문자 무시, 유니코드 지원)
    let mut grouped: HashMap<String, Vec<(OsuHeader, ChartSlot)>> = HashMap::new();
    for (list, banks, warns) in per_file_results {
        scan_warnings.extend(warns);
        audio.extend(banks);
        for (header, slot) in list {
            let group_key = if header.title.trim().is_empty() {
                slot.name.to_lowercase()
            } else {
                header.title.to_lowercase()
            };
            grouped.entry(group_key).or_default().push((header, slot));
        }
    }

    let mut used_ids: HashSet<String> = HashSet::new();
    let mut songs: Vec<SongEntry> = Vec::with_capacity(grouped.len());

    let mut grouped_vec: Vec<(String, Vec<(OsuHeader, ChartSlot)>)> = grouped.into_iter().collect();
    grouped_vec.sort_by(|a, b| a.0.cmp(&b.0));

    for (_, items) in grouped_vec {
        let first = &items[0].0;
        let title = first.title.clone();
        let artist = first.artist.clone();
        let audio_key = first.audio_filename.clone();

        let mut slots: Vec<ChartSlot> = items.into_iter().map(|(_, s)| s).collect();
        slots.sort_by(|a, b| {
            difficulty_order(&a.difficulty)
                .cmp(&difficulty_order(&b.difficulty))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let source_group = slots
            .first()
            .map(|s| s.source_group.clone())
            .unwrap_or_else(|| "본편".to_string());

        let difficulties: Vec<String> = slots.iter().map(|s| s.difficulty.clone()).collect();
        let chart_count = slots.len();

        let base_id = sanitize_file_name(&title);
        let mut id = base_id.clone();
        let mut dup = 2usize;
        while !used_ids.insert(id.to_lowercase()) {
            id = format!("{base_id}_{dup}");
            dup += 1;
        }

        songs.push(SongEntry {
            id,
            title,
            artist,
            audio_key,
            source_group,
            chart_count,
            difficulties,
            has_audio: false,
            matched_audio_name: None,
            audio_sample: None,
            audio_note: None,
            charts: slots,
            row: ListRow::default(),
        });
    }
    covers::apply(&mut songs, &tables);
    match_audio(&mut songs, &tables, &audio);

    songs.sort_by_cached_key(|a| a.title.to_lowercase());

    Ok((songs, audio.samples, scan_warnings))
}

/// 곡마다 음원을 정한다. 게임이 쓰는 오디오 테이블로 먼저 찾고, 표에 없는 몇 곡만 샘플 이름으로 찾는다.
fn match_audio(songs: &mut [SongEntry], tables: &[(String, Vec<TableSong>)], audio: &BankIndex) {
    let mut names: HashMap<(&str, i64), &str> = HashMap::new();
    for (file, table) in tables {
        for song in table {
            for beatmap in &song.beatmaps {
                names.entry((file, *beatmap)).or_insert(&song.name);
            }
        }
    }
    for song in songs {
        // 한 제목에 게임 곡이 여럿이면 채보가 많은 것부터
        let mut used: Vec<(&str, usize)> = Vec::new();
        for chart in &song.charts {
            if let Some(name) = names.get(&(chart.source_file.as_str(), chart.path_id)) {
                match used.iter_mut().find(|(n, _)| n == name) {
                    Some((_, count)) => *count += 1,
                    None => used.push((name, 1)),
                }
            }
        }
        used.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let found: Vec<(&str, usize, usize)> = used
            .iter()
            .filter_map(|&(name, count)| Some((name, count, audio.find(name)?)))
            .collect();

        if let Some(&(name, _, sample)) = found.first() {
            let size = audio.samples[sample].data_size;
            // 이야기용과 아케이드용처럼 같은 음원이 두 번 들어 있는 곡은 크기가 같다.
            let others: Vec<_> = found
                .iter()
                .filter(|(_, _, other)| audio.samples[*other].data_size != size)
                .collect();
            if !others.is_empty() {
                let count: usize = others.iter().map(|(_, count, _)| count).sum();
                let names: Vec<&str> = others.iter().map(|(name, _, _)| *name).collect();
                song.audio_note = Some(format!(
                    "채보 {count}개는 다른 음원을 씁니다({})",
                    names.join(", ")
                ));
            }
            song.matched_audio_name = Some(format!("{} [{name}]", audio.samples[sample].name));
            song.audio_sample = Some(sample);
        } else if let Some(sample) =
            fsb5::find_matching_sample(&audio.samples, &song.audio_key, &song.title)
        {
            song.matched_audio_name = Some(audio.samples[sample].name.clone());
            song.audio_sample = Some(sample);
        }
        song.has_audio = song.audio_sample.is_some();
    }
}

pub fn load_chart(song: &SongEntry, slot: &ChartSlot) -> ParsedChart {
    osu_parser::parse(&song.id, &slot.difficulty, &slot.raw_osu_text)
}

fn convert_fsb_with_ffmpeg(
    ffmpeg: &Path,
    fsb_path: &Path,
    output_path: &Path,
    format: &str,
) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(fsb_path)
        .arg("-vn");

    match format {
        "mp3" => {
            cmd.args(["-c:a", "libmp3lame", "-b:a", "320k"]);
        }
        "wav" => {
            cmd.args(["-c:a", "pcm_s16le"]);
        }
        "flac" => {
            cmd.args(["-c:a", "flac"]);
        }
        _ => {
            cmd.args(["-c:a", "libvorbis", "-q:a", "8"]);
        }
    }
    cmd.arg(output_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("FFmpeg 실행 실패: {e}"))?;
    let stderr_handle = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut err, &mut buf);
            buf
        })
    });

    let deadline = Instant::now() + FFMPEG_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    return Err(format!(
                        "FFmpeg 변환 시간 초과 ({format}, {}초 초과)",
                        FFMPEG_TIMEOUT.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(format!("FFmpeg 상태 확인 실패: {e}"));
            }
        }
    };

    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes);
        return Err(format!("FFmpeg 변환 실패 ({format}): {}", stderr.trim()));
    }
    Ok(())
}

fn embed_audio_tags(path: &Path, song: &SongEntry) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "wav" {
        return Ok(());
    }

    let mut tagged = Probe::open(path)
        .map_err(|e| format!("태그 열기 실패: {e}"))?
        .read()
        .map_err(|e| format!("태그 읽기 실패: {e}"))?;

    let tag_type = match tagged.primary_tag_type() {
        TagType::Id3v1 => TagType::Id3v2,
        other => other,
    };
    if tagged.primary_tag().is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    if let Some(tag) = tagged.primary_tag_mut() {
        tag.set_title(song.title.clone());
        if !song.artist.trim().is_empty() {
            tag.set_artist(song.artist.clone());
        }
        tag.set_album("UNBEATABLE".to_string());
    }

    tagged
        .save_to_path(path, WriteOptions::default())
        .map_err(|e| format!("태그 저장 실패: {e}"))?;
    Ok(())
}

fn reserve_unique_path(
    dir: &Path,
    stem: &str,
    ext: &str,
    shared_used: Option<&Mutex<HashSet<String>>>,
) -> PathBuf {
    let Some(shared) = shared_used else {
        return dir.join(format!("{stem}.{ext}"));
    };
    let mut guard = shared.lock().unwrap_or_else(|e| e.into_inner());
    let mut cand_stem = stem.to_string();
    let mut dup = 2usize;
    loop {
        let cand_path = dir.join(format!("{cand_stem}.{ext}"));
        let key = cand_path.to_string_lossy().to_lowercase();
        if guard.insert(key) {
            return cand_path;
        }
        cand_stem = format!("{stem}_{dup}");
        dup += 1;
    }
}

struct ExportContext<'a> {
    audio_samples: &'a [FsbSampleRef],
    out_root: &'a Path,
    options: &'a ExtractOptions,
    valid_formats: &'a [String],
    ffmpeg: Option<&'a Path>,
    flat_used_paths: Option<&'a Mutex<HashSet<String>>>,
}

fn export_single_song(
    song: &SongEntry,
    ctx: &ExportContext<'_>,
    base_name: String,
) -> SongExportResult {
    let mut exported_files = Vec::new();
    let mut warnings = Vec::new();
    let mut bms_count = 0usize;

    // base_name: 평탄 레이아웃은 곡 제목, 폴더 레이아웃은 곡 ID (export_batch에서 중복 제거 완료)
    let (dir, prefix, music_base) = if ctx.options.flat_layout {
        (ctx.out_root.to_path_buf(), format!("{base_name}_"), base_name)
    } else {
        (ctx.out_root.join(base_name), String::new(), "music".to_string())
    };

    let created_dir = !ctx.options.flat_layout && !dir.exists();
    if let Err(e) = fs::create_dir_all(&dir) {
        return SongExportResult {
            id: song.id.clone(),
            title: song.title.clone(),
            output_dir: dir.to_string_lossy().to_string(),
            exported_files,
            bms_count: 0,
            warnings,
            error: Some(format!("출력 폴더 생성 실패: {e}")),
        };
    }

    // 1. 오디오 추출 (FSB5 스트리밍 추출 → FFmpeg 변환)
    if !ctx.valid_formats.is_empty() {
        if let Some(sample) = song.audio_sample.and_then(|i| ctx.audio_samples.get(i)) {
            warnings.extend(song.audio_note.clone());
            if let Some(ff) = ctx.ffmpeg {
                let temp_guard = TempFileGuard(unique_temp_path("fsb"));
                match fsb5::write_single_sample_fsb(sample, &temp_guard.0) {
                    Ok(()) => {
                        for f in ctx.valid_formats {
                            let out_path =
                                reserve_unique_path(&dir, &music_base, f, ctx.flat_used_paths);
                            let temp_out = TempFileGuard(sibling_temp_path(&out_path, f));
                            match convert_fsb_with_ffmpeg(ff, &temp_guard.0, &temp_out.0, f) {
                                Ok(()) => {
                                    if ctx.options.embed_tags {
                                        if let Err(e) = embed_audio_tags(&temp_out.0, song) {
                                            warnings.push(format!("태그 삽입 실패 ({f}): {e}"));
                                        }
                                    }
                                    match fs::rename(&temp_out.0, &out_path) {
                                        Ok(()) => {
                                            exported_files.push(out_path.to_string_lossy().to_string());
                                        }
                                        Err(e) => warnings.push(format!("음원 파일 교체 실패 ({f}): {e}")),
                                    }
                                }
                                Err(e) => warnings.push(e),
                            }
                        }
                    }
                    Err(e) => warnings.push(format!("FSB5 샘플 추출 실패: {e}")),
                }
            } else {
                warnings.push("FFmpeg를 찾지 못해 음원 변환을 건너뛰었습니다.".into());
            }
        } else {
            warnings.push(format!(
                "BGM.bank / Master.bank에서 매칭되는 음원을 찾지 못했습니다 (AudioKey='{}').",
                song.audio_key
            ));
        }
    }

    // 2. 난이도별 BMS 및 원본 .osu 저장
    let mut used_names: HashSet<String> = HashSet::new();
    for slot in &song.charts {
        let base_diff = sanitize_file_name(&slot.difficulty);
        let mut stem = format!("{prefix}{base_diff}");
        let mut dup = 2usize;
        while !used_names.insert(stem.to_lowercase()) {
            stem = format!("{prefix}{base_diff}_{dup}");
            dup += 1;
        }

        if ctx.options.include_bms {
            let chart = load_chart(song, slot);
            let bms = bms_exporter::to_bms_report(&chart, Some(&song.title));
            for w in &bms.warnings {
                warnings.push(format!("차트 '{}': {w}", slot.difficulty));
            }
            let bms = bms.text;
            let bms_path = reserve_unique_path(&dir, &stem, "bms", ctx.flat_used_paths);
            match write_bytes_atomic(&bms_path, bms.as_bytes()) {
                Ok(()) => {
                    exported_files.push(bms_path.to_string_lossy().to_string());
                    bms_count += 1;
                }
                Err(e) => warnings.push(format!("BMS 저장 실패 ({}): {e}", slot.difficulty)),
            }
        }

        if ctx.options.include_raw_osu {
            let osu_path = reserve_unique_path(&dir, &stem, "osu", ctx.flat_used_paths);
            match write_bytes_atomic(&osu_path, slot.raw_osu_text.as_bytes()) {
                Ok(()) => exported_files.push(osu_path.to_string_lossy().to_string()),
                Err(e) => warnings.push(format!("원본 .osu 저장 실패 ({}): {e}", slot.difficulty)),
            }
        }
    }

    // 3. 자켓 저장
    if let Some(jacket) = song.row.jacket.as_ref().filter(|_| ctx.options.include_cover) {
        let stem = if ctx.options.flat_layout { format!("{prefix}cover") } else { "cover".to_string() };
        let cover_path = reserve_unique_path(&dir, &stem, "png", ctx.flat_used_paths);
        let saved = jackets::full_png(jacket)
            .and_then(|png| png.ok_or_else(|| "게임 자료에 그림이 없습니다.".to_string()))
            .and_then(|png| write_bytes_atomic(&cover_path, &png));
        match saved {
            Ok(()) => exported_files.push(cover_path.to_string_lossy().to_string()),
            Err(e) => warnings.push(format!("커버 저장 실패: {e}")),
        }
    }

    if exported_files.is_empty() && created_dir {
        let _ = fs::remove_dir(&dir);
    }

    SongExportResult {
        id: song.id.clone(),
        title: song.title.clone(),
        output_dir: dir.to_string_lossy().to_string(),
        exported_files,
        bms_count,
        warnings,
        error: None,
    }
}

pub fn export_batch(
    songs: &[SongEntry],
    audio_samples: &[FsbSampleRef],
    out_root: &Path,
    options: &ExtractOptions,
) -> ExtractBatchResult {
    let started = Instant::now();
    let ffmpeg = find_ffmpeg();

    let mut seen_formats = HashSet::new();
    let valid_formats: Vec<String> = options
        .formats
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "ogg" | "mp3" | "wav" | "flac"))
        .filter(|s| seen_formats.insert(s.clone()))
        .collect();

    // 평탄/폴더 레이아웃 모두 곡 이름을 한 번의 추출 안에서 대소문자 무시(유니코드)로 중복 제거한다.
    let mut used = HashSet::new();
    let base_names: Vec<String> = songs
        .iter()
        .map(|song| {
            let base = if options.flat_layout {
                sanitize_file_name(&song.title)
            } else {
                sanitize_file_name(&song.id)
            };
            let mut cand = base.clone();
            let mut n = 2;
            while !used.insert(cand.to_lowercase()) {
                cand = format!("{base} ({n})");
                n += 1;
            }
            cand
        })
        .collect();

    let flat_used_paths = options
        .flat_layout
        .then(|| Mutex::new(HashSet::<String>::new()));

    let ctx = ExportContext {
        audio_samples,
        out_root,
        options,
        valid_formats: &valid_formats,
        ffmpeg: ffmpeg.as_deref(),
        flat_used_paths: flat_used_paths.as_ref(),
    };

    let results: Vec<SongExportResult> = songs
        .par_iter()
        .zip(base_names.into_par_iter())
        .map(|(song, base)| export_single_song(song, &ctx, base))
        .collect();

    let succeeded = results.iter().filter(|r| r.error.is_none()).count();
    let failed = results.len() - succeeded;

    ExtractBatchResult {
        output_root: out_root.to_string_lossy().to_string(),
        total_songs: results.len(),
        succeeded,
        failed,
        duration_ms: started.elapsed().as_millis(),
        results,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beatmap_text_is_found_even_when_hit_objects_is_far_behind() {
        // 게임의 141개 비트맵은 "osu file format" 줄이 없고 [HitObjects]가 뒤쪽에 있다
        let text = format!(
            "//output from TaroNuke's unity editor v1.05\n[General]\n{}[HitObjects]\n0,192,1000,1,0\n",
            "//comment line\n".repeat(200)
        );
        assert!(is_beatmap_text(text.as_bytes()));
        assert!(is_beatmap_text(b"osu file format v14\n[HitObjects]\n"));
        assert!(!is_beatmap_text(b"Dear Diary,Dear Diary/audio.wav"));
        assert!(!is_beatmap_text(b"RIFF\0\0\0\0FEV [HitObjects]"));
        assert!(!is_beatmap_text(b""));
    }

    #[test]
    fn sanitize_handles_reserved_device_names_case_insensitively() {
        for n in [
            "CON", "prn", "Aux", "nul", "CONIN$", "conout$", "COM1", "com5", "Com9", "LPT1",
            "lpt3", "LPT9",
        ] {
            let s = sanitize_file_name(n);
            assert_ne!(s.to_ascii_uppercase(), n.to_ascii_uppercase(), "{n}");
            assert!(!is_reserved_device_name(&s), "{n} -> {s}");
        }
        assert_eq!(sanitize_file_name("com7.bms"), "com7_.bms");
        assert_eq!(sanitize_file_name("COM10"), "COM10");
        assert_eq!(sanitize_file_name("CONSOLE"), "CONSOLE");
        assert_eq!(sanitize_file_name("a:b?c*"), "a_b_c_");
        assert_eq!(sanitize_file_name("  trailing. . "), "trailing");
        assert_eq!(sanitize_file_name("..."), "untitled");
        assert_eq!(sanitize_file_name(&"가".repeat(200)).chars().count(), 120);
    }

    #[test]
    fn write_bytes_atomic_replaces_and_leaves_no_temp_files() {
        let dir = std::env::temp_dir().join(format!(
            "unbeatable_atomic_test_{}_{}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("chart.bms");
        write_bytes_atomic(&target, b"first").unwrap();
        write_bytes_atomic(&target, b"second").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"second");
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["chart.bms"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
