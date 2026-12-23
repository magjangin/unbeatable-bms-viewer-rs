//! 게임의 곡 표에서 비트맵(TextAsset)과 자켓(Sprite)의 짝을 읽는다. 본편은 `resources.assets`의 `BeatmapIndex`,
//! DLC는 각 `.dlc` 번들의 `DlcSongIndex`이고 곡 한 개의 칸 순서는 같다(`Rhythm.BeatmapIndex.Song`).

use std::collections::HashMap;
use std::path::Path;

use crate::jackets::reader::Reader;
use crate::jackets::{some_text, AssetFile, JacketRef, ListRow};
use crate::models::SongEntry;

/// 파일 하나의 (비트맵 PathId, 자켓 PathId) 목록
pub fn read(path: &Path) -> Vec<(i64, i64)> {
    let mut found = Vec::new();
    let result = AssetFile::open(path).and_then(|mut file| {
        file.read_behaviours(None, usize::MAX, |data| {
            let name = data.get(4..).unwrap_or_default();
            if name.starts_with(b"BeatmapIndex") || name.starts_with(b"DlcSongIndex") {
                match parse(data) {
                    Ok(songs) => found.extend(songs),
                    Err(e) => eprintln!(
                        "[unbeatable-bms-viewer-rs] 곡 표 해석 실패 ({}): {e}",
                        path.display()
                    ),
                }
            }
            true
        })
    });
    if let Err(e) = result {
        eprintln!(
            "[unbeatable-bms-viewer-rs] 곡 표 읽기 실패 ({}): {e}",
            path.display()
        ); // 자켓 없이 보여 준다.
    }
    found
}

/// 자켓이 있는 비트맵마다 (비트맵 PathId, 자켓 PathId)
fn parse(data: &[u8]) -> Result<Vec<(i64, i64)>, String> {
    let mut result = Vec::new();
    let mut r = Reader::new(data);
    r.text()?; // m_Name
    for _ in 0..r.count(4)? {
        r.text()?; // name
        r.text()?; // stageScene
        r.skip(4)?; // forceStageScene
        let mut beatmaps = Vec::new();
        for _ in 0..r.count(16)? {
            let (file, id) = r.pointer()?;
            r.text()?; // difficulty
            if file == 0 && id != 0 {
                beatmaps.push(id);
            }
        }
        r.skip(12)?; // category, visibleInArcade, previewStartTime
        let (file, cover) = r.pointer()?;
        r.text()?; // coverArtist
        r.skip(12 + 12 + 4)?; // hqVideo, lqVideo, videoStartTime
        r.text()?; // extraInfos
        r.text()?; // gameVersion
        if file == 0 && cover != 0 {
            result.extend(beatmaps.into_iter().map(|beatmap| (beatmap, cover)));
        }
    }
    Ok(result)
}

/// 곡 목록에 보일 제목과 자켓을 채운다. `covers`는 파일마다 [`read`]로 읽은 짝이다.
pub fn apply(songs: &mut [SongEntry], covers: Vec<(String, Vec<(i64, i64)>)>) {
    let covers: HashMap<(String, i64), i64> = covers
        .into_iter()
        .flat_map(|(file, pairs)| {
            pairs
                .into_iter()
                .map(move |(beatmap, cover)| ((file.clone(), beatmap), cover))
        })
        .collect();
    for song in songs {
        let jacket = song.charts.iter().find_map(|chart| {
            let cover = covers.get(&(chart.source_file.clone(), chart.path_id))?;
            Some(JacketRef::new(&chart.source_file, format!("#{cover}")))
        });
        song.row = ListRow {
            title: song.title.clone(),
            artist: some_text(&song.artist),
            info: Some(format!("채보 {}개", song.chart_count)),
            jacket,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jackets::reader::Bytes;

    fn song(bytes: Bytes, beatmaps: &[(i32, i64)], cover: (i32, i64)) -> Bytes {
        let mut bytes = bytes
            .text("Song")
            .text("Scene")
            .int(0)
            .int(beatmaps.len() as i32);
        for (file, id) in beatmaps {
            bytes = bytes.pointer(*file, *id).text("Hard");
        }
        bytes = bytes
            .int(1)
            .int(1)
            .int(0)
            .pointer(cover.0, cover.1)
            .text("그린이");
        bytes
            .pointer(0, 0)
            .pointer(0, 0)
            .int(0)
            .text("")
            .text("1.0")
    }

    #[test]
    fn beatmaps_are_paired_with_covers_in_the_same_file() {
        let bytes = Bytes::default().text("BeatmapIndex").int(3);
        let bytes = song(bytes, &[(0, 11), (1, 12), (0, 13)], (0, 99));
        let bytes = song(bytes, &[(0, 21)], (0, 0));
        let bytes = song(bytes, &[(0, 31)], (2, 98)).0;
        assert_eq!(parse(&bytes).unwrap(), [(11, 99), (13, 99)]);
        assert!(parse(&bytes[..bytes.len() - 4]).is_err());
    }

    #[test]
    fn real_songs_have_jackets() {
        let root = Path::new(crate::scanner::DEFAULT_GAME_PATH);
        if !root.is_dir() {
            return;
        }
        let (songs, _) = crate::scanner::scan_library(root).unwrap();
        crate::jackets::check_rows(songs.iter().map(|s| &s.row));
        let song = songs
            .iter()
            .find(|s| s.row.jacket.is_some())
            .expect("자켓이 있는 곡이 없습니다.");
        let cover = crate::jackets::full_png(song.row.jacket.as_ref().unwrap())
            .unwrap()
            .unwrap();
        assert!(cover.starts_with(b"\x89PNG"));
    }
}
