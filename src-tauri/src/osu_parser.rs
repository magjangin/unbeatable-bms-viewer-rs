use crate::models::{BpmEvent, ParsedChart, ParsedNote};

/// 비정상적인 극소 `beat_len`이 만드는 무한대/초고속 BPM 차단 상한
const MAX_BPM: f64 = 1_000_000.0;

#[derive(Debug, Clone)]
pub struct OsuHeader {
    pub title: String,
    pub artist: String,
    pub version: String,
    pub audio_filename: String,
}

#[derive(Default)]
struct HeaderBuilder {
    title: Option<String>,
    title_unicode: Option<String>,
    artist: Option<String>,
    artist_unicode: Option<String>,
    version: Option<String>,
    audio_filename: Option<String>,
}

impl HeaderBuilder {
    fn feed(&mut self, section: &str, line: &str) {
        let Some(colon) = line.find(':') else {
            return;
        };
        if colon == 0 {
            return;
        }
        let key = line[..colon].trim();
        let val = line[colon + 1..].trim();
        if val.is_empty() {
            return;
        }

        if section == "[General]" && key.eq_ignore_ascii_case("AudioFilename") {
            self.audio_filename = Some(val.to_string());
        } else if section == "[Metadata]" {
            if key.eq_ignore_ascii_case("TitleUnicode") {
                self.title_unicode = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("Title") {
                self.title = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("ArtistUnicode") {
                self.artist_unicode = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("Artist") {
                self.artist = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("Version") {
                self.version = Some(val.to_string());
            }
        }
    }

    fn finish(self, fallback_name: &str) -> OsuHeader {
        OsuHeader {
            title: self
                .title_unicode
                .or(self.title)
                .unwrap_or_else(|| fallback_name.to_string()),
            artist: self.artist_unicode.or(self.artist).unwrap_or_default(),
            version: self.version.unwrap_or_else(|| "Normal".to_string()),
            audio_filename: self.audio_filename.unwrap_or_default(),
        }
    }
}

fn strip_bom(raw: &str) -> &str {
    raw.strip_prefix('\u{FEFF}').unwrap_or(raw)
}

/// UNBEATABLE 공식 비트맵(osu file format v14) 헤더 파싱
pub fn parse_header(raw: &str, fallback_name: &str) -> OsuHeader {
    let mut header = HeaderBuilder::default();
    let mut section = "";

    for raw_line in strip_bom(raw).split('\n') {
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
        header.feed(section, line);
    }

    header.finish(fallback_name)
}

/// UNBEATABLE 공식 비트맵(osu file format v14) 전체 파싱 (단일 패스)
pub fn parse(song_id: &str, chart_name: &str, raw: &str) -> ParsedChart {
    let mut header_builder = HeaderBuilder::default();
    let mut timing_raw: Vec<(f64, f64)> = Vec::new();
    let mut hit_lines: Vec<&str> = Vec::new();

    let mut section = "";
    for raw_line in strip_bom(raw).split('\n') {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
            continue;
        }

        if section == "[TimingPoints]" {
            let mut parts = line.split(',');
            let Some(p0) = parts.next() else { continue };
            let Some(p1) = parts.next() else { continue };
            let p6 = parts.nth(4); // index 6
            if let (Ok(t_ms), Ok(beat_len)) = (p0.trim().parse::<f64>(), p1.trim().parse::<f64>()) {
                if t_ms.is_finite() && beat_len.is_finite() && beat_len > 0.0 {
                    let bpm = 60000.0 / beat_len;
                    if bpm.is_finite() && bpm > 0.0 && bpm <= MAX_BPM {
                        let uninherited = p6.map_or(true, |s| s.trim() != "0");
                        if uninherited {
                            timing_raw.push((t_ms, bpm));
                        }
                    }
                }
            }
        } else if section == "[HitObjects]" {
            hit_lines.push(line);
        } else if section == "[General]" || section == "[Metadata]" {
            header_builder.feed(section, line);
        }
    }

    let header = header_builder.finish(song_id);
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
                let delta = ((cur.0 - prev.0) / 1000.0) * prev.1 / 240.0;
                if delta.is_finite() {
                    let next = cum_beat + delta;
                    if next.is_finite() {
                        cum_beat = next;
                    }
                }
            }
            bpm_events.push(BpmEvent {
                time_sec: cur.0 / 1000.0,
                measure_beat: cum_beat,
                bpm: cur.1,
            });
        }
    }

    let time_sec_to_measure_beat = |sec: f64| -> Option<f64> {
        let mut active = &bpm_events[0];
        for ev in bpm_events.iter().skip(1) {
            if ev.time_sec <= sec {
                active = ev;
            } else {
                break;
            }
        }
        let beat = active.measure_beat + (sec - active.time_sec) * active.bpm / 240.0;
        beat.is_finite().then_some(beat)
    };

