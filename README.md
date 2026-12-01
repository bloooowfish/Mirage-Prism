# Mirage Prism

English | [한국어](README.ko.md)

Standalone Direct3D 11 **FINAL FANTASY XIV** housing simulator and layout editor written in pure Rust, with **ReMakePlace / ReMakePlacePlugin** JSON preset interoperability.

<!--
![Mirage Prism — Interior & Exterior Housing Editor](assets/screenshots/preview.png)
-->

## Features

- **Real-time Direct3D 11 FFXIV Rendering**: Loads local FFXIV 7.x `sqpack` assets read-only for PBR shading, directional and local shadows, point/spot lights, GTAO, SSR, bloom/glare, native AVFX particles, furniture/door animations, and Eorzea time, weather, and lighting controls.
- **Interior & Exterior Editing**: Supports Small, Medium, and Large estates, Apartments, and FC Private Rooms; per-floor walls, flooring, chandeliers, windows, doors, and interior renovation themes; exterior fixtures, united exteriors, Meadow/Flat studios, and residential ward plots.
- **Precision Placement & Layout Tools**: Move/rotate gizmos, grid/angle/floor/wall auto-snap (with a global wall-snap toggle), multi-select, grouping, align/distribute/mirror, custom design save and import, placement rule validation, and shopping list export (CSV / Markdown).
- **Interactive & Special Furnishings**: Dyeing, partition wallpapers, frame paintings, flower vases, angler's prints, aquariums (trim, water, and fish), employment NPCs, interactive switches, and door open/close toggles.
- **ReMakePlace / ReMakePlacePlugin Compatibility**: Round-trip MakePlace/ReMakePlace JSON layouts (including external in-game plugin edits) and ReMakePlace custom designs.
- **Multi-language Support**: English, Korean, and Japanese UI, plus optional additional regional FFXIV client paths for cross-language furnishing and dye search.

## Requirements & Quick Start

### Requirements

- **OS**: Windows 10 / 11 (x64)
- **GPU**: Direct3D 11 compatible graphics card
- **Game Data**: A local installation of **FINAL FANTASY XIV 7.x (Dawntrail)** or newer
  - Mirage Prism does not bundle any game assets. It reads `sqpack/` strictly read-only and never injects into or modifies the game client.

### Getting Started

1. Download the latest archive from **GitHub Releases** and extract it to a folder of your choice.
2. Launch `mirage-prism.exe` and select your FFXIV installation folder (`game/` or the install root) during initial setup.
3. Open a preset or start designing from a blank estate layout.

### ReMakePlacePlugin Workflow

- **Mirage Prism → In-Game**: Export or save your layout JSON from Mirage Prism, then load it in `ReMakePlacePlugin` via `ImportLayout`.
- **In-Game → Mirage Prism**: Adjust your housing layout in-game, run `ExportLayout` in `ReMakePlacePlugin`, and reopen the JSON file in Mirage Prism—external placement, fixture, house-size, dye, material, and door state changes are automatically reconciled.

## Building from Source

### Prerequisites

- Windows x64 with a Rust toolchain (`edition = 2024`)

### Build & Run

```powershell
# Build release binary (GUI subsystem)
cargo build --release

# Launch interactive window
.\target\release\mirage-prism.exe

# Open a preset directly or capture a headless screenshot
.\target\release\mirage-prism.exe --preset presets\sample.json
.\target\release\mirage-prism.exe --size 1280x720 --screenshot capture.png
```

Common CLI options (`--help` prints all flags):

- `--game <path>`: FFXIV game directory containing `sqpack/`
- `--preset <id_or_path>`: Open a preset by ID or MakePlace/Mirage JSON file path
- `--presets-dir <path>`: Override presets directory (default: `<exe_dir>/presets`)
- `--size <WxH>`: Window/render resolution (default: `1280x720`)
- `--screenshot <png>`: Render offscreen, save PNG, and exit
- `--benchmark <N>`: Run `N` synced offscreen frames and report frame timings
- `-h`, `--help`: Show full CLI options

### Workspace Architecture

| Crate | Path | Role |
|---|---|---|
| `ffxiv-assets` | `crates/ffxiv-assets/` | CPU-only SqPack, Excel, shader, environment, VFX, and character asset parsers |
| `ffxiv-scene` | `crates/ffxiv-scene/` | CPU-only scene IR, SGB timelines/controllers, collision, and camera/render DTOs |
| `ffxiv-renderer` | `crates/ffxiv-renderer/` | Direct3D 11 deferred, GTAO, SSR, shadow, VFX, and post-processing renderer |
| `mirage-housing` | `crates/mirage-housing/` | Housing catalog, editor kernel, SQLite reader, MakePlace/RMP codec, settings, i18n |
| `mirage-ui` | `crates/mirage-ui/` | Pure `egui` HUD, panels, drawers, theme, and icon atlas |
| `mirage-prism` | `src/` | Win32 window/D3D11 host, CLI entrypoint, overlay wiring, and live bridge |

### Verification

```powershell
# Fast checks (formatting, source guardrails, dev clippy, asset-free logic & temp SQLite tests)
.\scripts\check.ps1 -Mode quick

# Full release gate (full clippy matrix, all-features & release tests with local assets, release PE audit)
.\scripts\check.ps1 -Mode full
```

## Diagnostic Logs & Bug Reports

Mirage Prism stores diagnostic logs in `logs/` next to the executable (falling back to `%LOCALAPPDATA%\Mirage Prism\logs` if unwritable).

- Override the log directory with `MIRAGE_PRISM_LOG_DIR`.
- Adjust verbosity in Settings or via `MIRAGE_PRISM_LOG=warn,mirage_prism=debug`.
- When reporting a bug, attach any `mirage-prism-fatal-…` or `mirage-prism-panic-…` file together with numbered log segments sharing the same session ID.

## Credits & Third-Party Licenses

Mirage Prism is built directly on the following open-source libraries:

| Project | Author / Upstream | License | Role |
|---|---|---|---|
| [Physis](https://github.com/redstrate/Physis) | Joshua Goins (`redstrate`) | `GPL-3.0-or-later` | FFXIV SqPack and binary asset parsing |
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

### Ecosystem Acknowledgements

- **ReMakePlace / ReMakePlacePlugin** and the original **MakePlace** for JSON layout and custom design format interoperability.
- The **FFXIV open-source community**, including **FFXIVClientStructs** and community asset documentation, for client format research references.

## License & Disclaimer

### License

Mirage Prism links [Physis](https://github.com/redstrate/Physis) (`GPL-3.0-or-later`) as its sole copyleft dependency and will be distributed under a GPLv3-compatible license (`GPL-3.0-or-later` or `AGPL-3.0-or-later`). The `LICENSE` file will be finalized prior to public release.

### Disclaimer

`FINAL FANTASY XIV © SQUARE ENIX`

Mirage Prism is an independent, unofficial offline housing simulator and layout editor, and is not affiliated with or endorsed by Square Enix Co., Ltd. No copyrighted game assets are included in this repository or its releases. Default release builds operate purely on user-owned local files and do not read from or modify a running game process.
