mod bms_exporter;
mod covers;
mod fsb5;
mod jackets;
mod models;
mod osu_parser;
mod scanner;
mod unity_bundle;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine;
use tauri::{Manager, State};

use fsb5::FsbSampleRef;
use models::{
    ChartViewItem, ExtractBatchResult, ExtractOptions, IndexResponse, SongDetailResponse, SongEntry,
};

struct LibraryState {
    songs_by_id: HashMap<String, SongEntry>,
    audio_samples: Arc<Vec<FsbSampleRef>>,
}

struct AppState {
    library: Mutex<LibraryState>,
}

#[tauri::command]
fn get_default_paths() -> (String, Option<String>) {
    let ff = scanner::find_ffmpeg().map(|p| p.to_string_lossy().to_string());
    (scanner::DEFAULT_GAME_PATH.to_string(), ff)
}

#[tauri::command]
async fn load_library(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<IndexResponse, String> {
    let root_path = scanner::normalize_game_root(path.as_deref());
    let root_str = root_path.to_string_lossy().to_string();

    let (songs, samples, scan_warnings, duration_ms) =
        tauri::async_runtime::spawn_blocking(move || {
            let started = Instant::now();
            let (songs, samples, warnings) = scanner::scan_library_with_warnings(&root_path)?;
            let elapsed = started.elapsed().as_millis();
            Ok::<_, String>((songs, samples, warnings, elapsed))
        })
        .await
        .map_err(|e| format!("인덱싱 스레드 오류: {e}"))??;

    let total_songs = songs.len();
    let total_charts: usize = songs.iter().map(|s| s.chart_count).sum();
    let base_songs = songs.iter().filter(|s| s.source_group == "본편").count();
    let dlc_songs = total_songs - base_songs;
    let audio_sample_count = samples.len();

    let mut groups_set = BTreeSet::new();
    for s in &songs {
        groups_set.insert(s.source_group.clone());
    }
    let source_groups: Vec<String> = groups_set.into_iter().collect();

    let response_songs = {
        let mut next_map = HashMap::with_capacity(songs.len());
        let mut summaries = Vec::with_capacity(songs.len());
        for mut s in songs {
            let charts = std::mem::take(&mut s.charts);
            // IndexResponse는 charts를 직렬화하지 않으므로 대용량 .osu 원문 복제를 피한다.
            summaries.push(s.clone());
            s.charts = charts;
            next_map.insert(s.id.clone(), s);
        }
        let mut lib = state
            .library
            .lock()
            .map_err(|_| "라이브러리 상태 잠금 오류".to_string())?;
        lib.songs_by_id = next_map;
        lib.audio_samples = Arc::new(samples);
        summaries
    };

    Ok(IndexResponse {
        game_root: root_str,
        total_songs,
        total_charts,
        base_songs,
        dlc_songs,
        audio_sample_count,
        source_groups,
        scan_warnings,
        duration_ms,
        songs: response_songs,
    })
}

#[tauri::command]
async fn load_song_detail(
    state: State<'_, AppState>,
    id: String,
) -> Result<SongDetailResponse, String> {
    let song = {
        let lib = state
            .library
            .lock()
            .map_err(|_| "라이브러리 상태 잠금 오류".to_string())?;
        lib.songs_by_id
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("곡을 찾을 수 없습니다: {id}"))?
    };

    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let cover_data_url = song.row.jacket.as_ref().and_then(|jacket| {
            let png = jackets::full_png(jacket).ok()??;
            let text = base64::engine::general_purpose::STANDARD.encode(png);
            Some(format!("data:image/png;base64,{text}"))
        });
        let mut charts = Vec::with_capacity(song.charts.len());

        for slot in &song.charts {
            let parsed = scanner::load_chart(&song, slot);
            let bms = bms_exporter::to_bms_report(&parsed, Some(&song.title));
            charts.push(ChartViewItem {
                name: slot.name.clone(),
                difficulty: slot.difficulty.clone(),
                source_file: slot.source_file.clone(),
                source_group: slot.source_group.clone(),
                is_bundle: slot.is_bundle,
                initial_bpm: parsed.initial_bpm,
                duration_sec: parsed.duration_sec,
                note_count: parsed.notes.len(),
                tap_count: parsed.tap_count(),
                hold_count: parsed.hold_count(),
                flip_count: parsed.flip_count(),
                bpm_change_count: parsed.bpm_events.len().saturating_sub(1),
                bms_text: bms.text,
                raw_osu_text: parsed.raw_preview_text,
                bms_warnings: bms.warnings,
            });
        }

        Ok(SongDetailResponse {
            id: song.id,
            title: song.title,
            artist: song.artist,
            audio_key: song.audio_key,
            has_audio: song.has_audio,
            matched_audio_name: song.matched_audio_name,
            cover_data_url,
            charts,
            load_ms: started.elapsed().as_millis(),
        })
    })
    .await
    .map_err(|e| format!("곡 로드 스레드 오류: {e}"))?
}

