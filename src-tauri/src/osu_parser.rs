use crate::models::{BpmEvent, ParsedChart, ParsedNote};

#[derive(Debug, Clone)]
pub struct OsuHeader {
    pub title: String,
    pub artist: String,
    pub version: String,
    pub audio_filename: String,
}

/// UNBEATABLE 공식 비트맵(osu file format v14) 헤더 파싱
pub fn parse_header(raw: &str, fallback_name: &str) -> OsuHeader {
    let mut title = fallback_name.to_string();
    let mut artist = String::new();
    let mut version = "Normal".to_string();
    let mut audio = String::new();

    let mut section = "";
    for raw_line in raw.split('\n') {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
            if section == "[HitObjects]" {
                break;
            }
            continue;
        }

        let Some(colon) = line.find(':') else {
            continue;
        };
        if colon == 0 {
            continue;
        }
        let key = line[..colon].trim();
        let val = line[colon + 1..].trim();

        if section == "[General]" && key.eq_ignore_ascii_case("AudioFilename") {
            audio = val.to_string();
        } else if section == "[Metadata]" {
            if key.eq_ignore_ascii_case("TitleUnicode") && !val.is_empty() {
                title = val.to_string();
            } else if key.eq_ignore_ascii_case("Title")
                && title == fallback_name
                && !val.is_empty()
            {
                title = val.to_string();
            } else if key.eq_ignore_ascii_case("ArtistUnicode") && !val.is_empty() {
                artist = val.to_string();
            } else if key.eq_ignore_ascii_case("Artist") && artist.is_empty() {
                artist = val.to_string();
            } else if key.eq_ignore_ascii_case("Version") && !val.is_empty() {
                version = val.to_string();
            }
        }
    }

    OsuHeader {
        title,
        artist,
        version,
        audio_filename: audio,
    }
}

/// UNBEATABLE 공식 비트맵(osu file format v14) 전체 파싱
pub fn parse(song_id: &str, chart_name: &str, raw: &str) -> ParsedChart {
    let header = parse_header(raw, song_id);
    let mut timing_raw: Vec<(f64, f64)> = Vec::new();
    let mut hit_lines: Vec<&str> = Vec::new();

    let mut section = "";
    for raw_line in raw.split('\n') {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
            continue;
        }

        if section == "[TimingPoints]" {
            let p: Vec<&str> = line.split(',').collect();
            if p.len() >= 2 {
                if let (Ok(t_ms), Ok(beat_len)) =
                    (p[0].trim().parse::<f64>(), p[1].trim().parse::<f64>())
                {
                    if beat_len > 0.0 {
                        let uninherited = p.len() < 7 || p[6].trim() != "0";
                        if uninherited {
                            timing_raw.push((t_ms, 60000.0 / beat_len));
                        }
                    }
                }
            }
        } else if section == "[HitObjects]" {
            hit_lines.push(line);
        }
    }

    timing_raw.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut bpm_events: Vec<BpmEvent> = Vec::new();
    if timing_raw.is_empty() {
        bpm_events.push(BpmEvent {
            time_sec: 0.0,
            measure_beat: 0.0,
            bpm: 120.0,
        });
    } else {
        let mut cum_beat = 0.0f64;
        for (i, cur) in timing_raw.iter().enumerate() {
            if i > 0 {
                let prev = timing_raw[i - 1];
                cum_beat += ((cur.0 - prev.0) / 1000.0) * prev.1 / 240.0;
            }
            bpm_events.push(BpmEvent {
                time_sec: cur.0 / 1000.0,
                measure_beat: cum_beat,
                bpm: cur.1,
            });
        }
    }

    let time_sec_to_measure_beat = |sec: f64| -> f64 {
        let mut active = &bpm_events[0];
        for ev in bpm_events.iter().skip(1) {
            if ev.time_sec <= sec {
                active = ev;
            } else {
                break;
            }
        }
        active.measure_beat + (sec - active.time_sec) * active.bpm / 240.0
    };

    // UNBEATABLE 엔진은 currentSide=0(Right)에서 시작해 lane 5(Flip)를 만날 때마다 토글한다
    let mut current_side: i32 = 0;
    let mut notes: Vec<ParsedNote> = Vec::with_capacity(hit_lines.len());

    for line in hit_lines {
        let p: Vec<&str> = line.split(',').collect();
        if p.len() < 5 {
            continue;
        }
        let Ok(x) = p[0].trim().parse::<f64>() else {
            continue;
        };
        let Ok(time_ms) = p[2].trim().parse::<f64>() else {
            continue;
        };
        let Ok(type_bits) = p[3].trim().parse::<i32>() else {
            continue;
        };
        let Ok(hit_sound) = p[4].trim().parse::<i32>() else {
            continue;
        };

        let lane = (x * 6.0 / 512.0).floor() as i32 + 1;
        let start_sec = time_ms / 1000.0;
        let mut end_sec = start_sec;
        let is_hold_bit = (type_bits & 128) != 0;
        let mut is_brawl = false;

        if p.len() >= 6 {
            let extras: Vec<&str> = p[5].split(':').collect();
            if is_hold_bit && !extras.is_empty() {
                if let Ok(end_ms) = extras[0].trim().parse::<f64>() {
                    if end_ms > time_ms {
                        end_sec = end_ms / 1000.0;
                    }
                }
            }
            let hs_idx = if is_hold_bit { 1 } else { 0 };
            if extras.get(hs_idx).map(|s| s.trim()) == Some("3") {
                is_brawl = true;
            }
        }

        if lane == 5 {
            let is_center = (hit_sound & 2) != 0;
            if !is_center {
                current_side = 1 - current_side;
            }
            let beat = time_sec_to_measure_beat(start_sec);
            notes.push(ParsedNote {
                time_sec: start_sec,
                end_time_sec: start_sec,
                measure_beat: beat,
                end_measure_beat: beat,
                side_index: current_side,
                height_index: 3,
                note_type: if is_center {
                    "Center".to_string()
                } else {
                    "Flip".to_string()
                },
            });
            continue;
        }

        let height_idx = match lane {
            ..=3 => 0, // Top
            4 => 1,    // Low
            _ => 2,    // Mid (6)
        };

        let note_type = if is_brawl {
            "Brawl"
        } else if is_hold_bit && end_sec > start_sec + 0.005 {
            if (hit_sound & 4) != 0 {
                "Spam"
            } else if (hit_sound & 2) != 0 {
                "Double"
            } else {
                "Hold"
            }
        } else if (hit_sound & 4) != 0 {
            "Setpiece"
        } else if (hit_sound & 2) != 0 {
            "Dodge"
        } else {
            "Default"
        };

        notes.push(ParsedNote {
            time_sec: start_sec,
            end_time_sec: end_sec,
            measure_beat: time_sec_to_measure_beat(start_sec),
            end_measure_beat: time_sec_to_measure_beat(end_sec),
            side_index: current_side,
            height_index: height_idx,
            note_type: note_type.to_string(),
        });
    }

    notes.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
    let duration_sec = notes
        .iter()
        .map(|n| n.time_sec.max(n.end_time_sec))
        .fold(0.0f64, f64::max);

    ParsedChart {
        song_id: song_id.to_string(),
        title: header.title,
        artist: header.artist,
        chart_name: chart_name.to_string(),
        initial_bpm: bpm_events[0].bpm,
        duration_sec,
        notes,
        bpm_events,
        raw_preview_text: raw.to_string(),
    }
}
