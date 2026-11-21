# Mirage Prism (FFXIV 7.58 Standalone Housing Renderer)

Pure-Rust standalone Direct3D 11 housing prototype that loads **FFXIV 7.58 local SqPack archives**, **`Foundation/world.db`**, and **original `.shpk` / `.shcd` DXBC shaders** directly — with **zero dependency on `ffxiv_dx11.exe` or Unicorn emulation**.

## Architecture

1. **Asset Layer (`src/assets/`)**
   - **`mod.rs`**: Opens SqPack archives & Excel sheets (`TerritoryType`, `HousingFurniture`, `HousingInterior`, `VaseFlower`, `Stain`) via `physis`.
   - **`shpk.rs` & `shcd.rs`**: Parses Dawntrail `ShPk` v`0x0E01` and standalone `ShCd` compute/pixel shaders, slices exact DXBC bytecode, performs `O(1)` polynomial selector hash lookup across `nodes` + `node_aliases` (falling back cleanly to `subview_defaults` or `nodes.first()` for packages such as `lightshaft.shpk`), and builds `g_MaterialParameter` constant buffers.
   - **`env.rs`**: Resolves territory `.lvb` -> `.envb` (multi-keyframe cyclic `[0, 86400)` Eorzea Time `GlobalLighting` including `ambient_attenuation`, `extra_ambient_rgb`, `extra_ambient_intensity`, `daylight_factor`, `ToneMapping`, and `ColorFilter` via `ZoneEnvironment::evaluate(eorzea_hour)`) and `.lgb` `EnvLocation` -> pre-baked `.amb` L1 Spherical Harmonics + `BC7_UNORM` cubemap `.tex` (`evl10854176.amb` / `evl10854176.tex` / `genv_h1i0.envb` for `h1i3`).
   - **`mtrl.rs` & `mdl.rs`**: Parses `.mtrl` textures/keys/constants/samplers (`data_set_size` color tables) and zero-copy LOD0 `.mdl` vertex/index buffers (`Half4`, `Half2`, `ByteFloat4`) + `bg_change_material_index` + `ExtraLod` `MeshCategory::LightShaft` (`light_shaft_mesh_index` / `light_shaft_mesh_count`).
   - **`avfx/{mod.rs, model.rs, parser.rs}`**: Parses `.avfx` curves (`AvfxCurve1` / `AvfxCurve3`), 36B-stride embedded 3D `Modl` meshes (`AvfxModel`, `AvfxMeshVertex`), `UvSt` scale/scroll/rot curves, `TC1` + `TC2` + `TD` bindings including `TBUT`/`TBVT` UV address modes (`Wrap`/`Clamp`/`Mirror`) and `TCAT`/`TCCT`, `Emit`/`ItPr` transforms (`Pos`/`Rot`/`Scl`/`CrC` fallback) + life overrides, `LpSt`/`LpEd` loop intervals, `Col/SclA` + `Col/Bri`, `Rv*` root transforms, `RMT` draw modes (supporting luminous additive modes `>= 2 && != 3 && != 5` such as `9`, `10`, `12`), and `Billboard`/`Windmill`/`Quad`/`Model` (`PrVT`) emitter descriptors (`ParsedAvfx`, `AvfxParticleDesc`).
   - **`spm.rs`**: Pure-Rust 32 KiB `g_ShaderTypeParameter` structured-buffer builder matching `ffxiv_dx11.exe` (`0x27BC30`) bit-for-bit (`sha256: b532fa89d26493d63a70483066ce5aedacca742a027dc04c279a1899994b16c3`).
2. **Database & Scene Graph (`src/db.rs`, `src/scene/{mod.rs, builder.rs, lighting.rs}`)**
   - **`db.rs`**: Loads `housing_estates` + `housing_furniture` read-only via `libsqlite3-sys`.
   - **`scene/mod.rs` & `builder.rs`**: Resolves `renovation_row_id` via `HOUSING_RENOVATION_CONTEXTS` (`18 -> Territory 1251 / h1i3`), loads `bg.lgb` (scanning `EnvLocation` across all layers including `BG_018`, skipping `BG_018` geometry), traverses `.sgb` hierarchies, applies `Stain` linear RGB dyes and `VaseFlower` custom material overrides, and collects `LayerEntryData::Vfx` instances (`VfxInstance`).
   - **`scene/lighting.rs`**: Applies `interior_json` wallpaper/floor/chandelier swaps, tags chandelier groups (`BG_008`, `BG_012`, `BG_013`, `BG_014`) for `ffxiv_dx11.exe`-matched 5-stage lighting, and extracts `LightInstanceObject` (`Point`, `Spot`, `Flat` window gobos with `texture_path` / `follows_directional_light` / `plane_extents`, and `Line`).
