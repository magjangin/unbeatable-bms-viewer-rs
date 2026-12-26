# unbeatable-bms-viewer-rs (`AGENTS.md`)

**UNBEATABLE (Steam App ID `2240620`)** 전용 독립 BMS 뷰어 & 추출기의 **Tauri v2 + Rust + React** 완전 이식판.

## 1. 대상 게임 및 에셋 구조
- **기본 설치 경로:** `H:\steam\steamapps\common\UNBEATABLE` (Steam Build `27282936`, LastUpdated `2026-12-11`, `AutoUpdateBehavior=0` 미고정)
- **엔진 / 포맷:** Unity 6 (`6000.3.6f1`, `SerializedFile` v22, `enable_type_tree = false`) + UnityFS v8 DLC 번들(`LZ4HC`, `flags & 0x200` 블록 정렬)
- **스캔 대상:**
  - `UNBEATABLE_Data\resources.assets` (본편 공식 비트맵, TypeTree 미포함 TextAsset 직접 바이너리 리더 폴백)
  - `UNBEATABLE_Data\StreamingAssets\DLC\*.dlc` (`chicago.dlc`, `deluxeedition.dlc` — `UnityBundle::open_assets_only` 스트리밍 오픈으로 `.resS` 대용량 디스크 읽기 생략)
  - `UNBEATABLE_Data\StreamingAssets\BGM.bank` / `Master.bank` (FMOD FSB5 v1 Vorbis 멀티샘플 헤더/이름 테이블 스트리밍 인덱싱)
- **실측 결과 (`H:\steam\steamapps\common\UNBEATABLE`, 2026-12-20 기준):**
  - 총 **157곡 / 836개 차트**, FSB5 샘플 **508개**(DLC 27개 포함), 오디오 매칭 **155곡** (2026-12-24, 아래 "음원 찾기")
  - 전체 병렬 인덱싱 소요: **418 ms**

## 2. 아키텍처 및 주요 모듈
- **Rust 백엔드 (`src-tauri/src/`):**
  - `unity_bundle.rs`: `UnityFS` 스트리밍 로더(`open_assets_only`) 및 Unity 6 `SerializedFile` v22 파서 + `read_text_asset_direct` 바이너리 리더 (LZMA `<5B`/상한 512 MiB·LZ4 비율/상한·`info_at_end` 헤더 겹침 방지·`checked_add`/`try_reserve_exact`·확장 시 `try_reserve`·`usize::try_from` 범위 검증·음수 `type_id` 차단·TypeTree 깊이 128/음수 길이/`Array` 사전 개수 검증/0바이트 `Array` 가드)
  - `osu_parser.rs`: `osu file format v14` 단일 패스 헤더/타이밍/히트오브젝트 파서 (UTF-8 BOM 제거, `TitleUnicode`/`ArtistUnicode` 우선권 고정, 비유한/극소 `beat_len`(`MAX_BPM = 1_000_000.0`)·비유한 `x`/`time_ms`/`end_ms` 가드, `f64` 단계 레인 `1..=6` 클램핑)
  - `bms_exporter.rs`: `#BMSEDITER_PROFILE unbeatable` 역변환기 (`16/11/12` 우측 Top/Mid/Low, `13/14/15` 좌측 Top/Mid/Low, `18` Flip/Center, `08` 변속, 768틱 GCD 축약; `#BMSEDITER_OFFSET`, 헤더 개행/제어 문자 정제, 비유한 BPM/오프셋 및 마디 상한 `99_999` 가드)
  - `fsb5.rs`: `.bank` 파일 4 MiB 청크 스트리밍 `FSB5` 인덱싱(`read_exact`로 short read 조기 중단 방지, 거짓 매직 OOM/오버플로 방지: `shdr_size >= num_samples * 8`, `MAX_FSB5_TABLE_BYTES = 64 MiB`, `data_off <= data_size`, `try_reserve_exact`, `read_sound_table` `checked_add`/`try_reserve_exact`) 및 `write_single_sample_fsb` 스트리밍 추출(단일 샘플 `.fsb` 재조립 시 이중 버퍼 할당 제거)
  - `scanner.rs`: `rayon` 병렬 스캔(`scan_library_with_warnings`로 번들/DLC 폴더 읽기/파싱 오류 노출, `sort_by_cached_key` 정렬 최적화)·일괄 추출(`TempFileGuard` RAII 임시 파일 정리, `write_bytes_atomic` 동일 디렉터리 임시 파일 원자적 저장/교체, `flat_layout` 교차 곡 파일 충돌 방지, 포맷 사전 검증/중복 제거, 태그 삽입 실패 경고 기록), FFmpeg(`ogg`/`mp3`/`wav`/`flac`) 변환(120초 타임아웃·stderr 별도 스레드 수집·초과 시 강제 종료) 및 `lofty` 태그 삽입
  - `lib.rs` / `models.rs`: Tauri IPC 커맨드 (`get_default_paths`, `load_library`, `load_song_detail`, `export_songs`, `save_text_file`, `open_folder`), 단일 `Mutex<LibraryState>` 원자적 재스캔 교체(`std::mem::take`로 응답 생성 시 `.osu` 원문 이중 복제 제거, 독점 락 `.unwrap()` 제거, `save_text_file` 원자적 저장, `open_folder` 디렉터리 검증, 빈 경로 검증, ID 중복 제거, `IndexResponse.scanWarnings`) 및 단위/실측 테스트 18개
