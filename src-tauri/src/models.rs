use serde::{Deserialize, Serialize};

use crate::jackets::ListRow;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartSlot {
    pub name: String,
    pub difficulty: String,
    pub source_file: String,
    pub source_group: String,
    pub is_bundle: bool,
    pub path_id: i64,
    #[serde(skip)]
    pub raw_osu_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongEntry {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub audio_key: String,
    pub source_group: String,
    pub chart_count: usize,
    pub difficulties: Vec<String>,
    pub has_audio: bool,
    pub matched_audio_name: Option<String>,
    /// 찾은 음원의 샘플 번호 (`BankIndex::samples`)
    #[serde(skip)]
    pub audio_sample: Option<usize>,
    /// 같은 제목인데 다른 음원을 쓰는 채보가 있을 때의 안내
    #[serde(skip)]
    pub audio_note: Option<String>,
    #[serde(skip)]
    pub charts: Vec<ChartSlot>,
    /// 곡 목록에 보일 것
    pub row: ListRow,
}

#[derive(Debug, Clone)]
pub struct BpmEvent {
    pub time_sec: f64,
    pub measure_beat: f64,
    pub bpm: f64,
}

#[derive(Debug, Clone)]
pub struct ParsedNote {
    pub time_sec: f64,
    pub end_time_sec: f64,
    pub measure_beat: f64,
    pub end_measure_beat: f64,
    pub side_index: i32,   // 0=Right, 1=Left
    pub height_index: i32, // 0=Top, 1=Low, 2=Mid, 3=Flip
    pub note_type: String, // Default, Dodge, Setpiece, Hold, Double, Spam, Brawl, Flip, Center
}

impl ParsedNote {
    pub fn is_hold(&self) -> bool {
        self.end_time_sec > self.time_sec + 0.005
    }
}

#[derive(Debug, Clone)]
pub struct ParsedChart {
    #[allow(dead_code)]
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub chart_name: String,
    pub initial_bpm: f64,
    pub duration_sec: f64,
    pub notes: Vec<ParsedNote>,
    pub bpm_events: Vec<BpmEvent>,
    pub raw_preview_text: String,
}

impl ParsedChart {
    pub fn tap_count(&self) -> usize {
        self.notes
            .iter()
            .filter(|n| !n.is_hold() && n.height_index != 3)
            .count()
    }

    pub fn hold_count(&self) -> usize {
        self.notes.iter().filter(|n| n.is_hold()).count()
    }

    pub fn flip_count(&self) -> usize {
        self.notes.iter().filter(|n| n.height_index == 3).count()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexResponse {
    pub game_root: String,
    pub total_songs: usize,
    pub total_charts: usize,
    pub base_songs: usize,
    pub dlc_songs: usize,
    pub audio_sample_count: usize,
    pub source_groups: Vec<String>,
    pub scan_warnings: Vec<String>,
    pub duration_ms: u128,
    pub songs: Vec<SongEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartViewItem {
    pub name: String,
    pub difficulty: String,
    pub source_file: String,
    pub source_group: String,
    pub is_bundle: bool,
    pub initial_bpm: f64,
    pub duration_sec: f64,
    pub note_count: usize,
    pub tap_count: usize,
    pub hold_count: usize,
    pub flip_count: usize,
    pub bpm_change_count: usize,
    pub bms_text: String,
    pub raw_osu_text: String,
    /// BMS 출력 경고 (충돌 병합 · BPM 초과 · 동기 불일치)
    pub bms_warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongDetailResponse {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub audio_key: String,
    pub has_audio: bool,
    pub matched_audio_name: Option<String>,
    pub cover_data_url: Option<String>,
    pub charts: Vec<ChartViewItem>,
    pub load_ms: u128,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractOptions {
    pub formats: Vec<String>,
    pub include_bms: bool,
    pub include_raw_osu: bool,
    pub include_cover: bool,
    pub embed_tags: bool,
    pub flat_layout: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongExportResult {
    pub id: String,
    pub title: String,
    pub output_dir: String,
    pub exported_files: Vec<String>,
    pub bms_count: usize,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractBatchResult {
    pub output_root: String,
    pub total_songs: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub duration_ms: u128,
    pub results: Vec<SongExportResult>,
}
