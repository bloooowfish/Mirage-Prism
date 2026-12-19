<div align="center">

# Mirage Prism

English | [한국어](README.ko.md) | [日本語](README.ja.md)

A standalone housing simulator / editor that aims to reproduce in-game **FINAL FANTASY XIV** housing visuals as closely as possible.

[![Download Latest Release](https://img.shields.io/badge/Download-Latest_Release-2ea44f?style=for-the-badge&logo=github)](../../releases/latest)

[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
[![Build](../../actions/workflows/ci.yml/badge.svg)](../../actions/workflows/ci.yml)
[![Support on Ko-fi](https://img.shields.io/badge/Ko--fi-Support-FF5E5B?style=flat-square&logo=ko-fi&logoColor=white)](https://ko-fi.com/blooowfish)

</div>

| FFXIV | Mirage Prism |
| :---: | :---: |
| ![FFXIV](assets/preview/01-pond-game.webp) | ![Mirage Prism](assets/preview/01-pond-app.webp) |

<p align="center"><a href="PREVIEW.md">View more comparison screenshots →</a></p>

## Overview

Mirage Prism is an offline housing tool built to let you preview and design FFXIV housing close to how it looks in-game, using your own local client data.

- **FFXIV-faithful rendering**: Reproduces in-game lighting, shadows, effects, weather and time of day, and furnishing/door animations from your local client data.
- **Interior & exterior editing**: Design Small, Medium, and Large houses, Apartments, and FC Private Rooms, including floor fixtures, renovation styles, yards, and residential ward backdrops, all in one place.
- **Layout tools & interactive furnishings**: Gizmos, snapping (with a global wall-snap toggle), grouping, alignment, custom designs, placement checks, and shopping lists (one-click **FFXIV Teamcraft** import plus interactive HTML & TXT checklists), plus dyeing, wallpapers/paintings, aquariums, employment NPCs, switches, and open/closed door states.
- **`ReMakePlacePlugin` interoperability**: Focuses on round-trip placement compatibility so your layouts place accurately via in-game **ReMakePlacePlugin** and re-exported edits load cleanly back in Mirage Prism.
- **Multi-language support**: Supports English, Korean, and Japanese UI, and lets you add extra regional FFXIV client folders to search furnishings and dyes in other languages.

## Requirements & Quick Start

### Requirements

- **OS**: Windows 10 / 11 (x64)
- **Game Data**: A local installation of **FINAL FANTASY XIV 7.x (Dawntrail)** or newer
  - Mirage Prism does not bundle or redistribute copyrighted game files. It reads local data strictly read-only and never injects into or modifies the game client.
  - Tested on **7.58h1 (2026.11.25.0000.0000)**.

### Getting Started

1. Download the latest release archive from [**GitHub Releases**](../../releases/latest) and extract it to a folder of your choice.
2. Run `mirage-prism.exe` and select your FFXIV installation folder (`game/` or the install root) during initial setup.
3. Open a preset or start designing from a blank estate layout.

### `ReMakePlace` Compatibility

Mirage Prism prioritizes high compatibility with **`ReMakePlacePlugin`** (ensuring layouts previewed here place accurately in-game and edits exported back from the game reload cleanly). Full 1:1 feature and visual parity with the standalone **ReMakePlace desktop app** is not a goal; shared JSON layouts and custom designs are supported on a best-effort basis.

- **Mirage Prism → In-Game**: Save or export your layout JSON from Mirage Prism, then load it in `ReMakePlacePlugin` (`ImportLayout`).
- **In-Game → Mirage Prism**: Adjust your layout in-game, export via `ReMakePlacePlugin` (`ExportLayout`), and reopen the JSON in Mirage Prism—position, rotation, fixture, house-size, dye, material, and door state edits are automatically reconciled.

## Building from Source

### Prerequisites

- Windows x64 environment with a Rust toolchain (`edition = 2024`)

```powershell
# Build release binary
cargo build --release

# Launch
.\target\release\mirage-prism.exe
```

### Workspace Structure

| Crate | Path | Role |
|---|---|---|
| `ffxiv-assets` | `crates/ffxiv-assets/` | CPU-only SqPack, Excel, shader, environment, VFX, and character asset parsers |
| `ffxiv-scene` | `crates/ffxiv-scene/` | CPU-only scene IR, SGB timelines and controllers, collision, and camera/render DTOs |
| `ffxiv-renderer` | `crates/ffxiv-renderer/` | Direct3D 11 deferred, GTAO, SSR, shadow, VFX, and post-processing renderer |
| `mirage-housing` | `crates/mirage-housing/` | Housing catalog, editor kernel, SQLite reader, MakePlace/RMP codec, settings, and i18n |
| `mirage-ui` | `crates/mirage-ui/` | Pure `egui` HUD, panels, drawers, theme, and icon atlas |
| `mirage-prism` | `src/` | Win32 window/D3D11 host, launcher, overlay wiring, and live bridge |

### Verification

```powershell
# Fast checks (formatting, source guardrails, dev clippy, asset-free logic and temporary SQLite tests)
.\scripts\check.ps1 -Mode quick

# Full release gate (full clippy matrix, all-features and release tests with local assets, release PE audit)
.\scripts\check.ps1 -Mode full
```

## Portable Data, Logs & Shader Cache

Mirage Prism stores all generated user data inside a single `data/` folder next to `mirage-prism.exe` (falling back to `%LOCALAPPDATA%\Mirage Prism\` when the executable folder is not writable):

- `data/settings.json` — application preferences and display/graphics settings
- `data/presets/` — saved layouts, custom `designs/`, `autosave/`, and `trash/`
- `data/captures/` — captured viewport screenshots
- `data/logs/` — diagnostic logs (`MIRAGE_PRISM_LOG_DIR` overrides the log folder; `MIRAGE_PRISM_LOG=warn,mirage_prism=debug` overrides verbosity)
- `data/cache/shaders/` — compiled built-in HLSL DXBC cache (auto-trimmed when exceeding `64 MiB`)

- Override the base data directory via `MIRAGE_PRISM_DATA_DIR`, or the presets folder via `MIRAGE_PRISM_PRESETS_DIR`.
- You can open the log or shader cache folder—and clear the shader cache—in **Options → Interface → Diagnostics & Cache**, or delete `data/cache/shaders/` manually (regenerated automatically on the next launch or load).
- When reporting a bug, attach any `mirage-prism-fatal-…` or `mirage-prism-panic-…` file along with numbered log segments sharing the same session ID.

## Credits & Third-Party Licenses

Mirage Prism is built on the following open-source libraries:

| Project | Author / Upstream | License | Role |
|---|---|---|---|
| [Physis](https://github.com/redstrate/Physis) | Joshua Goins (`redstrate`) | `GPL-3.0-or-later` | FFXIV SqPack and binary format parsing |
| [egui](https://github.com/emilk/egui) (`epaint_default_fonts`) | Emil Ernerfeldt & contributors | `MIT OR Apache-2.0` (bundled fonts: `OFL-1.1`, `Ubuntu-font-1.0`) | Immediate-mode GUI framework |
| [windows-rs](https://github.com/microsoft/windows-rs) (`windows`, `windows-version`) | Microsoft | `MIT OR Apache-2.0` | Win32 and Direct3D 11 bindings |
| [glam](https://github.com/bitshifter/glam-rs) | Cameron Hart (`bitshifter`) | `MIT OR Apache-2.0` | 3D linear algebra |
| [libsqlite3-sys](https://github.com/rusqlite/rusqlite) | rusqlite contributors | `MIT` (bundled SQLite: Public Domain) | Read-only SQLite bindings |
| [serde](https://github.com/serde-rs/serde) & [serde_json](https://github.com/serde-rs/json) | Erick Tryzelaar & David Tolnay | `MIT OR Apache-2.0` | Serialization and MakePlace JSON codec |
| [bytemuck](https://github.com/Lokathor/bytemuck) | Daniel Campbell (`Lokathor`) | `Zlib OR Apache-2.0 OR MIT` | GPU constant/vertex buffer casting |
| [png](https://github.com/image-rs/image-png) | image-rs contributors | `MIT OR Apache-2.0` | PNG screenshot encoding |
| [tracing](https://github.com/tokio-rs/tracing) & `tracing-subscriber` | Tokio contributors | `MIT` | Structured diagnostic logging |
| [anyhow](https://github.com/dtolnay/anyhow) | David Tolnay | `MIT OR Apache-2.0` | Error context and reporting |
| [half](https://github.com/VoidStarKat/half-rs) | Kathryn Long | `MIT OR Apache-2.0` | IEEE 754 `f16` conversion |
| [sha2](https://github.com/RustCrypto/hashes) | RustCrypto contributors | `MIT OR Apache-2.0` | SHA-256 checksums |
| [unicode-normalization](https://github.com/unicode-rs/unicode-normalization) | unicode-rs contributors | `(MIT OR Apache-2.0) AND Unicode-3.0` | Unicode text normalization |
| [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) | Trifecta Tech Foundation | `Zlib` | Parallel SqPack block decompression |

### Acknowledgements

- **MakePlace / [ReMakePlace](https://github.com/RemakePlace/app) and [ReMakePlacePlugin](https://github.com/RemakePlace/plugin)** — for pioneering the FFXIV housing simulation ecosystem and designing and maintaining the JSON layout format that Mirage Prism targets for in-game placement compatibility.
- **[FFXIVClientStructs](https://github.com/aers/ffxivclientstructs)** and the FFXIV open-source community — for client data structure research and format documentation.
- [**FFXIV Teamcraft**](https://ffxivteamcraft.com/) — for providing the community crafting and shopping list ecosystem and `/import` list format that Mirage Prism links to for one-click shopping lists.

### Support

Mirage Prism is free and open-source software with no paywalled features. If it helps with your housing builds, you can optionally support ongoing development on [Ko-fi](https://ko-fi.com/blooowfish).

## License & Disclaimer

### License

Mirage Prism is licensed under the **GNU General Public License v3.0 or later** (`GPL-3.0-or-later`), matching its sole copyleft dependency [Physis](https://github.com/redstrate/Physis) (`GPL-3.0-or-later`). See [LICENSE](LICENSE) for the full text.

### Disclaimer

`FINAL FANTASY XIV © SQUARE ENIX`

Mirage Prism is an independent, unofficial offline housing simulator and editor and is not affiliated with or endorsed by Square Enix Co., Ltd. No copyrighted game assets are included in this repository or its releases. Default release builds read user-owned local files only and do not access or modify a running game process.