- **React 프론트엔드 (`src/`):**
  - 다크 모드 UI (`App.tsx`, `styles.css`, `types.ts`), Vite dev port `1429`
  - 게임 폴더 선택·병렬 스캔(`scanSeqRef`·StrictMode 취소 가드로 경합 방지, 재스캔 시 `libraryVersion`으로 상세 갱신, 곡 로드 중 복사/저장/현재 곡 추출 비활성화 및 핸들러 내부 가드, 스캔 중 추출 버튼/핸들러 차단, 실패 시 이전 상세 초기화, `sanitizeSaveName` 120자 코드포인트 상한), 스캔 경고 배너 표시, 다이얼로그 오류 처리, 추출 전 빈 출력 경로/항목 미선택 검증
  - 소스 그룹(본편/DLC)·음원 매칭 필터, 다중 키워드 검색, 체크박스 선택 일괄 추출, 난이도별 BMS/원본 `.osu` 뷰어·복사·저장, 추출 결과 및 폴더 열기

## 3. 빌드 · 테스트 · 패키징 명령
```powershell
# 프론트엔드 빌드 (TypeScript + Vite)
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs"
npm install
npm run build

# Rust 단위 + 실게임 실측 테스트 (46 passed) 및 정적 점검
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs\src-tauri"
cargo test --release -- --nocapture
cargo clippy --all-targets

# 단일 Release .exe 패키징
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs"
npx tauri build --no-bundle
```

- **단일 실행 파일:** `H:\source\repos\unbeatable-bms-viewer-rs\publish\unbeatable-bms-viewer-rs.exe` (`11.81 MB` / `12,388,352 bytes`, `2026-12-26` 감사 빌드)
- **식별자 / 제품명:** `com.hwayoungwang.unbeatable-bms-viewer-rs` / `UNBEATABLE BMS Viewer RS`

> **쓰는 실행 파일은 `publish\unbeatable-bms-viewer-rs.exe`에 둔다(Git 제외, 2026-12-26):** `src-tauri\target`은 디스크를 정리할 때 통째로 지워져 EXE까지 두 번 사라졌다. 새로 빌드하면 `target\release`의 EXE를 `publish`로 복사한다.