#[tauri::command]
async fn export_songs(
    state: State<'_, AppState>,
    ids: Vec<String>,
    output_dir: String,
    options: ExtractOptions,
) -> Result<ExtractBatchResult, String> {
    let trimmed_out = output_dir.trim();
    if trimmed_out.is_empty() {
        return Err("출력 폴더 경로를 지정해 주세요.".into());
    }
    let (songs, samples) = {
        let lib = state
            .library
            .lock()
            .map_err(|_| "라이브러리 상태 잠금 오류".to_string())?;
        let mut seen = HashSet::new();
        let songs: Vec<SongEntry> = ids
            .iter()
            .filter(|id| seen.insert(id.as_str()))
            .filter_map(|u| lib.songs_by_id.get(u).cloned())
            .collect();
        (songs, lib.audio_samples.clone())
    };
    if songs.is_empty() {
        return Err("추출할 곡이 없습니다.".into());
    }
    let out_path = PathBuf::from(trimmed_out);

    tauri::async_runtime::spawn_blocking(move || {
        scanner::export_batch(&songs, &samples, &out_path, &options)
    })
    .await
    .map_err(|e| format!("추출 스레드 오류: {e}"))
}

#[tauri::command]
fn save_text_file(path: String, content: String) -> Result<usize, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("저장할 파일 경로가 비어 있습니다.".into());
    }
    let bytes = content.as_bytes();
    scanner::write_bytes_atomic(Path::new(trimmed), bytes)
        .map_err(|e| format!("파일 저장 실패: {e}"))?;
    Ok(bytes.len())
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("열 폴더 경로가 비어 있습니다.".into());
    }
    let p = Path::new(trimmed);
    if !p.exists() {
        return Err(format!("경로가 존재하지 않습니다: {trimmed}"));
    }
    if !p.is_dir() {
        return Err(format!("폴더 경로가 아닙니다: {trimmed}"));
    }
    Command::new("explorer")
        .arg(p)
        .spawn()
        .map_err(|e| format!("탐색기 실행 실패: {e}"))?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState {
            library: Mutex::new(LibraryState {
                songs_by_id: HashMap::new(),
                audio_samples: Arc::new(Vec::new()),
            }),
        })
        .register_asynchronous_uri_scheme_protocol(jackets::SCHEME, {
            let loader = jackets::JacketLoader::new("unbeatable");
            move |context, request, responder| {
                let state = context.app_handle().state::<AppState>();
                jackets::serve(&loader, &request, responder, |id| {
                    let songs = &state.library.lock().ok()?.songs_by_id;
                    songs.get(id)?.row.jacket.clone()
                });
            }
        })
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_default_paths,
            load_library,
            load_song_detail,
            export_songs,
            save_text_file,
            open_folder
        ])
        .run(tauri::generate_context!())
        .expect("UNBEATABLE BMS Viewer RS 실행 중 오류가 발생했습니다.");
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_OSU: &str = r#"osu file format v14

[General]
AudioFilename: waiting.ogg

[Metadata]
Title: Waiting
Artist: Peak Divide
Version: Hard

[TimingPoints]
0,500,4,1,0,100,1,0
4000,400,4,1,0,100,1,0