    // UNBEATABLE 엔진은 currentSide=0(Right)에서 시작해 lane 5(Flip)를 만날 때마다 토글한다
    let mut current_side: i32 = 0;
    let mut notes: Vec<ParsedNote> = Vec::with_capacity(hit_lines.len());

    for line in hit_lines {
        let mut parts = line.split(',');
        let (Some(p0), Some(_p1), Some(p2), Some(p3), Some(p4)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        let p5 = parts.next();

        let Ok(x) = p0.trim().parse::<f64>() else {
            continue;
        };
        let Ok(time_ms) = p2.trim().parse::<f64>() else {
            continue;
        };
        let Ok(type_bits) = p3.trim().parse::<i32>() else {
            continue;
        };
        let Ok(hit_sound) = p4.trim().parse::<i32>() else {
            continue;
        };
        if !x.is_finite() || !time_ms.is_finite() {
            continue;
        }

        // 거대/음수 x 좌표에서 정수 캐스트·덧셈 오버플로·래핑을 막기 위해 f64 단계에서 0..=5 클램프
        let lane = (x * 6.0 / 512.0).floor().clamp(0.0, 5.0) as i32 + 1;
        let start_sec = time_ms / 1000.0;
        if !start_sec.is_finite() {
            continue;
        }
        let mut end_sec = start_sec;
        let is_hold_bit = (type_bits & 128) != 0;
        let mut is_brawl = false;

        if let Some(extra_raw) = p5 {
            let mut extras = extra_raw.split(':');
            let e0 = extras.next();
            let e1 = extras.next();
            if is_hold_bit {
                if let Some(end_str) = e0 {
                    if let Ok(end_ms) = end_str.trim().parse::<f64>() {
                        if end_ms.is_finite() && end_ms > time_ms {
                            let cand = end_ms / 1000.0;
                            if cand.is_finite() {
                                end_sec = cand;
                            }
                        }
                    }
                }
            }
            let hs_field = if is_hold_bit { e1 } else { e0 };
            if hs_field.map(str::trim) == Some("3") {
                is_brawl = true;
            }
        }

        let Some(start_beat) = time_sec_to_measure_beat(start_sec) else {
            continue;
        };

        if lane == 5 {
            let is_center = (hit_sound & 2) != 0;
            if !is_center {
                current_side = 1 - current_side;
            }
            notes.push(ParsedNote {
                time_sec: start_sec,
                end_time_sec: start_sec,
                measure_beat: start_beat,
                end_measure_beat: start_beat,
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

        let Some(end_beat) = time_sec_to_measure_beat(end_sec) else {
            continue;
        };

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
            measure_beat: start_beat,
            end_measure_beat: end_beat,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_unicode_is_never_overwritten_by_ascii_title() {
        let raw = "\u{FEFF}[Metadata]\nTitleUnicode:same_as_id\nTitle:ASCII Fallback\nArtist:Ascii Artist\nArtistUnicode:유니코드 아티스트\nVersion:Star\n";
        let h = parse_header(raw, "same_as_id");
        assert_eq!(h.title, "same_as_id");
        assert_eq!(h.artist, "유니코드 아티스트");
        assert_eq!(h.version, "Star");

        let raw_rev = "[Metadata]\nTitle:ASCII First\nTitleUnicode:유니코드 나중\n";
        assert_eq!(parse_header(raw_rev, "fb").title, "유니코드 나중");
    }

    #[test]
    fn ignores_non_finite_and_extreme_timing_and_hit_objects() {
        let raw = r#"[TimingPoints]
NaN,500,4,2,0,100,1,0
0,1e-308,4,2,0,100,1,0
0,1e-9,4,2,0,100,1,0
0,0,4,2,0,100,1,0
0,-200,4,2,0,100,1,0
0,inf,4,2,0,100,1,0
0,500,4,2,0,100,1,0

[HitObjects]
NaN,192,500,1,0,0:0:0:0:
100,192,inf,1,0,0:0:0:0:
-1e30,192,500,1,0,0:0:0:0:
1e30,192,1000,1,0,0:0:0:0:
64,192,1500,128,0,inf:0:0:0:0:
"#;
        let chart = parse("s", "Hard", raw);
        assert_eq!(chart.bpm_events.len(), 1);
        assert!((chart.initial_bpm - 120.0).abs() < 1e-6);
        assert_eq!(chart.notes.len(), 3);
        // -1e30 → lane 1 (Top=0), 1e30 → lane 6 (Mid=2)
        assert_eq!(chart.notes[0].height_index, 0);
        assert_eq!(chart.notes[1].height_index, 2);
        // end_ms=inf 는 무시되어 일반 탭 처리
        assert!(!chart.notes[2].is_hold());
        assert!(chart.duration_sec.is_finite());
    }
}