- **마디 첫머리의 동시 노트(2026-12-22):** 마디 첫 칸에는 앞(-1) 칸이 없어 세 개가 겹치면 하나를 잃었다(채보 1개). 단노트는 `0, +1, -1, +2, -2, +3, -3, +4` 순으로 빈 칸을 찾는다(한 순간에 같은 채널로 최대 5개까지 겹침).
- **채보 판별(2026-12-22):** 채보인지는 본문 전체에서 `[HitObjects]`를 찾아 판단한다. 141개 채보는 `osu file format` 줄 없이 `//output from TaroNuke's unity editor`로 시작하고 `[HitObjects]`가 1600바이트 뒤에도 있다. **실패했던 방법:** 앞 512바이트만 보던 예전 코드는 59개 채보(Waiting, NO SIGNAL 등)를 경고 없이 빠뜨렸다.
- **오프셋 한계(2026-12-22):** 에디터가 ±60000ms로 자르므로 여기서 먼저 자르고 경고한다(닷넷판과 같음).

## 음원 찾기 (2026-12-24)

- **게임이 음원을 고르는 방법:** `RhythmTracker`가 FMOD `getSoundInfo(곡 이름)`을 부른다. 곡 이름은 곡 표의 `Song.name`이고(대소문자 가림), 뱅크의 `STBL` 조각에 "이름 해시 → 샘플 번호"가 있다. 해시는 Bob Jenkins lookup3(hashlittle2, 값 `b<<32|c`)이다. `STBL` = u32 1, u32 묶음 번호, u16 개수, u64 해시(오름차순), u16 개수, u24 샘플 번호. `SNDH` = u16 표시, u16 8, 묶음마다 u32 위치·크기.
- **DLC 음원**은 `.dlc` 번들 안 TextAsset에 뱅크째로 들어 있다(`chicago` 43MB, `deluxeedition` 32MB). 곡 이름은 본편과 겹치지 않는다.
- **실패했던 방법:** 비트맵의 `AudioFilename`은 대부분 `audio.mp3`이고 `Master.bank`에는 이름이 `audio`인 샘플이 65개다. 이 판은 틀린 음원을 고르지는 않았지만 이름으로 가릴 수 없는 87곡을 "미매칭"으로 두었다. **샘플 이름 비교를 앞세우지 말 것.** 이름 비교는 표에 없는 곡(`beat has a bad day`, `RETUNED`)에만 쓰고, `audio`·`song`·`music`·`bgm`은 이름으로 치지 않는다.
- **결과:** 157곡 중 155곡. 153곡은 표로, 2곡은 이름으로 찾는다. `Empty Diary ~acoustic ver~`와 `retuned_wip_moped`는 게임에도 음원이 없다. 게임의 `fmodstudio.dll`에 직접 물은 168개 이름과 모두 같고, 닷넷판과 Rust판이 고른 음원도 157곡 모두 같다.
- 한 제목에 다른 음원이 섞인 곡(Forever Now, Infinity Chase, PRONTO A MOLTO, PROPER RHYTHM)은 채보가 많은 쪽 음원을 꺼내고 나머지가 몇 개인지 경고한다.
- 코드: `fsb5.rs`의 `BankIndex`·`hash_key`·`read_sound_table`, `scanner.rs`의 `match_audio`. DLC 뱅크는 스캔할 때 목록만 읽고 추출할 때 번들을 다시 연다(`BankSource::Asset`).

## 노트를 놓는 격자 (2026-12-23)

- 노트와 BPM 변경은 한 마디 **768분할**에 반올림해 놓고, 줄 길이는 최대공약수로 줄인다(`src-tauri/src/bms_exporter.rs`의 `fine_tick`). 닷넷판 `BmsEventGrid.BasePos`와 같은 규칙이며, 두 판을 함께 고친다.
- 예전에는 192분할에 먼저 반올림하고 칸이 겹칠 때만 768분할을 썼다. 그래서 5·7연음처럼 격자 밖에 놓인 노트가 최대 1/384마디(BPM 120에서 5.2ms) 어긋났다. **192분할로 되돌리지 말 것.**
- 전체 836개 채보를 모드 파서로 다시 읽은 비교: 3ms 넘게 어긋난 노트 315 → 0개(28개 채보 → 0개, 최대 2.49ms). 합쳐진 208개는 장난 채보 `ambush unwinnable`에서 한 순간에 8개 넘게 겹친 `Brawl`이다. **변속·스윙이 들어간 채보는 다시 뽑는 편이 좋다.**
- **왕복 대조(2026-12-24, 모드 v0.4.4):** 836개 채보 중 어긋난 노트는 `reflecting back. (seven years different remix)` 세 난이도의 38개뿐이다. 이 곡은 같은 레인에서 `Double` 노트가 끝나기 전에 다음 것이 시작하는데, 모드는 같은 레인·종류를 시작→끝 순서로 번갈아 짝지어 겹침을 표현하지 못한다(BMS 규격의 한계, 플립 채널 `18`은 따로 처리됨).
- 두 판 비교(2026-12-23): 829개 채보 중 827개가 두 판에서 완전히 같다. 나머지는 이웃 칸 하나와 `ambush unwinnable`이다.
- 테스트: `grid_*` 포함 `cargo test --lib` 43개 통과.

