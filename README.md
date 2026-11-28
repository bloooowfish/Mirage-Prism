# Mirage Prism (FFXIV 7.58 Standalone Housing Renderer)

Pure-Rust standalone Direct3D 11 housing prototype that loads **FFXIV 7.58 local SqPack archives**, **`Foundation/world.db`**, and **original `.shpk` / `.shcd` DXBC shaders** directly — with **zero dependency on `ffxiv_dx11.exe` or Unicorn emulation**.

## Diagnostic logs

Mirage Prism keeps its diagnostic files on your PC. By default, open `logs` next to
the executable. If that directory is unwritable, look in
`%LOCALAPPDATA%\Mirage Prism\logs`. To choose a different folder, set
`MIRAGE_PRISM_LOG_DIR` before launching. Settings also shows the active log folder.

For an error report, attach the `mirage-prism-fatal-…` or `mirage-prism-panic-…`
file from that run. If earlier events are needed, include the numbered log segments
with the same session ID. Detailed logging can be enabled in Settings for the next
launch or with `MIRAGE_PRISM_LOG=warn,mirage_prism=debug`. If the environment
value is invalid, Mirage Prism uses the saved setting.

## Architecture

1. **Asset Layer (`src/assets/`)**
   - **`mod.rs`**: Opens SqPack archives & Excel sheets (`TerritoryType`, `HousingFurniture`, `HousingInterior`, `VaseFlower`, `Stain`) and preloads all 9 retail `common/graphics/texture/-*.tex` system textures via `physis`.
   - **`shpk.rs` & `shcd.rs`**: Parses Dawntrail `ShPk` v`0x0E01` and standalone `ShCd` compute/pixel shaders, slices exact DXBC bytecode, performs `O(1)` polynomial selector hash lookup across `nodes` + `node_aliases` (with retail `BGInstancingRenderer` keys: `GetNormalMap{Off,On,ParallaxOcclusion}`, `ApplyDetailMap`, `ApplyWavingAnim`, `ApplyDynamicWave`, `ApplyDitherClip`, `GetVelocity`, plus `GetRLR` for `water.shpk` and fallbacks to `subview_defaults` / `nodes.first()`), and builds `g_MaterialParameter` constant buffers.
   - **`env/{parse,evaluate,sample}.rs`**: Resolves `.lvb` weather filter tables + orbit latitude, `.envb` (cyclic `[0, 86400)` Eorzea Time `GlobalLighting`, retail sun/moon elevation-clamped orbit + horizon fade, `FakeSpecular`, `ToneMapping` with `pow(10, adapt-1)` & `key^2`, `ColorFilter` 0.0-neutral keys + dark blend parameters, and `VerticalFog` via `ZoneEnvironment::evaluate(eorzea_hour)`), and `.lgb` `EnvLocation` -> pre-baked `.amb` L1 Spherical Harmonics + `BC7_UNORM` cubemap `.tex` (`evl10854176.amb` / `evl10854176.tex` / `genv_h1i0.envb` for `h1i3`).
   - **`mtrl.rs` & `mdl.rs`**: Parses `.mtrl` textures/keys/constants/samplers/`AdditionalData[0]` (`data_flags`) and zero-copy LOD0 `.mdl` vertex/index buffers (`Half4`, `Half2`, `ByteFloat4`) + `bg_change_material_index` + `ExtraLod` `MeshCategory::LightShaft` (`light_shaft_mesh_index` / `light_shaft_mesh_count`).
   - **`avfx/{mod.rs, model.rs, parser.rs}`**: Parses `.avfx` curves (`AvfxCurve1` / `AvfxCurve3`), 36B-stride embedded 3D `Modl` meshes (`AvfxModel`, `AvfxMeshVertex`), `UvSt` scale/scroll/rot curves, `TC1` + `TC2` + `TD` bindings including `TBUT`/`TBVT` UV address modes (`Wrap`/`Clamp`/`Mirror`) and `TCAT`/`TCCT`, `Emit`/`ItPr` transforms + life overrides, `LpSt`/`LpEd` loop intervals, `Col/SclA` + `Col/Bri`, `Rv*` root transforms, `RMT` draw modes, `DrLy`/`PrLy` View 30 bucket classification (`ApricotRenderBucket`), and `Billboard`/`Windmill`/`Quad`/`Model` (`PrVT`) emitter descriptors.
   - **`spm.rs`**: Pure-Rust 32 KiB `g_ShaderTypeParameter` structured-buffer builder matching `ffxiv_dx11.exe` (`0x27BC30`) bit-for-bit (`sha256: b532fa89d26493d63a70483066ce5aedacca742a027dc04c279a1899994b16c3`).