3. **D3D11 Deferred, Temporal, VFX & Post Pipeline (`src/renderer/`)**
   - **`mod.rs`, `types.rs`, `d3d_helpers.rs`, `native_passes.rs`, `params.rs`**: Manages device/swap-chain lifecycle, `RenderOptions` / `RenderStats` / `PreparedBatch`, D3D11 target & state builders, native lighting/composite ShPk pipelines, and constant-buffer packing (`pack_water_parameter`, `pack_ambient_param_array`, shadow & local light params).
   - **`gpu_cache/{mod.rs, textures.rs}`**: Caches GPU models, materials, SRVs, and samplers; expands `A8_UNORM` textures to `[a,a,a,a]` BGRA; loads BC7 cubemap arrays and generates procedural 3D caustics / Schlick Fresnel / curl-noise water LUT SRVs.
   - **`batches.rs`**: Pre-batches identical `(mtrl, mdl, mesh)` draws up to 33 instances per `DrawIndexedInstanced` (`BGInstanceData[33]` with `ModelView = (View * World).transpose()` and `m_WavingAnimTime = elapsed_sec` for `bguvscroll.shpk`), and executes material, `water.shpk`, and `lightshaft.shpk` batch draws.
   - **`camera.rs`**: 8-sample Halton(2, 3) sub-pixel projection jitter (`projection_matrix_jittered`) and full 944B `g_CameraParameter` with `m_ProjToProjPrevMatrix` and `m_JitterVelocity`, consumed by native `ScreenSpaceVelocity.shcd`.
   - **`passes.rs`**: Orchestrates G-Buffer (5× `B8G8R8A8_UNORM` + reverse-Z `D24_UNORM_S8_UINT`), `createviewposition.shpk`, XeGTAO dispatch, `bg_composite.shpk`, `water.shpk`, forward alpha transparents, gated `lightshaft.shpk` (`enable_lightshafts`, `[K]`, `--no-lightshafts`), gated `.avfx` VFX (`enable_vfx`, `[J]`, `--no-vfx`), post-processing / debug views, and PNG readback (`save_png`).
   - **`lighting_passes.rs` & `omni_shadow.rs`**: Directional shadow depth (`2048×2048` `D32_FLOAT`) + `directionalshadow.shpk` + `directionallighting.shpk`, plus up to `MAX_OMNI_SHADOWS = 48` static omni/spot/plane shadows shaded via `pointlighting.shpk`, `spotlighting.shpk`, and `planelighting.shpk` with Eorzea Time dynamic plane re-baking and gated multi-sine candle/hearth flicker (`enable_vfx && enable_light_flicker`, `--no-flicker`).
   - **`gtao.rs`**: Native Intel XeGTAO High + Temporal pass (`ScreenSpaceVelocity.shcd` -> `GtaoPrefilterDepth.shcd` -> `GtaoMainPass_High.shcd` -> `GtaoDenoise.shcd` -> `GtaoDenoiseLastPass.shcd` -> `GtaoTAA.shcd`).
   - **`vfx/{mod.rs, shader.rs}`**: Unified HDR `.avfx` renderer (`VfxRenderer`, up to 64 emitters per `VfxInstance`) supporting embedded 3D `AvfxModel` draws and `Billboard`/`Windmill`/`Quad` emitters, `Emit` hierarchy transforms, steady-state (`+120f`) curve evaluation with `LpEd` looping, hardware `3×3` (`WRAP`/`CLAMP`/`MIRROR`) per-slot texture samplers, `TC1`+`TC2`+`TD` UV scroll/distortion, `RMT` additive/alpha blending, and `LinearizeReverseZ` soft-depth fading on quads.
   - **`posteffect/{mod.rs, resources.rs, shaders.rs}`**: Native Eye Adaptation (`MeasureLumInitial/Iterative/Final.shcd` -> `AdaptLum.shcd`), `ToneMapLut.shcd` -> `ToneMapping.shcd` -> 3-tier Bloom pyramid (`BrightPassFilterUpdate.shcd` -> H/V `BloomBlur_Linear.shcd` -> `GlareComposite.shcd`) -> optional `ColorFilter.shcd` -> YCoCg Variance-Clipped TAA -> Luma prep -> `FXAA.shcd`.
