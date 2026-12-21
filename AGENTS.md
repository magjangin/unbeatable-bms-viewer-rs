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
  - 총 **148곡 / 777개 차트**, FSB5 샘플 **481개** (오디오 매칭 **66곡**, 일반 `audio`/`song`/`music`/`bgm` 스템 오매칭 방지 적용)
  - 전체 병렬 인덱싱 소요: **418 ms**

## 2. 아키텍처 및 주요 모듈
- **Rust 백엔드 (`src-tauri/src/`):**
  - `unity_bundle.rs`: `UnityFS` 스트리밍 로더(`open_assets_only`) 및 Unity 6 `SerializedFile` v22 파서 + `read_text_asset_direct` 바이너리 리더 (LZMA `<5B`/상한 512 MiB·LZ4 비율/상한·`info_at_end` 헤더 겹침 방지·`checked_add`/`try_reserve_exact`·TypeTree 깊이 128/음수 길이/`Array` 사전 개수 검증/0바이트 `Array` 가드)
  - `osu_parser.rs`: `osu file format v14` 단일 패스 헤더/타이밍/히트오브젝트 파서 (UTF-8 BOM 제거, `TitleUnicode`/`ArtistUnicode` 우선권 고정, 비유한/극소 `beat_len`(`MAX_BPM = 1_000_000.0`)·비유한 `x`/`time_ms`/`end_ms` 가드, `f64` 단계 레인 `1..=6` 클램핑)
  - `bms_exporter.rs`: `#BMSEDITER_PROFILE unbeatable` 역변환기 (`16/11/12` 우측 Top/Mid/Low, `13/14/15` 좌측 Top/Mid/Low, `18` Flip/Center, `08` 변속, 192틱 GCD 축약; `#BMSEDITER_OFFSET`, 384/768 세분화, 헤더 개행/제어 문자 정제, 비유한 BPM/오프셋 및 마디 상한 `99_999` 가드)
  - `fsb5.rs`: `.bank` 파일 4 MiB 청크 스트리밍 `FSB5` 인덱싱(`read_exact`로 short read 조기 중단 방지, 거짓 매직 OOM/오버플로 방지: `shdr_size >= num_samples * 8`, `MAX_FSB5_TABLE_BYTES = 64 MiB`, `data_off <= data_size`, `try_reserve_exact`) 및 `write_single_sample_fsb` 스트리밍 추출(단일 샘플 `.fsb` 재조립 시 이중 버퍼 할당 제거)
  - `scanner.rs`: `rayon` 병렬 스캔(`scan_library_with_warnings`로 번들/DLC 폴더 읽기/파싱 오류 노출, `sort_by_cached_key` 정렬 최적화)·일괄 추출(`TempFileGuard` RAII 임시 파일 정리, `flat_layout` 교차 곡 파일 충돌 방지, 포맷 사전 검증/중복 제거, 태그 삽입 실패 경고 기록), FFmpeg(`ogg`/`mp3`/`wav`/`flac`) 변환 및 `lofty` 태그 삽입
  - `lib.rs` / `models.rs`: Tauri IPC 커맨드 (`get_default_paths`, `load_library`, `load_song_detail`, `export_songs`, `save_text_file`, `open_folder`), 단일 `Mutex<LibraryState>` 원자적 재스캔 교체(`std::mem::take`로 응답 생성 시 `.osu` 원문 이중 복제 제거, 독점 락 `.unwrap()` 제거, `open_folder` 디렉터리 검증, 빈 경로 검증, ID 중복 제거, `IndexResponse.scanWarnings`) 및 단위/실측 테스트 18개
- **React 프론트엔드 (`src/`):**
  - 다크 모드 UI (`App.tsx`, `styles.css`, `types.ts`), Vite dev port `1429`
  - 게임 폴더 선택·병렬 스캔(`scanSeqRef`·StrictMode 취소 가드로 경합 방지, 재스캔 시 `libraryVersion`으로 상세 갱신, 곡 로드 중 복사/저장/현재 곡 추출 비활성화 및 실패 시 이전 상세 초기화), 스캔 경고 배너 표시, 다이얼로그 오류 처리, 추출 전 빈 출력 경로/항목 미선택 검증
  - 소스 그룹(본편/DLC)·음원 매칭 필터, 다중 키워드 검색, 체크박스 선택 일괄 추출, 난이도별 BMS/원본 `.osu` 뷰어·복사·저장, 추출 결과 및 폴더 열기

## 3. 빌드 · 테스트 · 패키징 명령
```powershell
# 프론트엔드 빌드 (TypeScript + Vite)
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs"
npm install
npm run build

# Rust 단위 + 실게임 실측 테스트 (18 passed) 및 정적 점검
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs\src-tauri"
cargo test --release -- --nocapture
cargo clippy --all-targets

# 단일 Release .exe 패키징
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs"
npx tauri build --no-bundle
```

- **단일 실행 파일:** `H:\source\repos\unbeatable-bms-viewer-rs\src-tauri\target\release\unbeatable-bms-viewer-rs.exe` (`11.28 MB` / `11,824,128 bytes`)
- **식별자 / 제품명:** `com.hwayoungwang.unbeatable-bms-viewer-rs` / `UNBEATABLE BMS Viewer RS`
