[한국어](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

# unbeatable-bms-viewer-rs

**UNBEATABLE** 전용 독립 BMS · BGM 추출 뷰어입니다.
C#/.NET 10 + Avalonia로 만든 `unbeatable-bms-viewer`를 **Tauri v2 + Rust + React**로 옮긴 버전입니다.

## 주요 기능
- 곡 목록: 게임 화면처럼 맨 왼쪽에 자켓이 보이고 제목·아티스트로 검색됩니다. 커버는 상세 화면에도 나오고 폴더째 추출에 `cover.png`로 들어갑니다.
- 본편 `UNBEATABLE_Data\resources.assets`와 DLC 번들 `UNBEATABLE_Data\StreamingAssets\DLC\*.dlc`에서 공식 비트맵을 찾습니다. TypeTree가 없는 Unity 6 에셋도 직접 읽습니다.
- `UNBEATABLE_Data\StreamingAssets\BGM.bank` / `Master.bank`(FMOD)에서 FSB5 샘플 목록을 읽고, 곡에 맞는 샘플을 단독 `.fsb`로 다시 묶어 FFmpeg로 변환합니다.
- `osu file format v14` 비트맵을 읽어 노트 종류(`Default`, `Dodge`, `Setpiece`, `Hold`, `Double`, `Spam`, `Brawl`)를 가립니다.
- 비트맵을 `#BMSEDITER_PROFILE unbeatable` 규격의 `.bms`로 되돌립니다.
- 본편/DLC 그룹 필터, 음원이 매칭된 곡만 보기, 여러 키워드 검색, 난이도별 BMS 미리보기·복사·저장, 원본 `.osu` 보기를 지원합니다.
- 체크한 곡이나 현재 곡을 추출합니다. 음원 형식(`ogg` / `mp3` / `wav` / `flac`)과 포함 항목(전 난이도 `.bms`, 원본 `.osu`, 음원 메타데이터 태그, 단일 폴더(Flat) 저장)을 고를 수 있습니다.

## BMS 변환 규격
- `#BMSEDITER_PROFILE unbeatable`
- 채널: 오른쪽 Top / Mid / Low `16` / `11` / `12`, 왼쪽 Top / Mid / Low `13` / `14` / `15`, Flip / Center `18`
- BPM 변경은 채널 `08`
- 마디당 192틱으로 배치한 뒤 최대공약수로 줄입니다.

## BMS 출력 규칙
- **오프셋:** 첫 번째 uninherited 타이밍 포인트의 시각(ms)을 마디 0이 시작하는 음원 시각으로 봅니다(파서 시간 모델과 동일). 이 시각을 `T0`초라 하면 `#BMSEDITER_PROFILE` 바로 아래에 `#BMSEDITER_OFFSET <-T0×1000>`(ms, 최대 소수 4자리, 0이면 생략)을 씁니다. 에디터 기준으로 차트 시간 = 음원 시간 + ms/1000이므로 모든 노트에서 차트 시간 − 음원 시간이 같은 값이 됩니다. 마디 0보다 앞선 노트가 있으면 정수 마디만큼 리드인을 붙이고 오프셋에 반영합니다.
- **겹침 처리:** 같은 채널·같은 칸에 이벤트가 겹쳐도 덮어쓰지 않습니다. 겹치거나 192 분할로는 위치가 반올림되는 마디 줄만 384 → 768 분할로 세분화하고, 768에서도 겹치면(동시 노트, 홀드 끝 = 다음 홀드 시작) 홀드 끝 마커는 제자리에 두고 다른 이벤트를 1/768 마디 간격의 옆 빈 칸(단노트는 최대 4칸)으로 옮깁니다. 그래도 자리가 없을 때만 합치고 개수를 경고로 알립니다.
- **BPM 테이블:** 1e-6 단위로 같은 값을 묶어 `#BPM01`..`#BPMFF`(255개)까지 씁니다. 넘치는 변경은 출력하지 못한 개수를 경고로 알립니다.
- **경고·오류 표시:** 번들·에셋 스캔 경고는 화면 상단 노란 상자와 상태 표시줄에, 변환 경고는 BMS 탭의 노란 상자와 추출 로그에, 태그 삽입 실패나 저장 실패 등 오류는 상태 표시줄과 추출 로그에 사유와 함께 나타납니다.
- **파일 이름:** 금지 문자(`<>:"/\|?*`)와 제어 문자는 `_`로 바꾸고, 120자로 자른 뒤 끝의 공백·마침표를 지웁니다. `CON`·`PRN`·`AUX`·`NUL`·`COM1`–`COM9`·`LPT1`–`LPT9`(대소문자·확장자 무관)에는 `_`를 붙이고, 한 번의 추출 안에서 겹치는 이름에는 번호를 붙입니다.

## 알려진 한계
- inherited(초록선) 타이밍 포인트의 속도 배율은 BMS로 옮기지 않습니다. 노트 시각에는 영향이 없습니다.
- 1/768 마디 옆으로 옮긴 이벤트는 원래 위치와 보통 1/768 마디(120 BPM에서 약 2.6 ms), 한 순간에 여러 노트가 겹친 곳은 최대 4/768 마디 차이가 납니다.
- BPM 종류가 255개를 넘으면 초과분 변경은 출력되지 않고 경고만 표시됩니다.
- 실제 게임 음원(FSB5에서 변환한 파일)과 맞춰 본 싱크 검증은 아직 없습니다.

## 기술 스택
- Tauri 2 (`tauri-plugin-dialog`)
- Rust: `rayon`, `lz4_flex`, `lzma-rs`, `lofty`
- React 19 + TypeScript + Vite

UnityFS 번들, Unity 6 SerializedFile, FMOD FSB5는 외부 도구 없이 Rust 코드로 직접 읽습니다.

## 준비물
- Windows
- Node.js와 npm
- Rust 툴체인(`cargo`)과 Tauri v2 빌드 환경
- FFmpeg: 음원 변환에 씁니다. `C:\ffmpeg\bin\ffmpeg.exe` 또는 `PATH`에 있는 `ffmpeg.exe`를 찾습니다.
- 게임 설치 폴더: 앱이 기본 경로를 먼저 찾아보고, 없으면 앱에서 직접 고르면 됩니다.

## 빌드 및 실행
```powershell
npm install
npx tauri dev                 # 개발 모드로 실행
npx tauri build --no-bundle   # Release 단일 실행 파일 만들기
```
실행 파일은 `src-tauri\target\release\unbeatable-bms-viewer-rs.exe`에 만들어집니다.

## 테스트
```powershell
cd src-tauri
cargo test --release -- --nocapture
```
게임 폴더를 찾지 못하면 실제 게임 폴더 테스트는 건너뜁니다.
