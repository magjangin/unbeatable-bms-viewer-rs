[한국어](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

> This is a translation of the Korean README.

# unbeatable-bms-viewer-rs

A standalone viewer for **UNBEATABLE** that extracts BMS and BGM.
It is a port of `unbeatable-bms-viewer` (built with C#/.NET 10 + Avalonia) to **Tauri v2 + Rust + React**.

## Features
- Song list: jackets on the left like the in-game list, with title and artist; the cover is also shown in the detail view and saved as `cover.png` when extracting a folder
- Finds the official beatmaps in the main game's `UNBEATABLE_Data\resources.assets` and the DLC bundles `UNBEATABLE_Data\StreamingAssets\DLC\*.dlc`. It also reads Unity 6 assets that have no TypeTree directly.
- Reads the FSB5 sample lists from `UNBEATABLE_Data\StreamingAssets\BGM.bank` / `Master.bank` (FMOD), repacks the sample that matches each song into a standalone `.fsb`, and converts it with FFmpeg.
- Reads `osu file format v14` beatmaps and identifies the note types (`Default`, `Dodge`, `Setpiece`, `Hold`, `Double`, `Spam`, `Brawl`).
- Converts beatmaps back to `.bms` in the `#BMSEDITER_PROFILE unbeatable` format.
- Supports a main game/DLC group filter, showing only songs with matched audio, multi-keyword search, per-difficulty BMS preview, copy and save, and viewing the original `.osu`.
- Extracts the checked songs or the current song. You can choose the audio format (`ogg` / `mp3` / `wav` / `flac`) and what to include: `전 난이도 .bms` (`.bms` for all difficulties), `원본 .osu` (original `.osu`), `음원 메타데이터 태그` (audio metadata tags), and `단일 폴더(Flat) 저장` (save into a single flat folder).

## BMS Conversion Format
- `#BMSEDITER_PROFILE unbeatable`
- Channels: right Top / Mid / Low `16` / `11` / `12`, left Top / Mid / Low `13` / `14` / `15`, Flip / Center `18`
- BPM changes on channel `08`
- Notes are placed at 192 ticks per measure, then reduced by the greatest common divisor.

## BMS Output Rules
- **Offset:** The time (ms) of the first uninherited timing point is taken as the audio time where measure 0 starts (same as the parser's time model). Calling that time `T0` seconds, `#BMSEDITER_OFFSET <-T0×1000>` (ms, up to 4 decimals, omitted when 0) is written right below `#BMSEDITER_PROFILE`. The editor treats chart time = audio time + ms/1000, so chart time − audio time is the same for every note. If notes come before measure 0, whole lead-in measures are added and folded into the offset.
- **Collisions:** events that land on the same channel and slot are never overwritten. Only a measure line that collides, or whose positions 192 divisions would round, is refined to 384 or 768 divisions; if they still collide at 768 (simultaneous notes, hold end = next hold start), the hold end marker stays in place and the other event moves to a free slot 1/768 measure away (up to 4 slots for tap notes). Only when no slot is free are events merged, and the count is shown as a warning.
- **BPM table:** values equal to 1e-6 are merged and written as `#BPM01`..`#BPMFF` (255 entries). Changes that do not fit are counted in a warning.
- **Warnings and errors:** bundle/asset scan warnings appear in the yellow banner and status bar; conversion warnings appear in the yellow box on the BMS tab and in the export log; errors such as failed tagging or saves appear in the status bar and the export log with the reason.
- **File names:** forbidden characters (`<>:"/\|?*`) and control characters become `_`, names are cut to 120 characters and trailing spaces/dots are removed. `CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9` and `LPT1`–`LPT9` (any case, with or without extension) get a `_`, and duplicate names within one export get a number.

## Known Limitations
- Slider-velocity multipliers from inherited (green) timing points are not carried over to BMS. Note timing is not affected.
- Events moved by 1/768 measure differ from their true position by about 1/768 measure (about 2.6 ms at 120 BPM), or up to 4/768 where several notes share one moment.
- If there are more than 255 distinct BPM values, the extra changes are not written; only a warning is shown.
- Sync has not yet been verified against the actual game audio (converted from FSB5).

## Tech Stack
- Tauri 2 (`tauri-plugin-dialog`)
- Rust: `rayon`, `lz4_flex`, `lzma-rs`, `lofty`
- React 19 + TypeScript + Vite

UnityFS bundles, Unity 6 SerializedFile and FMOD FSB5 are read directly in Rust code, with no external tools.

## Requirements
- Windows
- Node.js and npm
- Rust toolchain (`cargo`) and a Tauri v2 build environment
- FFmpeg: used for audio conversion. The app looks for `C:\ffmpeg\bin\ffmpeg.exe` or an `ffmpeg.exe` on `PATH`.
- Game installation folder: the app checks the default paths first; if it finds none, pick the folder in the app.

## Build & Run
```powershell
npm install
npx tauri dev                 # Run in development mode
npx tauri build --no-bundle   # Build a single Release executable
```
The executable is created at `src-tauri\target\release\unbeatable-bms-viewer-rs.exe`.

## Tests
```powershell
cd src-tauri
cargo test --release -- --nocapture
```
If the game folder is not found, the tests against the real game folder are skipped.