2. **Database & Scene Graph (`src/db.rs`, `src/scene/{estate.rs, builder/, lighting.rs, sgb/}`)**
   - **`db.rs`**: Loads `housing_estates` + `housing_furniture` read-only via `libsqlite3-sys`.
   - **`scene/{estate.rs, builder/, sgb/}`**: Resolves apartment and housing interiors via `resolve_estate_territory` (`18 -> Territory 1251 / h1i3`), loads `bg.lgb` (scanning `EnvLocation` across all layers including `BG_018`, skipping `BG_018` geometry), respects `BgPart` collision/shadow/occlusion flags, evaluates SGB timeline `Tmbh` initial tracks, applies `Stain` linear RGB dyes and `VaseFlower` custom material overrides, and collects `LayerEntryData::Vfx` instances (`VfxInstance`).
   - **`scene/lighting.rs`**: Applies `interior_json` wallpaper/floor/chandelier swaps, encodes `BgObject` sky visibility & housing brightness multiplier (`0.1 + 0.9 * light_level`), tags chandelier groups (`BG_008`, `BG_012`, `BG_013`, `BG_014`) for retail 5-stage indoor brightness scaling, and extracts `LightInstanceObject` (`Point`, `Spot`, `Flat` window gobos with `plane_extents`/`skew`, and `Line`).
