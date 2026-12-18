[한국어](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

# unbeatable-bms-viewer-rs

**UNBEATABLE** 전용 독립 BMS · BGM 추출 뷰어입니다.
C#/.NET 10 + Avalonia로 만든 `unbeatable-bms-viewer`를 **Tauri v2 + Rust + React**로 옮긴 버전입니다.

## 주요 기능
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