## 곡 목록과 자켓 (2026-12-23)

- 왼쪽 목록은 리듬게임 곡 목록처럼 **맨 왼쪽에 자켓**이 온다. 자켓을 빼거나 글자만 있는 목록으로 되돌리지 말 것(사용자 요청). 닷넷판 `unbeatable-bms-viewer`도 같은 모양이다.
- 자켓 출처: 곡 표가 가리키는 Sprite. 본편은 `resources.assets`의 `BeatmapIndex`, DLC는 각 `.dlc`의 `DlcSongIndex`이고 곡 한 개의 칸 순서가 같다(`covers.rs`). 비트맵 TextAsset의 PathId로 곡과 짝을 짓는다. 이야기에서만 나오는 26곡은 자켓이 없다.
- 제목 출처: 비트맵 머리말의 제목·아티스트(전과 같음).
- 상세 화면에도 커버가 나오고 폴더째 추출에 `cover.png`가 들어간다(전에는 커버를 아예 읽지 않았다).
- 화면에 보이는 제목·아티스트는 목록과 상세 제목에만 쓴다. BMS의 `#TITLE`과 추출 폴더 이름은 전과 같다.
- `src-tauri/src/jackets/`, `src/SongRow.tsx`, `src/song-row.css`는 `-rs` 뷰어 8곳이 함께 쓰는 같은 파일이다. **한 곳만 고치지 말 것.** 게임마다 다른 것은 자켓 위치(`JacketRef`)와 제목(`ListRow`)을 정하는 부분뿐이다.
- 읽는 방식: 줄은 가상 목록이 아니라 `<img loading="lazy">`로 그린다. 보이는 줄의 그림을 `http://jacket.localhost/<곡 ID>`로 요청하면 `jackets::serve`가 작업자 2개로 읽는다. 방금 보인 것이 먼저고, 한 파일은 한 작업자만 연다. 번들은 풀지 않고 필요한 조각만 읽는다.
- 줄인 그림(짧은 변 112px PNG)은 `%LOCALAPPDATA%\hwa-bms-viewer-rs\jackets\unbeatable`에 남아 다음 실행 때 바로 나온다. 게임 파일의 크기나 수정 시각이 바뀌면 새로 읽고, 4000장을 넘으면 오래된 것부터 지운다. 폴더를 통째로 지워도 된다.
- 화면 배치: `.workspace`의 오른쪽 칸은 `minmax(0, 1fr)`이다. `1fr`로 두면 긴 BMS 줄이 칸을 창보다 넓게 밀어내 추출·복사·저장 버튼이 잘린다(DEFLATE에서 실제로 잘려 있었다).
- 자켓을 읽지 못하면 ♪ 칸으로 두고 목록·변환·추출은 그대로 돌아간다.
- 확인: 단위 시험 39개. 실제 게임 자료로 모든 곡의 제목·아티스트·자켓을 읽어 닷넷판과 대조했고, 앱을 띄워 목록·선택·체크·중간으로 바로 내리기를 확인했다.
  - 모든 곡 표로 뽑기: `$env:JACKET_ROWS="C:\경로\rows.tsv"; cargo test --release --lib -- --nocapture`
