[한국어](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

> この文書は韓国語 README の翻訳です。

# unbeatable-bms-viewer-rs

**UNBEATABLE** 専用のスタンドアロン BMS・BGM 抽出ビューアです。
C#/.NET 10 + Avalonia で作られた `unbeatable-bms-viewer` を **Tauri v2 + Rust + React** に移植したバージョンです。

## 主な機能
- 曲リスト：ゲーム画面のように左端にジャケットを表示し、曲名・アーティストで検索できます。ジャケットは詳細画面にも表示され、フォルダーごとの抽出では `cover.png` として保存されます。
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

## BMS 出力ルール
- **オフセット:** 最初の uninherited タイミングポイントの時刻（ms）を小節 0 が始まる音源時刻とみなします（パーサーの時間モデルと同じ）。 この時刻を `T0` 秒とすると、`#BMSEDITER_PROFILE` の直後に `#BMSEDITER_OFFSET <-T0×1000>`（ms、小数 4 桁まで、0 なら省略）を書きます。エディタではチャート時間 = 音源時間 + ms/1000 なので、すべてのノートでチャート時間 − 音源時間が同じ値になります。小節 0 より前のノートがある場合は整数小節のリードインを付け、オフセットに反映します。
- **重なりの処理:** 同じチャンネル・同じ位置のイベントは上書きしません。重なる、または 192 分割では位置が丸められる小節行だけ 384 → 768 分割に細かくし、768 でも重なる場合（同時ノート、ホールド終端 = 次のホールド始点）はホールド終端マーカーをその場に残し、もう一方を 1/768 小節間隔の隣の空き位置（単ノートは最大 4 つ先）へ移します。空きがない場合のみ統合し、件数を警告で表示します。
- **BPM テーブル:** 1e-6 単位で同じ値をまとめ、`#BPM01`..`#BPMFF`（255 個）まで書きます。収まらない変更は件数を警告で表示します。
- **警告・エラー表示:** バンドル・アセットのスキャン警告は画面上部の黄色いボックスとステータスバーに、変換警告は BMS タブの黄色いボックスと抽出ログに、タグ書き込み失敗や保存失敗などのエラーはステータスバーと抽出ログに理由付きで表示されます。
- **ファイル名:** 禁止文字（`<>:"/\|?*`）と制御文字は `_` に置き換え、120 文字で切ってから末尾の空白・ピリオドを削除します。`CON`・`PRN`・`AUX`・`NUL`・`COM1`–`COM9`・`LPT1`–`LPT9`（大文字小文字・拡張子を問わない）には `_` を付け、1 回の抽出内で重複する名前には番号を付けます。

## 既知の制限
- inherited（緑線）タイミングポイントの速度倍率は BMS に移しません。ノートの時刻には影響しません。
- 1/768 小節ずらしたイベントは本来の位置と約 1/768 小節（120 BPM で約 2.6 ms）、同じ瞬間に複数のノートが重なる場所では最大 4/768 小節ずれます。
- BPM の種類が 255 を超えると、超過分の変更は出力されず警告のみ表示されます。
- 実際のゲーム音源（FSB5 から変換したファイル）での同期検証はまだ行っていません。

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
