//! 곡 목록의 자켓. BMS 뷰어 `-rs`판 8곳이 똑같은 폴더를 쓴다.
//!
//! 화면의 `<img src="http://jacket.localhost/<곡 ID>">`가 보일 때마다 [`serve`]가 불리고, 뒤에서 그림을 읽어 PNG로 돌려준다.
//! 줄인 그림은 사용자 폴더에 남겨 두어 다음 실행 때는 바로 나온다.

mod asset_file;
mod pixels;
mod queue;
pub mod reader;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize, Serializer};
use tauri::http::{header, Request, Response, StatusCode};
use tauri::UriSchemeResponder;

pub use asset_file::AssetFile;
#[allow(unused_imports)]
pub use pixels::Pixels;
use queue::JacketQueue;

/// 화면에서 자켓을 부르는 주소의 이름
pub const SCHEME: &str = "jacket";

/// 목록 칸(56)을 2배 화면에서도 또렷하게 채우는 크기
pub const SHORT_SIDE: u32 = 112;

const MAX_WORKERS: usize = 2;
const MAX_ON_DISK: usize = 4000;

/// 자켓 한 장의 위치. `file`은 번들이나 `.assets` 파일이고 `asset`은 텍스처 이름, `#PathId`(Texture2D·Sprite),
/// `번들 안 파일#PathId`, 빈 문자열(첫 텍스처) 중 하나다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JacketRef {
    pub file: PathBuf,
    pub asset: String,
}

impl JacketRef {
    pub fn new(file: impl Into<PathBuf>, asset: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            asset: asset.into(),
        }
    }
}

/// 곡 목록의 한 줄. BMS의 제목과 추출 폴더 이름에는 쓰지 않는다.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRow {
    pub title: String,
    pub artist: Option<String>,
    pub info: Option<String>,
    #[serde(rename = "hasJacket", serialize_with = "is_some", skip_deserializing)]
    pub jacket: Option<JacketRef>,
}

/// 게임의 곡 표에서 찾은 정보
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SongInfo {
    pub title: String,
    pub artist: Option<String>,
    pub level: Option<String>,
}

impl ListRow {
    /// 곡 표에서 찾은 정보로 한 줄을 만든다. 찾지 못하면 `title`을, 난이도를 모르면 채보 수를 보여 준다.
    #[allow(dead_code)]
    pub fn song(
        id: &str,
        title: &str,
        charts: usize,
        found: Option<SongInfo>,
        jacket: Option<JacketRef>,
    ) -> Self {
        let SongInfo {
            title,
            artist,
            level,
        } = found.unwrap_or_else(|| SongInfo {
            title: title.to_string(),
            ..Default::default()
        });
        let mut info = Vec::new();
        match level {
            Some(level) => info.push(format!("Lv {level}")),
            None if charts > 0 => info.push(format!("채보 {charts}개")),
            None => {}
        }
        if title != id {
            info.push(id.to_string());
        }
        Self {
            title,
            artist,
            info: some_text(&info.join("  ·  ")),
            jacket,
        }
    }
}

