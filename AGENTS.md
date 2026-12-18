# unbeatable-bms-viewer-rs (`AGENTS.md`)

**UNBEATABLE (Steam App ID `2240620`)** 전용 독립 BMS 뷰어 & 추출기의 **Tauri v2 + Rust + React** 완전 이식판.

## 1. 대상 게임 및 에셋 구조
- **기본 설치 경로:** `H:\steam\steamapps\common\UNBEATABLE`
- **엔진 / 포맷:** Unity 6 (`6000.3.6f1`, `SerializedFile` v22, `enable_type_tree = false`) + UnityFS v8 DLC 번들(`LZ4HC`, `flags & 0x200` 블록 정렬)
- **스캔 대상:**
  - `UNBEATABLE_Data\resources.assets` (본편 공식 비트맵, TypeTree 미포함 TextAsset 직접 바이너리 리더 폴백)
  - `UNBEATABLE_Data\StreamingAssets\DLC\*.dlc` (`chicago.dlc`, `deluxeedition.dlc` — `UnityBundle::open_assets_only` 스트리밍 오픈으로 `.resS` 대용량 디스크 읽기 생략)
  - `UNBEATABLE_Data\StreamingAssets\BGM.bank` / `Master.bank` (FMOD FSB5 v1 Vorbis 멀티샘플 헤더/이름 테이블 스트리밍 인덱싱)
- **실측 결과 (`H:\steam\steamapps\common\UNBEATABLE`):**
  - 총 **134곡 / 695개 차트**, FSB5 샘플 **481개** (오디오 매칭 **58곡**, 일반 `audio`/`song`/`music`/`bgm` 스템 오매칭 방지 적용)
  - 전체 병렬 인덱싱 소요: **421 ms**

## 2. 아키텍처 및 주요 모듈
- **Rust 백엔드 (`src-tauri/src/`):**
  - `unity_bundle.rs`: `UnityFS` 스트리밍 로더(`open_assets_only`) 및 Unity 6 `SerializedFile` v22 파서 + `read_text_asset_direct` 바이너리 리더
  - `osu_parser.rs`: `osu file format v14` 헤더/타이밍/히트오브젝트 파서 (`lane 5` Flip/Center 토글, `Default`/`Dodge`/`Setpiece`/`Hold`/`Double`/`Spam`/`Brawl` 판별)
  - `bms_exporter.rs`: `#BMSEDITER_PROFILE unbeatable` 역변환기 (`16/11/12` 우측 Top/Mid/Low, `13/14/15` 좌측 Top/Mid/Low, `18` Flip/Center, `08` 변속, 192틱 GCD 축약; 첫 타이밍 포인트 기준 `#BMSEDITER_OFFSET`, 겹친 칸은 덮어쓰지 않고 384/768 세분화로 보존 — README "BMS 출력 규칙" 참고)
  - `fsb5.rs`: `.bank` 파일에서 `FSB5` 메타데이터만 인덱싱하고 단일 샘플 독립 `.fsb`로 재조립 (`data_offset` 비트 6..34 클리어)
  - `scanner.rs`: `rayon` 병렬 스캔/일괄 추출, FFmpeg(`ogg`/`mp3`/`wav`/`flac`) 변환 및 `lofty` 태그 삽입
  - `lib.rs`: Tauri IPC 커맨드 (`get_default_paths`, `load_library`, `load_song_detail`, `export_songs`, `save_text_file`, `open_folder`) 및 단위/실측 테스트
- **React 프론트엔드 (`src/`):**
  - 다크 모드 UI (`App.tsx`, `styles.css`, `types.ts`), Vite dev port `1429`
  - 게임 폴더 선택·병렬 스캔, 소스 그룹(본편/DLC)·음원 매칭 필터, 다중 키워드 검색, 체크박스 선택 일괄 추출, 난이도별 BMS/원본 `.osu` 뷰어·복사·저장, 추출 결과 및 폴더 열기

## 3. 빌드 · 테스트 · 패키징 명령
```powershell
# 프론트엔드 빌드
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs"
npm install
npm run build

# Rust 단위 + 실게임 실측 테스트 (경고 0개)
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs\src-tauri"
cargo test --release -- --nocapture

# 단일 Release .exe 패키징
Set-Location "H:\source\repos\unbeatable-bms-viewer-rs"
npx tauri build --no-bundle
```

- **단일 실행 파일:** `H:\source\repos\unbeatable-bms-viewer-rs\src-tauri\target\release\unbeatable-bms-viewer-rs.exe` (`11.28 MB` / `11,824,128 bytes`)
- **식별자 / 제품명:** `com.hwayoungwang.unbeatable-bms-viewer-rs` / `UNBEATABLE BMS Viewer RS`