3. **D3D11 Deferred, SSR, Volumetric/Local Shadows, VFX & Post Pipeline (`src/renderer/`)**
   - **`gpu_context.rs`, `states.rs`, `frame_state.rs`, `scene_gpu.rs`, `scratch.rs`**: Own device and frame targets, shared pipeline states, frame history, animated scene data, and reusable per-pass buffers respectively. `Renderer` coordinates the passes.
   - **`culling.rs`**: Lossless frustum culling, distance culling, and conservative Hi-Z occlusion tests across geometry, lights, and VFX emitters.
   - **`gpu_cache/{mod.rs, textures.rs}`**: Caches GPU models, materials, retail system textures (`-*.tex` 9종), BC7 cubemap arrays, and fallback water/noise/caustics SRVs.
   - **`batches.rs`**: Pre-batches identical `(mtrl, mdl, mesh)` draws up to 33 instances per `DrawIndexedInstanced` (`BGInstanceData[33]` with `ModelView`, per-instance sky visibility, `g_WavingParam`, `g_DecalParameter`), executing Early-Z opaque prepass, opaque G-Buffer, Pass 2 `bgdecal.shpk` decals, Bank 1 semitransparent G-Buffer (`PASS_G_SEMITRANSPARENCY` + `PASS_LIGHTING_SEMITRANSPARENCY`), `water.shpk`, forward alpha transparents, and `lightshaft.shpk`.
   - **`camera.rs`**: 8-sample Halton(2, 3) sub-pixel projection jitter and 944B `g_CameraParameter` consumed by `ScreenSpaceVelocity.shcd`.
   - **`passes.rs`**: Orchestrates Bank 0 G-Buffer (with stencil refs `0x10`/`0x20`/`0x80`), Pass 2 Decals, `createviewposition.shpk`, XeGTAO, deferred lighting, `bg_composite.shpk` (2-pass stencil `ReadMask 0x90 NOT_EQUAL 0` + `0xF0 EQUAL 0x20`), half-res Hi-Z + SSR + `water.shpk` (writing Bank 1 glass/water & depth copy), `Fog_GU.shcd`, forward transparents, gated `lightshaft.shpk`, View 30 bucketed VFX (`Pass6..Pass11`), native post-processing / debug views, and PNG readback (`save_png`).
   - **`lighting_passes.rs` & `omni_shadow.rs`**: Directional shadow depth (`IsIndoor` disables cascades when `is_indoor`), retail `directionallighting.shpk` (`GetDirectionalLight_Disable` + 3-light `GetFakeSpecular`), and tiered `20`-slot dynamic omni/spot/plane/line shadow atlas (`pointlighting.shpk`, `spotlighting.shpk`, `planelighting.shpk`, `linelighting.shpk`) with optional non-retail candle flicker (`--enable-flicker`, off by default).
   - **`ssr.rs`**: Half-res compute Hi-Z pyramid (`CreateHierarchicalZ.shcd`) + General SSR (`ReflectionNormalPS` -> `MaskPS` -> `RaytracingPS` -> `BlurX/Y` -> `DistortionPS` -> `MergePS`) + Water SSR (`WaterRaytracing{Low,High}PS` -> `WaterReflectionFirstBlur` -> `BlurMerge`, `--ssr-quality off/low/high`).
   - **`gtao.rs`**: Native Intel XeGTAO (`High` / `Medium` / `Off`) + `GtaoTAA` with `HousingSSAOEnable` furniture gating.
   - **`vfx/{prepare,eval,shapes,submit_native,submit_legacy}.rs`**: Loads & compiles all 4 native retail `shader/sm5/shpk/apricot_{powder,shape,model,lightmodel}.shpk` packages alongside instanced HDR (`sqrt`-encoded) `.avfx` execution, MRT `SV_Target0` + `SV_Target1` (DoF CoC mask `B8G8R8A8_UNORM`), `IndependentBlendEnable` pre-9/post-9 blend states, `3×3` hardware samplers, and View 30 bucket scheduling.
   - **`posteffect/{mod.rs, resources.rs, shaders.rs}`**: Native Eye Adaptation (`MeasureLumInitial/Iterative/Final.shcd` -> `AdaptLum.shcd`), `ToneMapLut.shcd` (`1024×1` `RGBA16F`) -> `ToneMapping.shcd` (pre-Glare `GlareComposite` onto `hdr_rtv`, `BrightPassFilterUpdate.shcd` `2.5/255` threshold -> 3-mip `BloomBlur_Linear.shcd`) -> `ColorFilter_DarkBlend.shcd` (8-stage `BuildMatrix` + `DarkMatrix` + 3-ring `256×1 A8_UNORM` curve LUT) -> YCoCg Variance-Clipped TAA -> `FXAA.shcd` -> View 31 `ToneAdjust.shcd` (identity `16^3` 3D LUT + safe swapchain output), plus Pass 10 `Fog_GU.shcd`.
4. **Native `egui` Overlay, CLI, Input & Tests (`src/ui/{mod.rs, d3d_backend.rs}`, `src/window/`, `src/cli.rs`, `src/main.rs`, `src/tests/`)**
   - `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` + Win32 Raw Input camera look + cursor confinement and interactive FPS cap (`--max-fps`, default 60; inactive 15 FPS limit).
   - Native D3D11 `egui 0.31.1` overlay (`UiOverlay` + `UiD3dBackend`) with `C:\Windows\Fonts\malgun.ttf` Korean UI (`가구 VFX [J]`, `창문 빛줄기 [K]`, `촛불/화염 플리커 (비리테일)`, `가구 SSAO (HousingSSAOEnable)`, `XeGTAO 품질`, `SSR 품질`, `FPS 상한`, debug modes `1..9`, Eorzea Time & light-level sliders, PNG capture).

