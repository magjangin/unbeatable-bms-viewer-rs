[한국어](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

> 本文是韩文 README 的翻译。

# unbeatable-bms-viewer-rs

**UNBEATABLE** 专用的独立 BMS · BGM 提取查看器。
本项目是将基于 C#/.NET 10 + Avalonia 开发的 `unbeatable-bms-viewer` 移植到 **Tauri v2 + Rust + React** 的版本。

## 主要功能
- 从本篇的 `UNBEATABLE_Data\resources.assets` 和 DLC 资源包 `UNBEATABLE_Data\StreamingAssets\DLC\*.dlc` 中查找官方谱面（beatmap）。没有 TypeTree 的 Unity 6 资源也能直接读取。
- 从 `UNBEATABLE_Data\StreamingAssets\BGM.bank` / `Master.bank`（FMOD）读取 FSB5 采样列表，将与曲目对应的采样重新打包为独立的 `.fsb`，再用 FFmpeg 转换。
- 读取 `osu file format v14` 谱面，区分音符类型（`Default`、`Dodge`、`Setpiece`、`Hold`、`Double`、`Spam`、`Brawl`）。
- 将谱面还原为 `#BMSEDITER_PROFILE unbeatable` 规格的 `.bms`。
- 支持本篇/DLC 分组筛选、仅显示已匹配音频的曲目、多关键词搜索、按难度预览·复制·保存 BMS，以及查看原始 `.osu`。
- 可导出勾选的曲目或当前曲目。可选择音频格式（`ogg` / `mp3` / `wav` / `flac`）和包含项（`전 난이도 .bms`（全难度 `.bms`）、`원본 .osu`（原始 `.osu`）、`음원 메타데이터 태그`（音频元数据标签）、`단일 폴더(Flat) 저장`（保存到单一文件夹，平铺））。

## BMS 转换规格
- `#BMSEDITER_PROFILE unbeatable`
- 通道：右侧 Top / Mid / Low 为 `16` / `11` / `12`，左侧 Top / Mid / Low 为 `13` / `14` / `15`，Flip / Center 为 `18`
- BPM 变化使用通道 `08`
- 按每小节 192 tick 排布后，再用最大公约数化简。

## 技术栈
- Tauri 2（`tauri-plugin-dialog`）
- Rust：`rayon`、`lz4_flex`、`lzma-rs`、`lofty`
- React 19 + TypeScript + Vite

UnityFS 资源包、Unity 6 SerializedFile 和 FMOD FSB5 均由 Rust 代码直接读取，无需外部工具。

## 环境要求
- Windows
- Node.js 和 npm
- Rust 工具链（`cargo`）和 Tauri v2 构建环境
- FFmpeg：用于音频转换。会查找 `C:\ffmpeg\bin\ffmpeg.exe` 或 `PATH` 中的 `ffmpeg.exe`。
- 游戏安装目录：应用会先查找默认路径，找不到时在应用中手动选择即可。

## 构建与运行
```powershell
npm install
npx tauri dev                 # 以开发模式运行
npx tauri build --no-bundle   # 生成 Release 单文件可执行程序
```
可执行文件会生成在 `src-tauri\target\release\unbeatable-bms-viewer-rs.exe`。

## 测试
```powershell
cd src-tauri
cargo test --release -- --nocapture
```
如果找不到游戏文件夹，将跳过针对实际游戏文件夹的测试。
