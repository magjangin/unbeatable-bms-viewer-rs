[한국어](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

> この文書は韓国語 README の翻訳です。

# unbeatable-bms-viewer-rs

**UNBEATABLE** 専用のスタンドアロン BMS・BGM 抽出ビューアです。
C#/.NET 10 + Avalonia で作られた `unbeatable-bms-viewer` を **Tauri v2 + Rust + React** に移植したバージョンです。

## 主な機能
- 本編の `UNBEATABLE_Data\resources.assets` と DLC バンドル `UNBEATABLE_Data\StreamingAssets\DLC\*.dlc` から公式ビートマップを探します。TypeTree のない Unity 6 アセットも直接読み込みます。
- `UNBEATABLE_Data\StreamingAssets\BGM.bank` / `Master.bank`（FMOD）から FSB5 サンプルの一覧を読み込み、楽曲に合うサンプルを単独の `.fsb` にまとめ直して FFmpeg で変換します。
- `osu file format v14` ビートマップを読み込み、ノーツの種類（`Default`、`Dodge`、`Setpiece`、`Hold`、`Double`、`Spam`、`Brawl`）を判別します。
- ビートマップを `#BMSEDITER_PROFILE unbeatable` 仕様の `.bms` に戻します。
- 本編/DLC のグループフィルター、音源がマッチした楽曲のみの表示、複数キーワードでの検索、難易度別の BMS プレビュー・コピー・保存、元の `.osu` の表示に対応しています。
- チェックした楽曲または現在の楽曲を抽出します。音源形式（`ogg` / `mp3` / `wav` / `flac`）と含める項目（`전 난이도 .bms`（全難易度の `.bms`）、`원본 .osu`（元の `.osu`）、`음원 메타데이터 태그`（音源メタデータタグ）、`단일 폴더(Flat) 저장`（単一フォルダ（Flat）に保存））を選べます。

## BMS 変換仕様
- `#BMSEDITER_PROFILE unbeatable`
- チャンネル: 右 Top / Mid / Low `16` / `11` / `12`、左 Top / Mid / Low `13` / `14` / `15`、Flip / Center `18`
- BPM 変化はチャンネル `08`
- 1 小節あたり 192 ティックで配置したあと、最大公約数で約分します。

## 技術スタック
- Tauri 2（`tauri-plugin-dialog`）
- Rust: `rayon`, `lz4_flex`, `lzma-rs`, `lofty`
- React 19 + TypeScript + Vite

UnityFS バンドル、Unity 6 SerializedFile、FMOD FSB5 は外部ツールを使わず、Rust のコードで直接読み込みます。

## 必要環境
- Windows
- Node.js と npm
- Rust ツールチェーン（`cargo`）と Tauri v2 のビルド環境
- FFmpeg: 音源の変換に使います。`C:\ffmpeg\bin\ffmpeg.exe` または `PATH` 上にある `ffmpeg.exe` を探します。
- ゲームのインストールフォルダ: アプリが既定のパスを先に探します。見つからない場合は、アプリ上で直接選択してください。

## ビルドと実行
```powershell
npm install
npx tauri dev                 # 開発モードで実行
npx tauri build --no-bundle   # Release の単一実行ファイルを作成
```
実行ファイルは `src-tauri\target\release\unbeatable-bms-viewer-rs.exe` に作成されます。

## テスト
```powershell
cd src-tauri
cargo test --release -- --nocapture
```
ゲームフォルダが見つからない場合、実際のゲームフォルダを使うテストはスキップされます。
