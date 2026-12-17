use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use crate::models::ParsedChart;

const TICKS_PER_MEASURE: usize = 192;

/// C# `ToString("0.###", CultureInfo.InvariantCulture)` 호환 포맷터
fn format_bpm(v: f64) -> String {
    let rounded = (v * 1000.0).round() / 1000.0;
    let s = format!("{rounded:.3}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn gcd_all(arr: &[String]) -> usize {
    let mut g = TICKS_PER_MEASURE;
    for (i, code) in arr.iter().enumerate() {
        if code != "00" {
            g = gcd(g, i);
        }
    }
    g.max(1)
}

/// UNBEATABLE 차트를 `#BMSEDITER_PROFILE unbeatable` 규격(.bms)으로 변환한다.
/// - 채널: 16(R-Top), 11(R-Mid), 12(R-Low), 13(L-Top), 14(L-Mid), 15(L-Low), 18(Flip)
pub fn to_bms(chart: &ParsedChart, title_override: Option<&str>) -> String {
    let mut sb = String::with_capacity(8192);
    sb.push_str("*---------------------- HEADER FIELD\n");
    sb.push_str("#PLAYER 1\n");
    let title = title_override.unwrap_or(&chart.title);
    let _ = writeln!(sb, "#TITLE {title} [{}]", chart.chart_name);
    if !chart.artist.trim().is_empty() {
        let _ = writeln!(sb, "#ARTIST {}", chart.artist);
    }
    sb.push_str("#SUBTITLE UNBEATABLE\n");
    let _ = writeln!(sb, "#BPM {}", format_bpm(chart.initial_bpm));
    sb.push_str("#BMSEDITER_PROFILE unbeatable\n");

    sb.push_str("#WAV01 Default.wav\n");
    sb.push_str("#WAV02 Dodge.wav\n");
    sb.push_str("#WAV03 Setpiece.wav\n");
    sb.push_str("#WAV04 Hold.wav\n");
    sb.push_str("#WAV05 Hold_end.wav\n");
    sb.push_str("#WAV06 Double.wav\n");
    sb.push_str("#WAV07 Double_end.wav\n");
    sb.push_str("#WAV08 Spam.wav\n");
    sb.push_str("#WAV09 Spam_end.wav\n");
    sb.push_str("#WAV0A Brawl.wav\n");
    sb.push_str("#WAV0B Flip.wav\n");
    sb.push_str("#WAV0C Center.wav\n");

    let mut bpm_ids: HashMap<i64, String> = HashMap::new();
    let mut next_bpm_idx: usize = 1;
    for ev in chart.bpm_events.iter().skip(1) {
        let key = (ev.bpm * 1000.0).round() as i64;
        if bpm_ids.contains_key(&key) {
            continue;
        }
        let id = format!("{next_bpm_idx:02X}");
        let _ = writeln!(sb, "#BPM{id} {}", format_bpm(ev.bpm));
        bpm_ids.insert(key, id);
        next_bpm_idx += 1;
        if next_bpm_idx > 255 {
            break;
        }
    }

    sb.push('\n');
    sb.push_str("*---------------------- MAIN DATA FIELD\n");

    let mut events_by_measure: BTreeMap<(i32, &'static str), Vec<String>> = BTreeMap::new();

    let mut place_event = |mut beat: f64, channel: &'static str, code: &str| {
        if beat < 0.0 {
            beat = 0.0;
        }
        let mut measure = beat.floor() as i32;
        let mut tick = ((beat - measure as f64) * TICKS_PER_MEASURE as f64).round() as usize;
        if tick >= TICKS_PER_MEASURE {
            measure += 1;
            tick -= TICKS_PER_MEASURE;
        }
        let arr = events_by_measure
            .entry((measure, channel))
            .or_insert_with(|| vec!["00".to_string(); TICKS_PER_MEASURE]);
        arr[tick] = code.to_string();
    };

    for ev in chart.bpm_events.iter().skip(1) {
        let key = (ev.bpm * 1000.0).round() as i64;
        if let Some(id) = bpm_ids.get(&key) {
            place_event(ev.measure_beat, "08", id);
        }
    }

    for note in &chart.notes {
        if note.height_index == 3 {
            let code = if note.note_type == "Center" {
                "0C"
            } else {
                "0B"
            };
            place_event(note.measure_beat, "18", code);
            continue;
        }

        let ch: &'static str = match (note.side_index, note.height_index) {
            (0, 0) => "16", // Right Top
            (0, 2) => "11", // Right Mid
            (0, 1) => "12", // Right Low
            (1, 0) => "13", // Left Top
            (1, 2) => "14", // Left Mid
            _ => "15",      // Left Low
        };

        if note.is_hold() {
            let (start_code, end_code) = match note.note_type.as_str() {
                "Double" => ("06", "07"),
                "Spam" => ("08", "09"),
                _ => ("04", "05"),
            };
            place_event(note.measure_beat, ch, start_code);
            place_event(note.end_measure_beat, ch, end_code);
        } else {
            let code = match note.note_type.as_str() {
                "Dodge" => "02",
                "Setpiece" => "03",
                "Brawl" => "0A",
                _ => "01",
            };
            place_event(note.measure_beat, ch, code);
        }
    }

    for ((measure, channel), arr) in events_by_measure {
        let step = gcd_all(&arr);
        let _ = write!(sb, "#{measure:03}{channel}:");
        let mut i = 0;
        while i < TICKS_PER_MEASURE {
            sb.push_str(&arr[i]);
            i += step;
        }
        sb.push('\n');
    }

    sb
}
