[한국어](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

> 本文是韩文 README 的翻译。

# unbeatable-bms-viewer-rs

**UNBEATABLE** 专用的独立 BMS · BGM 提取查看器。
本项目是将基于 C#/.NET 10 + Avalonia 开发的 `unbeatable-bms-viewer` 移植到 **Tauri v2 + Rust + React** 的版本。

## 主要功能
- 曲目列表：像游戏里一样在最左侧显示封面，可按曲名、艺术家搜索。封面也显示在详情中，并在整个文件夹导出时保存为 `cover.png`。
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

## BMS 输出规则
- **偏移：** 将第一个 uninherited 时间点的时刻（毫秒）视为第 0 小节开始的音频时刻（与解析器的时间模型一致）。 设该时刻为 `T0` 秒，则在 `#BMSEDITER_PROFILE` 下一行写入 `#BMSEDITER_OFFSET <-T0×1000>`（毫秒，最多 4 位小数，为 0 时省略）。编辑器按 谱面时间 = 音频时间 + ms/1000 处理，因此每个音符的 谱面时间 − 音频时间 都相同。若有音符早于第 0 小节，会补整数小节的前导并计入偏移。
- **重叠处理：** 同一通道同一位置的事件不会被覆盖。仅对发生重叠、或 192 细分会使位置被取整的小节行，把细分提高到 384、768；若在 768 仍重叠（同时音符、长按结尾 = 下一长按开头），长按结尾标记保持原位，把另一事件移到相邻 1/768 小节的空位（单音符最多移 4 格）。只有找不到空位时才合并，并以警告显示数量。
- **BPM 表：** 按 1e-6 精度合并相同值，最多写入 `#BPM01`..`#BPMFF`（255 个）。放不下的变速会以警告显示数量。
- **警告与错误：** 资源包与资产扫描警告显示在页面顶部黄色框和状态栏中；转换警告显示在 BMS 标签页的黄色框和导出日志中；标签写入失败或保存失败等错误会连同原因显示在状态栏和导出日志中。
- **文件名：** 禁用字符（`<>:"/\|?*`）和控制字符替换为 `_`，截断到 120 个字符后去掉末尾空格和句点。`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`（不区分大小写，带不带扩展名均算）会加 `_`，同一次导出内重名的文件会加编号。

## 已知限制
- inherited（绿线）时间点的速度倍率不会转入 BMS，不影响音符时机。
- 被移动 1/768 小节的事件与原位置相差约 1/768 小节（120 BPM 时约 2.6 ms），同一时刻有多个音符重叠时最多相差 4/768 小节。
- BPM 种类超过 255 个时，超出的变速不会输出，只显示警告。
- 尚未用实际游戏音频（由 FSB5 转换的文件）验证同步。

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