4. **Native `egui` Overlay, CLI, Input & Tests (`src/ui/{mod.rs, d3d_backend.rs}`, `src/window.rs`, `src/cli.rs`, `src/main.rs`, `src/tests.rs`)**
   - `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` + Win32 Raw Input camera look + cursor confinement (`ClipCursor`, `ShowCursor`, position save/restore) and interactive title status (`VFX=on/off LS=on/off`).
   - Inactive-window 15 FPS limiter (`WM_ACTIVATE` / `WA_INACTIVE`).
   - Native D3D11 `egui 0.31.1` overlay (`UiOverlay` + `UiD3dBackend`) with `C:\Windows\Fonts\malgun.ttf` Korean UI, `"VFX 및 환경 효과"` toggles (`.avfx` VFX `[J]`, LightShaft `[K]`, candle/flame flicker), `"렌더링 패스 설정"` grid, camera presets, Eorzea Time & light-level sliders, and PNG capture.

## Build & Run

```powershell
# Run verification unit tests (against local FFXIV 7.58 install + Foundation/world.db)
cargo test -- --nocapture

# Lint check
cargo clippy --all-targets -- -Dwarnings

# Build optimized binary
cargo build --release

# Interactive 1280x720 window (defaults to land_ident=34000003)
.\target\release\mirage-prism.exe

# Holodisplay .avfx showcase (catalog 1534)
.\target\release\mirage-prism.exe --table-only --catalog 1534 --frames 24 --cam 0.0,0.4,2.8 --look 0.0,0.35,0.0 --screenshot captures\r7-holodisplay.png

# Full estate screenshot
# Flags: --no-gtao, --no-shadows, --no-omni-shadows, --no-point-lights,
#        --no-vfx, --no-lightshafts, --no-flicker,
#        --no-bloom, --no-taa, --no-fxaa, --auto-exposure, --eorzea-time <0..24>, --light-level <0..5>, --frames <N>, --exposure <f>
.\target\release\mirage-prism.exe --estate 34000003 --size 1280x720 --cam -3.5,2.8,1.0 --look -12.5,1.5,-5.5 --screenshot captures\estate-1f-open.png

# Hardware GPU benchmark (120 synced frames at 1280x720)
.\target\release\mirage-prism.exe --estate 34000003 --benchmark 120 --size 1280x720
```

### Interactive Controls
- `W` / `A` / `S` / `D`, `E` / `Space` (up), `Q` / `C` (down), `Shift` (3× speed): free camera flight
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

## Verified Results (2026-11-22, Phase R7)

- **Unit Tests (`cargo test -- --nocapture`)**: `14 passed; 0 failed` (`spm_matches_retail_sha256`, `shpk_selector_matches_known_nodes`, `estate_34000003_scene_resolution`, `shcd_parse_gtao_and_posteffect`, `zone_env_h1i3_loads_cubemap_amb_envb`, `shcd_parse_r4_temporal_and_high_gtao`, `omni_shadow_index_lut_matches_shader_dot`, `envb_eorzea_time_and_light_level_table`, `shcd_parse_r5_eye_adaptation`, `avfx_parse_estate_34000003`, `envb_r5_extra_ambient_daylight_curve`, `avfx_r6_modl_and_uvscroll_parse`, `water_param_cb_size_and_layout`, `avfx_r7_holodisplay_emits_and_rmt`).
- **Linter**: `cargo clippy --all-targets -- -Dwarnings` passed cleanly (0 warnings).
- **Source Modularity**: `39` focused `.rs` files under `src/` (largest `renderer/mod.rs` reduced from `3,857` lines to `878` lines; `posteffect`, `avfx`, `renderer`, `scene`, `gpu_cache`, `vfx`, `ui`, `cli`, and `tests` cleanly separated).
- **Estate `34000003` GPU Scene Stats**:
  - Environment: `genv_h1i0.envb` + `evl10854176.amb` + `evl10854176.tex` (`256×256×6` BC7 cubemap, `cubemap=true`)
  - Draws in scene: `1,218` (shell + fixtures + 595 placed furniture items), `81` SGB lights (up to `48` local lights baked into tiered omni, spot, and dynamic evening-re-baked window plane shadow maps)
  - Unique GPU assets: `280` MDLs, `500` MTRLs (`skipped = 0`), `1,095` TEXs (`69.9 MiB`), `13` ShPk packages (`17` VS / `40` PS)
  - Batched GPU calls: `593` draw calls, `2,595,286` triangles