## Build & Run

```powershell
# Full verification with local FFXIV 7.58 archives and Foundation/world.db
.\scripts\check.ps1 -Mode full

# Fast checks with self-contained logic and database tests
.\scripts\check.ps1 -Mode quick

# Build optimized binary
cargo build --release

# Interactive 1280x720 window (defaults to land_ident=34000003)
.\target\release\mirage-prism.exe

# Holodisplay .avfx showcase (catalog 1534)
.\target\release\mirage-prism.exe --table-only --catalog 1534 --frames 24 --cam 0.0,0.4,2.8 --look 0.0,0.35,0.0 --screenshot captures\r12-holodisplay.png

# Full estate screenshot
# Flags: --no-gtao, --gtao-quality <high|medium|off>, --ssr-quality <off|low|high>,
#        --no-shadows, --no-omni-shadows, --no-point-lights,
#        --no-vfx, --no-lightshafts, --enable-flicker, --no-flicker,
#        --no-bloom, --no-taa, --no-fxaa, --auto-exposure, --max-fps <N>,
#        --eorzea-time <0..24>, --light-level <0..5>, --frames <N>, --exposure <f>
.\target\release\mirage-prism.exe --estate 34000003 --size 1280x720 --cam -3.5,2.8,1.0 --look -12.5,1.5,-5.5 --screenshot captures\r12-estate-1f-open.png

# Hardware GPU benchmark (120 synced frames at 1280x720)
.\target\release\mirage-prism.exe --estate 34000003 --benchmark 120 --size 1280x720 --ssr-quality off
.\target\release\mirage-prism.exe --estate 34000003 --benchmark 120 --size 1280x720 --ssr-quality high
```

### Interactive Controls
- `W` / `A` / `S` / `D`, `E` / `Space` (up), `Q` / `C` (down): free camera flight; `Shift` toggles 3× FPS-style sprint until movement stops (or until toggled off)
- UI `"FPS 상한"` numeric field / `--max-fps <N>`: set any arbitrary FPS cap (`0` = unlimited)
- Right or left mouse drag: look around (Raw Input delta rotation with cursor hidden & confined inside client area during drag, restored on release/blur); Mouse wheel: adjust flight speed
- `Tab`: Toggle Korean `egui` control HUD (`UiOverlay`)
- `1`..`9`: Debug views (`1` Lit Native Post, `2` Albedo, `3` World Normal, `4` Specular/Roughness, `5` Light Diffuse, `6` Depth, `7` Wireframe, `8` XeGTAO High + TAA, `9` Directional Shadow Mask)
- `L`: Cycle estate brightness (`light_level` `0..=5`, mapping `[1.0, 0.8, 0.6, 0.4, 0.2, 0.0]`; UI brightness `5..=0`)
- `T`: Cycle Eorzea Time presets (`12:00`, `17:30`, `00:00`, `07:00`); `[` / `]`: step Eorzea Time `-1h` / `+1h`
- `F`: Toggle placed furniture visibility
- `P`: Toggle deferred SGB local lights
- `O`: Toggle static omni, spot & plane local light shadows
- `G`: Toggle Intel XeGTAO High + GtaoTAA compute pass
- `H`: Toggle directional shadow map pass
- `J`: Toggle furniture `.avfx` VFX emitters (also gates flame light flicker alongside the UI checkbox)
- `K`: Toggle window `lightshaft.shpk` sunbeams
- `U`: Toggle native Eye Adaptation (`MeasureLum` + `AdaptLum`)
- `V`: Toggle Halton jitter + GtaoTAA + full-frame TAA anti-shimmer pass
- `B`: Toggle native Bloom glare pass
- `X`: Toggle native FXAA pass
- `F12`: Save timestamped PNG under `captures/`
- `ESC`: Exit