[HitObjects]
64,192,500,1,0,0:0:0:0:
320,192,1000,1,2,0:0:0:0:
384,192,1500,1,0,0:0:0:0:
64,192,2000,128,0,3000:0:0:0:0:
"#;

    #[test]
    fn test_parse_header_extracts_metadata() {
        let header = osu_parser::parse_header(SAMPLE_OSU, "fallback");
        assert_eq!(header.title, "Waiting");
        assert_eq!(header.artist, "Peak Divide");
        assert_eq!(header.version, "Hard");
        assert_eq!(header.audio_filename, "waiting.ogg");
    }

    #[test]
    fn test_parse_and_export_produces_valid_bms() {
        let chart = osu_parser::parse("waiting", "Hard", SAMPLE_OSU);
        assert!((chart.initial_bpm - 120.0).abs() < 0.01);
        assert_eq!(chart.bpm_events.len(), 2);
        assert_eq!(chart.notes.len(), 4);
        assert_eq!(chart.tap_count(), 2);
        assert_eq!(chart.hold_count(), 1);
        assert_eq!(chart.flip_count(), 1);

        let bms = bms_exporter::to_bms(&chart, None);
        assert!(bms.contains("#TITLE Waiting [Hard]"));
        assert!(bms.contains("#ARTIST Peak Divide"));
        assert!(bms.contains("#BPM 120\n"));
        assert!(bms.contains("#BPM01 150\n"));
        assert!(bms.contains("#BMSEDITER_PROFILE unbeatable"));
        assert!(bms.contains("#00016:")); // Right Top
        assert!(bms.contains("#00018:")); // Flip (lane 5)
        assert!(bms.contains("#00113:")); // Left Top hold after Flip
    }

    #[test]
    fn test_real_unbeatable_scan_and_bms() {
        let root = Path::new(scanner::DEFAULT_GAME_PATH);
        if !root.is_dir() {
            println!("Skipping real UNBEATABLE test: directory not found");
            return;
        }
        let t0 = Instant::now();
        let (songs, samples) = scanner::scan_library(root).expect("scan_library failed");
        let elapsed = t0.elapsed().as_millis();
        let total_charts: usize = songs.iter().map(|s| s.chart_count).sum();
        let matched_audio = songs.iter().filter(|s| s.has_audio).count();

        println!(
            "[UNBEATABLE RS 실측] 총 {}곡 / {}개 차트 (FSB5 샘플 {}개, 오디오 매칭 {}곡) — {} ms",
            songs.len(),
            total_charts,
            samples.len(),
            matched_audio,
            elapsed
        );
        assert!(songs.len() >= 100, "songs={}", songs.len());
        assert!(total_charts >= 500, "charts={}", total_charts);

        let sample_song = songs
            .iter()
            .find(|s| s.title.eq_ignore_ascii_case("Waiting"))
            .or_else(|| songs.first())
            .expect("샘플 곡 없음");
        let slot = &sample_song.charts[0];
        let chart = scanner::load_chart(sample_song, slot);
        let bms = bms_exporter::to_bms(&chart, Some(&sample_song.title));
        assert!(bms.contains("#TITLE "));
        assert!(bms.contains("#BMSEDITER_PROFILE unbeatable"));

        println!(
            "[UNBEATABLE RS 샘플] '{}' [{}] — BPM {:.2}, 노트 {} (탭 {}, 롱 {}, 플립 {}), BMS {} 바이트",
            sample_song.title,
            slot.difficulty,
            chart.initial_bpm,
            chart.notes.len(),
            chart.tap_count(),
            chart.hold_count(),
            chart.flip_count(),
            bms.len()
        );

        // FSB5 단일 샘플 추출 실측 검증
        // 게임 FMOD에 물어 확인한 짝(2026-12-24): 샘플 이름은 모두 "audio"라 오디오 테이블로만 가려진다.
        assert!(matched_audio >= 150, "matched_audio={matched_audio}");
        for (title, name) in [("Stolen", "audio [Stolen]"), ("HARM ASSAULT", "audio [HARM ASSAULT AC]")] {
            let song = songs.iter().find(|s| s.title == title).expect(title);
            assert_eq!(song.matched_audio_name.as_deref(), Some(name));
        }
        let dlc_song = songs
            .iter()
            .find(|s| s.source_group != "본편" && s.has_audio)
            .expect("음원이 있는 DLC 곡이 없습니다.");
        let dlc_fsb = fsb5::extract_single_sample_fsb(&samples[dlc_song.audio_sample.unwrap()])
            .expect("DLC 음원 추출 실패");
        assert!(dlc_fsb.starts_with(b"FSB5"));

        if let Some(fsb_ref) = sample_song.audio_sample.map(|i| &samples[i]) {
            let single_fsb = fsb5::extract_single_sample_fsb(fsb_ref).expect("FSB5 추출 실패");
            assert!(single_fsb.starts_with(b"FSB5"));
            println!(
                "[UNBEATABLE RS 오디오] 샘플 '{}' → 단일 FSB5 {} 바이트",
                fsb_ref.name,
                single_fsb.len()
            );
        }
    }
}