/// 앞뒤 빈칸을 뺀 글. 남는 글자가 없으면 `None`
pub fn some_text(text: &str) -> Option<String> {
    Some(text.trim())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn is_some<S: Serializer>(value: &Option<JacketRef>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bool(value.is_some())
}

type Done = Box<dyn FnOnce(Option<Vec<u8>>) + Send>;

#[derive(Default)]
struct State {
    queue: JacketQueue<Done>,
    workers: usize,
}

struct Shared {
    state: Mutex<State>,
    cache: PathBuf,
}

/// 자켓을 뒤에서 읽는다. 할 일이 없으면 작업자가 모두 끝나고 게임 파일도 닫힌다.
pub struct JacketLoader(Arc<Shared>);

impl JacketLoader {
    pub fn new(app: &str) -> Self {
        let root = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        let cache = root.join("hwa-bms-viewer-rs").join("jackets").join(app);
        let old = cache.clone();
        std::thread::spawn(move || prune(&old, MAX_ON_DISK));
        Self::with_cache(cache)
    }

    fn with_cache(cache: PathBuf) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::default(),
            cache,
        }))
    }

    fn request(&self, key: JacketRef, done: Done) {
        let mut state = lock(&self.0.state);
        state.queue.push(key, done);
        if state.workers < MAX_WORKERS {
            state.workers += 1;
            let shared = self.0.clone();
            std::thread::spawn(move || work(&shared));
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work(shared: &Shared) {
    let mut held = None;
    let mut open: Option<(PathBuf, AssetFile)> = None;
    loop {
        // 비었는지 보는 것과 작업자 수를 줄이는 것을 함께 해야, 그 사이에 들어온 요청이 남겨지지 않는다.
        let (key, done) = {
            let mut state = lock(&shared.state);
            match state.queue.take(&mut held) {
                Some(job) => job,
                None => {
                    state.workers -= 1;
                    return;
                }
            }
        };
        // 손상된 파일에서 패닉이 나도 작업자 수가 어긋나 목록이 멈추지 않게 한다.
        let read = std::panic::AssertUnwindSafe(|| load(&shared.cache, &key, &mut open));
        done(std::panic::catch_unwind(read).unwrap_or(None));
    }
}

fn load(cache: &Path, key: &JacketRef, open: &mut Option<(PathBuf, AssetFile)>) -> Option<Vec<u8>> {
    let cached = cache.join(cache_name(key));
    if let Some(png) = fs::read(&cached)
        .ok()
        .filter(|png| png.starts_with(b"\x89PNG") && png.ends_with(b"IEND\xAE\x42\x60\x82"))
    {
        return Some(png);
    }
    if open.as_ref().is_none_or(|(path, _)| *path != key.file) {
        *open = None;
        *open = Some((key.file.clone(), AssetFile::open(&key.file).ok()?));
    }
    let (_, file) = open.as_mut()?;
    let png = file
        .read_jacket(&key.asset, SHORT_SIDE)
        .ok()??
        .to_png()
        .ok()?;
    // 저장하지 못해도 다음에 다시 읽으면 되므로 넘어간다.
    let temp = cached.with_extension(format!("{:?}.tmp", std::thread::current().id()));
    if fs::create_dir_all(cache)
        .and_then(|_| fs::write(&temp, &png))
        .and_then(|_| fs::rename(&temp, &cached))
        .is_err()
    {
        let _ = fs::remove_file(&temp);
    }
    Some(png)
}

/// 줄이지 않은 자켓. 상세 화면과 `cover.png`에 쓴다.
#[allow(dead_code)]
pub fn full_png(key: &JacketRef) -> Result<Option<Vec<u8>>, String> {
    AssetFile::open(&key.file)?
        .read_jacket(&key.asset, u32::MAX)?
        .map(|picture| picture.to_png())
        .transpose()
}

/// 게임이 업데이트되어 파일이 바뀌면 이름도 달라져 새로 읽는다.
fn cache_name(key: &JacketRef) -> String {
    let info = fs::metadata(&key.file).ok();
    let size = info.as_ref().map_or(0, |i| i.len());
    let modified = info
        .and_then(|i| i.modified().ok()?.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |t| t.as_nanos());
    let id = format!(
        "{SHORT_SIDE}|{}|{size}|{modified}|{}",
        key.file.to_string_lossy().to_uppercase(),
        key.asset
    );
    // FNV-1a. 실행할 때마다 값이 같아야 하고, 한 게임의 자켓 몇백 장을 가르는 데는 64비트면 넉넉하다.
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    format!("{hash:016x}.png")
}

/// 오래 쓴 캐시가 끝없이 늘지 않게 오래된 것부터 지운다.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    for (_, path) in files.iter().skip(keep) {
        let _ = fs::remove_file(path);
    }
}

/// `jacket` 주소로 온 요청에 답한다. `find`는 곡 ID로 자켓 위치를 찾는다.
pub fn serve(
    loader: &JacketLoader,
    request: &Request<Vec<u8>>,
    responder: UriSchemeResponder,
    find: impl FnOnce(&str) -> Option<JacketRef>,
) {
    let id = percent_decode(request.uri().path().trim_start_matches('/'));
    match find(&id) {
        Some(key) => loader.request(key, Box::new(move |png| responder.respond(reply(png)))),
        None => responder.respond(reply(None)),
    }
}

