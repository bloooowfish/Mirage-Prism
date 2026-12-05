<div align="center">

# Mirage Prism

[English](README.md) | [한국어](README.ko.md) | 日本語

FFXIVのゲーム内ハウジング表現をできる限り忠実に再現することを目指した、スタンドアロン型ハウジングシミュレーター / エディターです。

[![Download Latest Release](https://img.shields.io/badge/Download-Latest_Release-2ea44f?style=for-the-badge&logo=github)](../../releases/latest)

[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
[![Build](../../actions/workflows/ci.yml/badge.svg)](../../actions/workflows/ci.yml)
[![Support on Ko-fi](https://img.shields.io/badge/Ko--fi-Support-FF5E5B?style=flat-square&logo=ko-fi&logoColor=white)](https://ko-fi.com/blooowfish)

</div>

| FFXIV | Mirage Prism |
| :---: | :---: |
| ![FFXIV](assets/preview/01-pond-game.webp) | ![Mirage Prism](assets/preview/01-pond-app.webp) |

<p align="center"><a href="PREVIEW.md">その他の比較スクリーンショットを見る →</a></p>

## 概要

Mirage Prism は、ご自身の PC にあるクライアントデータを使って、ゲーム内に近いハウジングの表示をオフラインでプレビューおよび設計できるハウジングツールです。

- **FFXIV のゲーム内表現を忠実に再現**: ローカルのクライアントデータをもとに、ゲーム内に近いライティング、影、エフェクト、天候や時間帯、調度品および扉のアニメーションを再現します。
- **室内および庭の統合編集**: S、M、L サイズのハウスやアパルトメント、FC 個室、各階の内装、内装のリフォーム、庭具、ハウジングエリアの景観までまとめて編集できます。
- **配置ツールおよびギミック調度品への対応**: ギズモ移動と回転、スナップ（壁面自動吸着の一括切替を含む）、グループ化、整列、カスタムデザイン、配置ルールチェック、買物リスト（**FFXIV Teamcraft** へのワンクリックインポート・HTML/TXT チェックリスト）に加えて、染色、壁紙や絵画、水槽、雇用 NPC、スイッチ、扉の開閉状態も編集できます。
- **`ReMakePlacePlugin` との連携重視**: ゲーム内の **ReMakePlacePlugin** へ意図した配置そのままに反映し、ゲーム内での編集結果もきれいに読み戻せる往復互換性を重視しています。
- **多言語対応**: 日本語、英語、韓国語 UI に対応し、他リージョンのクライアントフォルダーを追加して他言語の調度品名やカララント名でも検索できます。

## 動作環境およびクイックスタート

### 動作環境

- **OS**: Windows 10 / 11 (x64)
- **ゲームデータ**: ローカルにインストールされた **FINAL FANTASY XIV 7.x（黄金のレガシー）** 以降
  - Mirage Prism は著作権のあるゲームファイルを含めたり再配布したりせず、ローカルファイルを読み取り専用で参照するのみで、ゲームクライアントへのインジェクションやメモリ改変は一切行いません。
  - **7.58h1（2026.11.25.0000.0000）** で動作確認済みです。

### はじめ方

1. [**GitHub Releases**](../../releases/latest) から最新のアーカイブをダウンロードし、任意のフォルダーに展開します。
2. `mirage-prism.exe` を起動し、初期設定で FFXIV のインストールフォルダー（`game/` または上位フォルダー）を指定します。
3. プリセットを開くか、空のハウスからレイアウトの作成を始めます。

### `ReMakePlace` 互換範囲

Mirage Prism は **`ReMakePlacePlugin`** との高い互換性（アプリ上の見た目どおりにゲーム内へ配置でき、ゲーム内で修正して書き出したレイアウトをそのまま読み戻せること）を主な目標としています。スタンドアロン版 **ReMakePlace デスクトップアプリ** との 1 対 1 の機能および表現の一致までは目標とせず、共有 JSON フォーマットやカスタムデザインの読み込み範囲で可能な限り対応しています。

- **Mirage Prism → ゲーム内**: Mirage Prism でレイアウト JSON を保存または書き出し、`ReMakePlacePlugin` の `ImportLayout` から読み込みます。
- **ゲーム内 → Mirage Prism**: ゲーム内で配置を調整し、`ReMakePlacePlugin` の `ExportLayout` で書き出した JSON を Mirage Prism で開き直すと、位置、回転、内装と外装、ハウスサイズ、染色、素材、扉の開閉状態の変更が自動的に反映されます。

## ソースからのビルド

### 事前準備

- Windows x64 環境および Rust ツールチェイン（`edition = 2024`）

```powershell
# リリースビルド
cargo build --release

# 起動
.\target\release\mirage-prism.exe
```

### ワークスペース構成

| クレート | パス | 役割 |
|---|---|---|
| `ffxiv-assets` | `crates/ffxiv-assets/` | CPU 専用 SqPack、Excel、シェーダー、環境、VFX、キャラクターアセットパーサー |
| `ffxiv-scene` | `crates/ffxiv-scene/` | CPU 専用シーン IR、SGB タイムラインおよびコントローラー、コリジョン、カメラおよびレンダー DTO |
| `ffxiv-renderer` | `crates/ffxiv-renderer/` | Direct3D 11 ディファード、GTAO、SSR、シャドウ、VFX、ポストプロセスレンダラー |
| `mirage-housing` | `crates/mirage-housing/` | ハウジングカタログ、エディターカーネル、SQLite リーダー、MakePlace/RMP コーデック、設定および多言語処理 |
| `mirage-ui` | `crates/mirage-ui/` | 純粋 `egui` HUD、パネル、ドロワー、テーマ、アイコンアトラス |
| `mirage-prism` | `src/` | Win32 ウィンドウおよび D3D11 ホスト、ランチャー、オーバーレイ連携、ライブブリッジ |

### 検証ゲート

```powershell
# 高速チェック（フォーマット、ソースガードレール、dev clippy、ゲームおよび DB 不要のロジックと一時 SQLite テスト）
.\scripts\check.ps1 -Mode quick

# フルリリースゲート（全 clippy マトリクス、ローカルアセットを含む全テストおよびリリースビルドテスト、PE 監査）
.\scripts\check.ps1 -Mode full
```

## ポータブルデータ、ログおよびシェーダーキャッシュ

Mirage Prism が生成するすべてのユーザーデータとキャッシュは、`mirage-prism.exe` と同じディレクトリの `data/` フォルダーにまとめて保存されます（書き込み権限がない場合は `%LOCALAPPDATA%\Mirage Prism\` に保存されます）。

- `data/settings.json` — アプリ設定・グラフィック・ディスプレイ設定
- `data/presets/` — 保存したレイアウト、カスタムデザイン (`designs/`)、自動保存 (`autosave/`)、ゴミ箱 (`trash/`)
- `data/captures/` — ビューポートのスクリーンショット
- `data/logs/` — 診断ログ（`MIRAGE_PRISM_LOG_DIR` で保存先変更、`MIRAGE_PRISM_LOG=warn,mirage_prism=debug` でレベル調整）
- `data/cache/shaders/` — コンパイル済み組み込み HLSL DXBC シェーダーキャッシュ（合計 `64 MiB` 超過時に自動整理）

- `MIRAGE_PRISM_DATA_DIR` 環境変数で基準データフォルダーを、`MIRAGE_PRISM_PRESETS_DIR` でプリセットフォルダーを変更できます。
- **オプション → インターフェース → 診断とキャッシュ**からログやシェーダーキャッシュフォルダーを開いたりキャッシュを削除できます。`data/cache/shaders/` を手動で削除しても、次回の起動・読み込み時に自動で再生成されます。
- バグ報告の際は、`mirage-prism-fatal-…` または `mirage-prism-panic-…` ファイルと、同じセッション ID を共有する分割ログファイルをあわせて添付してください。

## クレジットおよびサードパーティライセンス

Mirage Prism は以下のオープンソースライブラリを使用して構築されています。

| プロジェクト | 作者 / アップストリーム | ライセンス | 役割 |
|---|---|---|---|
| [Physis](https://github.com/redstrate/Physis) | Joshua Goins (`redstrate`) | `GPL-3.0-or-later` | FFXIV SqPack およびバイナリアセット解析 |
| [egui](https://github.com/emilk/egui) (`epaint_default_fonts`) | Emil Ernerfeldt & contributors | `MIT OR Apache-2.0`（同梱フォント: `OFL-1.1`, `Ubuntu-font-1.0`） | Immediate-mode GUI フレームワーク |
| [windows-rs](https://github.com/microsoft/windows-rs) (`windows`, `windows-version`) | Microsoft | `MIT OR Apache-2.0` | Win32 および Direct3D 11 バインディング |
| [glam](https://github.com/bitshifter/glam-rs) | Cameron Hart (`bitshifter`) | `MIT OR Apache-2.0` | 3D 線形代数演算 |
| [libsqlite3-sys](https://github.com/rusqlite/rusqlite) | rusqlite contributors | `MIT`（同梱 SQLite: Public Domain） | 読み取り専用 SQLite バインディング |
| [serde](https://github.com/serde-rs/serde) & [serde_json](https://github.com/serde-rs/json) | Erick Tryzelaar & David Tolnay | `MIT OR Apache-2.0` | シリアライズおよび MakePlace JSON コーデック |
| [bytemuck](https://github.com/Lokathor/bytemuck) | Daniel Campbell (`Lokathor`) | `Zlib OR Apache-2.0 OR MIT` | GPU 定数および頂点バッファキャスト |
| [png](https://github.com/image-rs/image-png) | image-rs contributors | `MIT OR Apache-2.0` | PNG スクリーンショット出力 |
| [tracing](https://github.com/tokio-rs/tracing) & `tracing-subscriber` | Tokio contributors | `MIT` | 構造化診断ログ |
| [anyhow](https://github.com/dtolnay/anyhow) | David Tolnay | `MIT OR Apache-2.0` | エラーコンテキスト管理 |
| [half](https://github.com/VoidStarKat/half-rs) | Kathryn Long | `MIT OR Apache-2.0` | IEEE 754 `f16` 変換 |
| [sha2](https://github.com/RustCrypto/hashes) | RustCrypto contributors | `MIT OR Apache-2.0` | SHA-256 チェックサム検証 |
| [unicode-normalization](https://github.com/unicode-rs/unicode-normalization) | unicode-rs contributors | `(MIT OR Apache-2.0) AND Unicode-3.0` | Unicode テキスト正規化 |
| [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) | Trifecta Tech Foundation | `Zlib` | SqPack ブロックの並列展開 |

### 謝辞

- **MakePlace / ReMakePlace および ReMakePlacePlugin** — FFXIV ハウジングシミュレーションのエコシステムを切り拓き、Mirage Prism がゲーム内配置の互換対象としている JSON レイアウトフォーマットを設計、維持してくださったことに深く感謝いたします。
- **FFXIVClientStructs** および FFXIV オープンソースコミュニティ — クライアントデータ構造の解析とフォーマットの文書化に感謝いたします。
- [**FFXIV Teamcraft**](https://ffxivteamcraft.com/) — コミュニティのクラフター・買物リストエコシステムおよびワンクリック連携に利用している `/import` 形式を提供してくださったことに感謝いたします。

### サポート・寄付

Mirage Prism は機能制限のない無料・オープンソースのプロジェクトです。ハウジング制作の役に立ちましたら、[Ko-fi](https://ko-fi.com/blooowfish) から任意で開発を応援していただけます。

## ライセンスおよび免責事項

### ライセンス

Mirage Prism は唯一のコピーレフト依存関係である [Physis](https://github.com/redstrate/Physis)（`GPL-3.0-or-later`）に合わせ、**GNU General Public License v3.0 以降**（`GPL-3.0-or-later`）で公開されます。全文は [LICENSE](LICENSE) をご参照ください。

### 免責事項

`FINAL FANTASY XIV © SQUARE ENIX`

Mirage Prism は独立した非公式のオフラインハウジングシミュレーターおよびエディターであり、Square Enix Co., Ltd. とは一切関係がなく、公認されたものでもありません。本リポジトリおよびリリースには著作権のあるゲームアセットは含まれておらず、標準のリリースビルドはユーザー所有のローカルファイルのみを読み取り、起動中のゲームプロセスへのアクセスや改変は行いません。