## Verified Results (2026-11-23)

The release renderer loaded estate `34000003` with 595 furnishings and 81 lights. The all-feature suite passed 105 tests and the default release suite passed 101.

Each frame was timed from CPU submission through the D3D11 completion event. The values below are medians of three runs per setting on an NVIDIA GeForce RTX 5070 (driver 32.0.16.1088), at 1280×720 with the default camera, five warm-up frames and 120 measured frames.

| SSR | Mean (ms) | p95 (ms) |
|---|---:|---:|
| off | 14.478 | 15.587 |
| high | 13.528 | 15.597 |

## Historical Results (2026-11-22, Phase R12)

- **Unit Tests (`cargo test -- --nocapture`)**: `36 passed; 0 failed` (`2.80 s`, covering SPM SHA-256, `ShPk` selector & retail `BGInstancingRenderer`/`bgdecal` keys, estate `34000003` scene resolution, XeGTAO + PostEffect + SSR SHCD parsing, retail `ambient SH` / `Plane` / `Line` / 20-slot omni shadow params, `ToneMapLut 1024×1` + `ColorFilter_DarkBlend` 8-stage matrix & 256×1 LUT, `SGB` timeline & `BgPart` flags, retail `water.shpk` + 9 system textures, all 4 native `apricot_*.shpk` + View 30 bucket mapping, and `sprint_toggle_auto_stops_when_movement_ends`).
- **Linter**: `cargo clippy --all-targets -- -Dwarnings` passed cleanly (0 warnings).
- **Source Modularity**: `43` `.rs` files under `src/` (`assets/{avfx,env,mdl,mtrl,shcd,shpk,spm}`, `scene/{builder,lighting,sgb_timeline}`, `renderer/{batches,camera,culling,d3d_helpers,gpu_cache,gtao,lighting_passes,native_passes,omni_shadow,params,passes,posteffect,shaders,ssr,types,vfx}`, `ui`, `cli`, `db`, `window`, `tests`).
- **Estate `34000003` GPU Scene Stats**:
  - Environment: `genv_h1i0.envb` + `evl10854176.amb` + `evl10854176.tex` (`256×256×6` BC7 cubemap, `cubemap=true`)
  - Draws in scene: `1,216` (`shell+fixtures`, `595` placed furniture items, `81` SGB lights routed to tiered omni/spot/plane shadow atlas)
  - Unique GPU assets: `278` MDLs, `500` MTRLs (`skipped = 0`), `1,332` TEXs (`88.8 MiB`), `14` ShPk packages (`24` VS / `91` PS)
  - Batched GPU calls: `589` draw calls, `2,592,733` triangles
- **Phase R12 Visual Regression Captures** (inspected under `captures/` at `1280×720`):
  - `captures/r12-estate-1f-open.png`: Full estate `34000003` 1F open view (parallax/detail normal maps, `ApplyWavingAnimOn` foliage, 2-pass stencil composite, wine glasses & conservatory waterfall/pool, `ToneAdjust` + `ColorFilter_DarkBlend`)
  - `captures/r12-window-evening.png`: `--empty-room --light-level 5 --eorzea-time 16.5` (dark interior brightness floor `0.1`, zero NaNs/whiteout)
  - `captures/r12-holodisplay.png`: `--table-only --catalog 1534` (Holodisplay translucent holographic UI panels + View 30 `Pass 11` VFX + `SV_Target1` DoF mask)
  - `captures/r12-fireplace.png`: `--table-only --catalog 72` (Deluxe Manor Fireplace hearth flames + carved normal detail + Bloom)
  - `captures/r12-waterfall.png`: `--table-only --catalog 1051` (Waterfall curtain + Bank 1 `water.shpk` refraction + SSR)
  - `captures/r12-pond.png`: `--table-only --catalog 754` (Indoor Oriental Garden `water.shpk` pond reflections/refraction + `.avfx` water trickle)