fn reply(png: Option<Vec<u8>>) -> Response<Vec<u8>> {
    let mut response = Response::new(Vec::new());
    match png {
        Some(png) => {
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("image/png"),
            );
            *response.body_mut() = png;
        }
        None => *response.status_mut() = StatusCode::NOT_FOUND,
    }
    // 게임 폴더를 바꿔 다시 스캔하면 같은 곡 ID의 그림이 달라질 수 있다.
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 실제 게임 자료로 목록의 자켓을 읽어 본다. 모두 읽으면 오래 걸리므로 평소에는 앞의 20줄만 보고,
/// `JACKET_ROWS`에 파일 경로를 주면 모두 읽어 닷넷판과 견줄 수 있는 표로 남긴다.
#[cfg(test)]
pub fn check_rows<'a>(rows: impl IntoIterator<Item = &'a ListRow>) {
    let output = std::env::var_os("JACKET_ROWS");
    let mut open: Option<(PathBuf, AssetFile)> = None;
    let (mut lines, mut missing, mut failed) = (Vec::new(), 0, Vec::new());
    for row in rows
        .into_iter()
        .take(if output.is_some() { usize::MAX } else { 20 })
    {
        let picture = match &row.jacket {
            None => {
                missing += 1;
                "none".to_string()
            }
            Some(key) => {
                if open.as_ref().is_none_or(|(path, _)| *path != key.file) {
                    open = AssetFile::open(&key.file)
                        .ok()
                        .map(|file| (key.file.clone(), file));
                }
                match open
                    .as_mut()
                    .map(|(_, file)| file.read_jacket(&key.asset, SHORT_SIDE))
                {
                    Some(Ok(Some(p))) => {
                        let mean = |c: usize| {
                            p.bgra
                                .iter()
                                .skip(c)
                                .step_by(4)
                                .map(|v| *v as u64)
                                .sum::<u64>()
                                / (p.width * p.height) as u64
                        };
                        format!(
                            "{}x{} {},{},{}",
                            p.width,
                            p.height,
                            mean(2),
                            mean(1),
                            mean(0)
                        )
                    }
                    Some(Ok(None)) => {
                        failed.push(row.title.clone());
                        "NULL".to_string()
                    }
                    Some(Err(e)) => panic!("{}: {e}", row.title),
                    None => panic!("{}: 파일을 열지 못했습니다.", row.title),
                }
            }
        };
        let name = row.jacket.as_ref().map_or(String::new(), |j| {
            format!(
                "{}|{}",
                j.file.file_name().unwrap_or_default().to_string_lossy(),
                j.asset
            )
        });
        lines.push(
            [
                row.title.as_str(),
                row.artist.as_deref().unwrap_or(""),
                row.info.as_deref().unwrap_or(""),
                &name,
                &picture,
            ]
            .join("\t"),
        );
    }
    println!(
        "[자켓] {}줄, 자켓 정보 없음 {missing}, 게임에 그림이 없는 곡 {failed:?}",
        lines.len()
    );
    if let Some(path) = output {
        fs::write(path, lines.join("\n")).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hwa-jackets-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn song_ids_survive_the_address() {
        assert_eq!(percent_decode("GV1_001"), "GV1_001");
        assert_eq!(percent_decode("%EA%B0%80%20a%2Fb%23"), "가 a/b#");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
    }

    #[test]
    fn row_tells_the_screen_only_whether_a_jacket_exists() {
        let row = ListRow {
            title: "곡".into(),
            jacket: Some(JacketRef::new("C:/game", "#1")),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&row).unwrap(),
            r#"{"title":"곡","artist":null,"info":null,"hasJacket":true}"#
        );
        assert!(serde_json::to_string(&ListRow::default())
            .unwrap()
            .contains(r#""hasJacket":false"#));
    }

    #[test]
    fn row_falls_back_to_the_song_id_and_chart_count() {
        let found = SongInfo {
            title: "곡".into(),
            artist: some_text(" 가수 "),
            level: some_text("1 / 2"),
        };
        let row = ListRow::song("ID", "ID", 4, Some(found), None);
        assert_eq!(
            (
                row.title.as_str(),
                row.artist.as_deref(),
                row.info.as_deref()
            ),
            ("곡", Some("가수"), Some("Lv 1 / 2  ·  ID"))
        );
        let row = ListRow::song("ID", "ID", 4, None, None);
        assert_eq!(
            (row.title.as_str(), row.artist, row.info.as_deref()),
            ("ID", None, Some("채보 4개"))
        );
        assert_eq!(ListRow::song("ID", "ID", 0, None, None).info, None);
        assert_eq!(some_text("  "), None);
    }

    #[test]
    fn cache_name_follows_the_game_file_and_old_files_are_pruned() {
        let dir = temp("cache");
        let game = dir.join("game.bundle");
        fs::write(&game, "v1").unwrap();
        let key = JacketRef::new(&game, "cover");
        let before = cache_name(&key);
        assert_eq!(before, cache_name(&key));
        assert_ne!(before, cache_name(&JacketRef::new(&game, "other")));
        fs::write(&game, "v2 bigger").unwrap();
        assert_ne!(before, cache_name(&key));

        for n in 0..5u64 {
            let file = fs::File::create(dir.join(format!("{n}.png"))).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000 + n))
                .unwrap();
        }
        prune(&dir, 2);
        let left: Vec<bool> = (0..5)
            .map(|n| dir.join(format!("{n}.png")).exists())
            .collect();
        assert_eq!(left, [false, false, false, true, true]);
        assert!(game.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_request_is_answered_and_cached_pictures_are_reused() {
        let dir = temp("loader");
        let game = dir.join("broken.assets");
        fs::write(&game, [0; 64]).unwrap();
        let cached = JacketRef::new(&game, "cached");
        let png = Pixels {
            width: 1,
            height: 1,
            bgra: vec![1, 2, 3, 4],
        }
        .to_png()
        .unwrap();
        fs::write(dir.join(cache_name(&cached)), &png).unwrap();
        fs::write(
            dir.join(cache_name(&JacketRef::new(&game, "cut"))),
            &png[..20],
        )
        .unwrap();

        let loader = JacketLoader::with_cache(dir.clone());
        let (sender, receiver) = mpsc::channel();
        for n in 0..50 {
            let sender = sender.clone();
            let key = match n % 4 {
                0 => cached.clone(),
                1 => JacketRef::new(&game, "cut"),
                2 => JacketRef::new(dir.join("missing"), ""),
                _ => JacketRef::new(&game, format!("{n}")),
            };
            loader.request(key, Box::new(move |png| sender.send((n, png)).unwrap()));
        }
        for _ in 0..50 {
            let (n, answer) = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(answer.as_ref() == Some(&png), n % 4 == 0, "{n}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