- **Hardware GPU Benchmark (`--estate 34000003 --benchmark 120 --size 1280x720`)**:
  - Load time: `1,769 ms` total (assets `21 ms`, scene `249 ms`)
  - Render frame time: `mean = 4.524 ms` (`221.0 FPS`), `p95 = 7.127 ms`, `min = 0.637 ms`, `max = 14.098 ms`, `wall = 542.9 ms`
- **Visual Captures** (inspected under `captures/`, 17 PNGs at `1280×720`):
  - `captures/r7-holodisplay.png` (`--table-only --catalog 1534`: Holodisplay all 12 `Emit` / 22+ `Ptcl` holographic UI panels, `RMT` 9/10/12 additive luminous layers, `MIRROR` (`TBUT=2/TBVT=2`) border framing, `Emit[9]` angled base scanline)
  - `captures/r6-fireplace.png` (`--table-only --catalog 72`: Deluxe Manor Fireplace 3D `.avfx` hearth flames, mantel candle flames + halos, 3-tier Bloom)
  - `captures/r6-waterfall.png` (`--table-only --catalog 1180`: Indoor Oriental Waterfall flowing water sheet + distorted spray + basin splash)
  - `captures/r6-pond.png` (`--table-only --catalog 754`: Indoor Oriental Garden `water.shpk` pond refraction/caustics/reflection + bamboo spout `.avfx` water stream)
  - `captures/r6-window-evening.png` (`--empty-room --light-level 5 --eorzea-time 16.5`: dynamic evening window gobo projection, re-baked `Plane` shadow, and tilted `lightshaft` sunbeam)
  - `captures/table-only.png` (Riviera Round Table with studio key light, cubemap IBL, XeGTAO High, TAA+FXAA)
  - `captures/table-dyed.png` (`--stain 60` Meadow Green dye test)
  - `captures/empty-room.png` (Territory 1251 `h1i3` shell + interior fixtures, window gobos + `lightshaft` sunbeams)
  - `captures/estate-1f-open.png` (Noon 12:00 ET 1F view: foliage, `water.shpk` pool, conservatory `.avfx` waterfall & lanterns, window light)
  - `captures/estate-1f-open-night.png` (`--eorzea-time 0` 00:00 ET midnight view: `genv_h1i0.envb` daytime transition)
  - `captures/estate-1f-open-autoexp.png` (`--auto-exposure` native `MeasureLum` + `AdaptLum` Eye Adaptation)
  - `captures/estate-1f-hall.png` (Full estate 1F entrance conservatory/foliage arch view)
  - `captures/estate-2f-lounge.png` (Full estate 2F lounge with warm ceiling lantern and omni shadow projection)
  - `captures/estate-closeup.png` (Full estate 1F close-up: left wall mounted Holodisplay with crisp holographic panels, stonework, chalkboard, deep XeGTAO contact occlusion)
  - `captures/estate-2f-level5.png` (`--light-level 5`: ceiling chandelier off, moody interior, lower-floor light pools)
  - `captures/estate-1f-gtao.png` (`--debug-mode 8` XeGTAO High + `GtaoTAA` visualization)
  - `captures/estate-1f-shadows.png` (`--debug-mode 9` directional shadow mask visualization)
