use std::fs::File;
use std::path::Path;

use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::assets::chara::excel::resolve_enpc_appearance;
use crate::assets::light_clip::LightClipBounds;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::character::assemble::{
    appearance_from_resolved_enpc, resolve_enpc_appearance_spec,
};
use crate::scene::character::material_plan::CharaDrawStage;
use crate::scene::character::spec::{
    CharacterAnimSpec, CharacterAppearanceSpec, CharacterSpawnSpec, EquipmentSlotSpec,
    HumanAppearanceSpec, HumanEquipmentSet,
};
use crate::scene::ids::SceneOwner;
use crate::scene::{InteriorOverrides, LightFalloffType, Scene, SceneLight, SceneLightShape};
use crate::tests::fixtures::game_dir;

fn make_c0101_e0084_appearance(include_shoes: bool) -> CharacterAppearanceSpec {
    let mut customize = [0u8; 26];
    customize[0x00] = 1; // Hyur
    customize[0x01] = 0; // Male
    customize[0x02] = 1; // BodyType 1
    customize[0x03] = 50; // Height 50
    customize[0x04] = 1; // Midlander
    customize[0x05] = 1; // Face 1
    customize[0x06] = 1; // Hair 1
    customize[0x08] = 24;
    customize[0x09] = 40;
    customize[0x0A] = 46;
    customize[0x0D] = 46;
    customize[0x0F] = 40;
    customize[0x15] = 50;

    let eq = EquipmentSlotSpec {
        model_id: 84,
        variant: 1,
        stain0: 0,
        stain1: 0,
    };
    CharacterAppearanceSpec::Human(HumanAppearanceSpec {
        skeleton_id: 101,
        customize,
        scale: 1.0,
        equipment: HumanEquipmentSet {
            body: eq,
            hands: eq,
            legs: eq,
            feet: if include_shoes {
                eq
            } else {
                EquipmentSlotSpec::default()
            },
            ..HumanEquipmentSet::default()
        },
        ..HumanAppearanceSpec::default()
    })
}

fn make_shadow_point_light(pos: Vec3, intensity: f32, range: f32) -> SceneLight {
    let world = Mat4::from_translation(pos);
    SceneLight {
        shape: SceneLightShape::Point,
        position: pos,
        direction: Vec3::NEG_Y,
        world,
        root_world: world,
        world_scale: 1.0,
        base_color_linear: [3.8, 3.1, 2.4],
        color_linear: [3.8, 3.1, 2.4],
        intensity,
        falloff_type: LightFalloffType::Quadratic,
        range_rate: 1.0,
        effective_range: range,
        attenuation_scale: 1.0,
        spot_angle_deg: 0.0,
        spot_cone_falloff_deg: 0.0,
        flat_skew_rad: [0.0, 0.0],
        specular_enabled: true,
        bg_shadow_enabled: true,
        from_furniture: true,
        owner: SceneOwner::Shell,
        owner_furniture_id: None,
        is_chandelier: false,
        base_visible: true,
        base_light_active: true,
        visible: true,
        editor_hidden: false,
        anim_seed: 0,
        anim_chain: Vec::new(),
        texture_path: None,
        follows_directional_light: false,
        ssao_omnishadows: false,
        shadow_plane_near: 0.1,
        plane_extents: [0.0, 0.0],
        clip_bounds: LightClipBounds::default(),
    }
}

fn default_m2_options() -> RenderOptions {
    RenderOptions {
        enable_taa: false,
        enable_auto_exposure: false,
        enable_dof: false,
        enable_bloom: false,
        enable_godrays: false,
        enable_motion_blur: false,
        enable_vignette: false,
        enable_shadows: true,
        enable_omni_shadows: true,
        exposure: 1.0,
        ..RenderOptions::default()
    }
}

fn build_clean_mist_scene(assets: &mut GameAssets, light: SceneLight) -> Scene {
    let mut scene = Scene::build_estate(
        assets,
        None,
        0,
        true,
        Some(282),
        &InteriorOverrides::default(),
        0,
    )
    .expect("build Mist cottage interior");
    scene.point_lights.clear();
    scene.point_lights.push(light);
    scene
}

fn read_png_rgba(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = File::open(path).expect("open saved diagnostic png");
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().expect("read png info");
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("decode png frame");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn render_and_save(
    renderer: &mut Renderer,
    camera: &Camera,
    options: RenderOptions,
    png_path: &Path,
) -> Vec<u8> {
    renderer.render(camera, options).expect("render frame");
    renderer.finish_gpu().expect("finish_gpu");
    renderer.save_png(png_path).expect("save_png");
    let (w, h, rgba) = read_png_rgba(png_path);
    assert_eq!((w, h), (512, 512));
    rgba
}

fn pixel_luma(rgba: &[u8], px: usize) -> f32 {
    let o = px * 4;
    0.2126 * f32::from(rgba[o]) + 0.7152 * f32::from(rgba[o + 1]) + 0.0722 * f32::from(rgba[o + 2])
}

fn pixel_rgb_diff(a: &[u8], b: &[u8], px: usize) -> i32 {
    let o = px * 4;
    (i32::from(a[o]) - i32::from(b[o])).abs()
        + (i32::from(a[o + 1]) - i32::from(b[o + 1])).abs()
        + (i32::from(a[o + 2]) - i32::from(b[o + 2])).abs()
}

fn count_half_silhouette(
    empty_rgba: &[u8],
    scene_rgba: &[u8],
    x_range: std::ops::Range<usize>,
) -> (usize, usize) {
    let mut sil = 0usize;
    let mut lit = 0usize;
    for y in 0..512usize {
        for x in x_range.clone() {
            let px = y * 512 + x;
            if pixel_rgb_diff(scene_rgba, empty_rgba, px) >= 12 {
                sil += 1;
                if pixel_luma(scene_rgba, px) > 8.0 {
                    lit += 1;
                }
            }
        }
    }
    (sil, lit)
}

fn run_scene1_eqp_and_shadow(assets: &mut GameAssets, out_dir: &Path) {
    let options = default_m2_options();
    let light = make_shadow_point_light(Vec3::new(1.15, 2.05, 1.25), 3.4, 8.5);
    let scene = build_clean_mist_scene(assets, light);
    let camera = Camera::look_at(Vec3::new(0.05, 1.55, 2.55), Vec3::new(-0.18, 0.78, -0.35));

    let mut renderer =
        Renderer::new(None, 512, 512, assets, &scene).expect("Renderer::new (eqp/shadow)");

    // 1a. Verify EQP knee/shin flap hiding on e0084_dwn (boots on vs boots off)
    let no_shoes = CharacterSpawnSpec {
        appearance: make_c0101_e0084_appearance(false),
        anim: CharacterAnimSpec::BindPose,
        world: Mat4::IDENTITY,
        visible: true,
        cast_shadows: false,
        user_tag: 1,
    };
    let (h_no_shoes, _) = renderer
        .spawn_character(assets, &no_shoes)
        .expect("spawn e0084 without shoes");
    let dwn_indices_no_shoes: u32 = renderer
        .character_draw_diagnostics(h_no_shoes)
        .iter()
        .filter(|d| d.mdl_path.contains("e0084_dwn"))
        .map(|d| d.total_indices)
        .sum();
    renderer.remove_character(h_no_shoes);

    let with_shoes_no_shadow = CharacterSpawnSpec {
        appearance: make_c0101_e0084_appearance(true),
        anim: CharacterAnimSpec::BindPose,
        world: Mat4::IDENTITY,
        visible: true,
        cast_shadows: false,
        user_tag: 2,
    };
    let (h_unshadowed, _) = renderer
        .spawn_character(assets, &with_shoes_no_shadow)
        .expect("spawn e0084 with shoes (no shadow)");
    let dwn_indices_with_shoes: u32 = renderer
        .character_draw_diagnostics(h_unshadowed)
        .iter()
        .filter(|d| d.mdl_path.contains("e0084_dwn"))
        .map(|d| d.total_indices)
        .sum();
    assert!(
        dwn_indices_no_shoes > dwn_indices_with_shoes && dwn_indices_with_shoes > 0,
        "EQP must hide atr_hiz/atr_sne flaps on e0084_dwn when boots are worn: no_shoes={dwn_indices_no_shoes}, with_shoes={dwn_indices_with_shoes}"
    );

    // 1b. Verify GC pinning collects MDL, MTRL, and TEX paths for active characters
    let pinned = renderer.character_pinned_assets();
    assert!(
        pinned.mdls.iter().any(|p| p.contains("e0084_top")),
        "expected e0084_top.mdl pinned for GC"
    );
    assert!(
        pinned.mtrls.iter().any(|(p, _, _)| p.contains("e0084_top")),
        "expected e0084_top.mtrl pinned for GC"
    );
    assert!(
        pinned.texs.len() >= 4,
        "expected >= 4 pinned character textures, got {}",
        pinned.texs.len()
    );

    // 1c. Shadow A/B: cast_shadows=false vs cast_shadows=true under indoor shadow-casting point light
    let no_shadow_rgba = render_and_save(
        &mut renderer,
        &camera,
        options,
        &out_dir.join("m2_c0101_eqp_noshadow_tmp.png"),
    );
    renderer.remove_character(h_unshadowed);

    let with_shadow = CharacterSpawnSpec {
        cast_shadows: true,
        ..with_shoes_no_shadow
    };
    let (_h_shadowed, _) = renderer
        .spawn_character(assets, &with_shadow)
        .expect("spawn e0084 with shadows enabled");
    let shadow_png = out_dir.join("m2_c0101_eqp_shadow.png");
    let shadow_rgba = render_and_save(&mut renderer, &camera, options, &shadow_png);

    let mut darkened_px = 0usize;
    let mut luma_drop_sum = 0.0f64;
    for px in 0..(512 * 512) {
        let drop = pixel_luma(&no_shadow_rgba, px) - pixel_luma(&shadow_rgba, px);
        if drop > 8.0 {
            darkened_px += 1;
            luma_drop_sum += f64::from(drop);
        }
    }
    let mean_drop = if darkened_px > 0 {
        luma_drop_sum / darkened_px as f64
    } else {
        0.0
    };
    assert!(
        darkened_px >= 600 && mean_drop >= 14.0,
        "expected visible skinned floor shadow cast by c0101: darkened_px={darkened_px}, mean_drop={mean_drop:.2}"
    );
    eprintln!(
        "M2-1 EQP+Shadow PASS: dwn_idx {dwn_indices_no_shoes} -> {dwn_indices_with_shoes}, pinned(mdl={}, mtrl={}, tex={}), shadow_darkened_px={darkened_px} (mean_drop={mean_drop:.1}), PNG={}",
        pinned.mdls.len(),
        pinned.mtrls.len(),
        pinned.texs.len(),
        shadow_png.display()
    );
}

fn run_scene2_human_glasses_and_pbd(assets: &mut GameAssets, out_dir: &Path) {
    let options = default_m2_options();
    let light = make_shadow_point_light(Vec3::new(0.55, 1.75, 1.35), 2.8, 7.5);
    let scene = build_clean_mist_scene(assets, light);
    let mut renderer =
        Renderer::new(None, 512, 512, assets, &scene).expect("Renderer::new (glasses enpc)");

    // Permit 06: ENpcBase 1018663 (Midlander F wearing e5012 spectacles: characterglass + characterlegacy)
    let p06_appearance =
        resolve_enpc_appearance_spec(assets, 1018663).expect("resolve ENpcBase 1018663");
    let (h_p06, bounds) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: p06_appearance,
                anim: CharacterAnimSpec::BindPose,
                world: Mat4::IDENTITY,
                visible: true,
                cast_shadows: true,
                user_tag: 1018663,
            },
        )
        .expect("spawn Permit 06 ENpcBase 1018663");

    let diags = renderer.character_draw_diagnostics(h_p06);
    let glass_draws = diags
        .iter()
        .filter(|d| d.stage == CharaDrawStage::ForwardGlass)
        .count();
    let legacy_frame_draws = diags
        .iter()
        .filter(|d| {
            d.mdl_path.contains("e5012_met")
                && d.mtrl_path.contains("e5012_met")
                && d.stage == CharaDrawStage::OpaqueGBuffer
        })
        .count();
    assert!(
        glass_draws >= 1,
        "expected >= 1 ForwardGlass draw (characterglass.shpk on e5012), got {glass_draws}"
    );
    assert!(
        legacy_frame_draws >= 1,
        "expected >= 1 opaque spectacle frame draw on e5012, got {legacy_frame_draws}"
    );

    let head_y = (bounds.world_aabb.1.y - 0.24).clamp(1.1, 1.7);
    let camera = Camera::look_at(
        Vec3::new(0.14, head_y + 0.04, 1.05),
        Vec3::new(0.0, head_y - 0.06, 0.0),
    );
    let glasses_png = out_dir.join("m2_human_glasses_enpc.png");
    let rgba = render_and_save(&mut renderer, &camera, options, &glasses_png);
    let lit_px = (0..(512 * 512))
        .filter(|&px| pixel_luma(&rgba, px) > 12.0)
        .count();
    assert!(
        lit_px > 20_000,
        "expected lit Permit 06 portrait, got {lit_px}"
    );

    // Verify EQDP racial fallback + PBD cross-race deformer on Viera F (c1801) wearing e5012 spectacles
    let mut viera_cust = [0u8; 26];
    viera_cust[0x00] = 8; // Viera
    viera_cust[0x01] = 1; // Female
    viera_cust[0x02] = 1;
    viera_cust[0x03] = 50;
    viera_cust[0x04] = 15; // Rava
    viera_cust[0x05] = 1;
    viera_cust[0x06] = 1;
    let viera_spec = CharacterSpawnSpec {
        appearance: CharacterAppearanceSpec::Human(HumanAppearanceSpec {
            skeleton_id: 1801,
            customize: viera_cust,
            scale: 1.0,
            equipment: HumanEquipmentSet {
                head: EquipmentSlotSpec {
                    model_id: 5012,
                    variant: 1,
                    stain0: 10,
                    stain1: 0,
                },
                ..HumanEquipmentSet::default()
            },
            ..HumanAppearanceSpec::default()
        }),
        anim: CharacterAnimSpec::BindPose,
        world: Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0)),
        visible: true,
        cast_shadows: false,
        user_tag: 1801,
    };
    let (h_viera, _) = renderer
        .spawn_character(assets, &viera_spec)
        .expect("spawn c1801 Viera F with EQDP/PBD fallback e5012");
    let viera_diags = renderer.character_draw_diagnostics(h_viera);
    assert!(
        viera_diags
            .iter()
            .any(|d| d.mdl_path.contains("c0201e5012_met") && d.has_pbd_deform),
        "expected c1801 e5012_met to fall back to c0201 via EQDP and carry a PBD deformer"
    );
    eprintln!(
        "M2-2 Human+Glasses+PBD PASS: ENpcBase 1018663 glass_draws={glass_draws}, frame_draws={legacy_frame_draws}, c1801 PBD deform verified, PNG={}",
        glasses_png.display()
    );
}

fn run_scene3_demihumans(assets: &mut GameAssets, out_dir: &Path) {
    let options = default_m2_options();
    let light = make_shadow_point_light(Vec3::new(0.15, 2.05, 2.35), 3.2, 9.0);
    let scene = build_clean_mist_scene(assets, light);
    let camera = Camera::look_at(Vec3::new(0.0, 1.18, 3.45), Vec3::new(0.0, 0.96, 0.0));

    let mut renderer =
        Renderer::new(None, 512, 512, assets, &scene).expect("Renderer::new (demihumans)");
    let empty_rgba = render_and_save(
        &mut renderer,
        &camera,
        options,
        &out_dir.join("m2_demihuman_empty_tmp.png"),
    );

    // Loporrit Mender (ENpcBase 1045258, d1052, Scale=0.85)
    let loporrit_resolved =
        resolve_enpc_appearance(assets, 1045258).expect("resolve Loporrit 1045258");
    assert!(
        (loporrit_resolved.scale - 0.85).abs() < 1e-3,
        "expected Loporrit scale 0.85, got {}",
        loporrit_resolved.scale
    );
    let (_, lopo_bounds) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: appearance_from_resolved_enpc(&loporrit_resolved),
                anim: CharacterAnimSpec::BindPose,
                world: Mat4::from_translation(Vec3::new(-0.62, 0.0, 0.0)),
                visible: true,
                cast_shadows: true,
                user_tag: 1045258,
            },
        )
        .expect("spawn Loporrit d1052");
    assert!(
        lopo_bounds.world_aabb.1.y < 1.35 && lopo_bounds.world_aabb.1.y > 0.6,
        "expected 0.85-scaled Loporrit height in 0.6..1.35m, got {:?}",
        lopo_bounds.world_aabb
    );

    // Kojin (ENpcBase 1027015, d1028, weapon suppressed)
    let kojin_resolved = resolve_enpc_appearance(assets, 1027015).expect("resolve Kojin 1027015");
    assert!(
        kojin_resolved.main_hand.is_none(),
        "expected Kojin 1027015 weapon suppressed via 0xFFFFFFFF"
    );
    let (_, _kojin_bounds) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: appearance_from_resolved_enpc(&kojin_resolved),
                anim: CharacterAnimSpec::BindPose,
                world: Mat4::from_translation(Vec3::new(0.62, 0.0, 0.0)),
                visible: true,
                cast_shadows: true,
                user_tag: 1027015,
            },
        )
        .expect("spawn Kojin d1028");

    let png_path = out_dir.join("m2_demihuman_loporrit_kojin.png");
    let rgba = render_and_save(&mut renderer, &camera, options, &png_path);
    let (left_sil, left_lit) = count_half_silhouette(&empty_rgba, &rgba, 0..256);
    let (right_sil, right_lit) = count_half_silhouette(&empty_rgba, &rgba, 256..512);
    assert!(
        left_sil > 2_000 && left_lit > left_sil / 2,
        "expected visible lit Loporrit (left): sil={left_sil}, lit={left_lit}"
    );
    assert!(
        right_sil > 3_000 && right_lit > right_sil / 2,
        "expected visible lit Kojin (right): sil={right_sil}, lit={right_lit}"
    );
    eprintln!(
        "M2-3 Demihumans PASS: Loporrit(scale=0.85, top_y={:.2}m, sil={left_sil}) + Kojin(sil={right_sil}), PNG={}",
        lopo_bounds.world_aabb.1.y,
        png_path.display()
    );
}

fn run_scene4_monsters(assets: &mut GameAssets, out_dir: &Path) {
    let options = default_m2_options();
    let light = make_shadow_point_light(Vec3::new(0.1, 1.75, 1.95), 3.0, 8.0);
    let scene = build_clean_mist_scene(assets, light);
    let camera = Camera::look_at(Vec3::new(0.0, 0.72, 2.25), Vec3::new(0.0, 0.48, 0.0));

    let mut renderer =
        Renderer::new(None, 512, 512, assets, &scene).expect("Renderer::new (monsters)");
    let empty_rgba = render_and_save(
        &mut renderer,
        &camera,
        options,
        &out_dir.join("m2_monster_empty_tmp.png"),
    );

    // White Felyne (ENpcBase 1056024, m0966 Dawntrail PBR + 264-bone rig)
    let felyne_spec =
        resolve_enpc_appearance_spec(assets, 1056024).expect("resolve White Felyne 1056024");
    let (h_felyne, _) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: felyne_spec,
                anim: CharacterAnimSpec::BindPose,
                world: Mat4::from_translation(Vec3::new(-0.55, 0.0, 0.0)),
                visible: true,
                cast_shadows: true,
                user_tag: 1056024,
            },
        )
        .expect("spawn White Felyne m0966");
    let felyne_bones = renderer.character_base_bone_count(h_felyne);
    assert!(
        felyne_bones >= 256,
        "expected m0966 White Felyne unbounded rig >= 256 bones (264 retail), got {felyne_bones}"
    );

    // Namazu (ENpcBase 1025717 = m0405 characterlegacy.shpk; also verify 1025614 resolves cleanly)
    let _ = resolve_enpc_appearance(assets, 1025614).expect("resolve Namazu 1025614");
    let namazu_spec =
        resolve_enpc_appearance_spec(assets, 1025717).expect("resolve Namazu m0405 (1025717)");
    let (h_namazu, _) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: namazu_spec,
                anim: CharacterAnimSpec::BindPose,
                world: Mat4::from_translation(Vec3::new(0.55, 0.0, 0.0)),
                visible: true,
                cast_shadows: true,
                user_tag: 1025717,
            },
        )
        .expect("spawn Namazu m0405");
    assert!(
        renderer
            .character_draw_diagnostics(h_namazu)
            .iter()
            .any(|d| d.mdl_path.contains("m0405b0001")),
        "expected Namazu 1025717 to load m0405b0001.mdl"
    );

    let png_path = out_dir.join("m2_monster_felyne_namazu.png");
    let rgba = render_and_save(&mut renderer, &camera, options, &png_path);
    let (left_sil, left_lit) = count_half_silhouette(&empty_rgba, &rgba, 0..256);
    let (right_sil, right_lit) = count_half_silhouette(&empty_rgba, &rgba, 256..512);
    assert!(
        left_sil > 1_500 && left_lit > left_sil / 2,
        "expected visible lit White Felyne m0966 (left): sil={left_sil}, lit={left_lit}"
    );
    assert!(
        right_sil > 1_500 && right_lit > right_sil / 2,
        "expected visible lit Namazu m0405 (right): sil={right_sil}, lit={right_lit}"
    );
    eprintln!(
        "M2-4 Monsters PASS: White Felyne m0966(bones={felyne_bones}, sil={left_sil}) + Namazu m0405(sil={right_sil}), PNG={}",
        png_path.display()
    );
}

fn run_scene5_c0801_forehead_alpha_clip(assets: &mut GameAssets, out_dir: &Path) {
    let options = default_m2_options();
    let light = make_shadow_point_light(Vec3::new(0.25, 1.80, 0.95), 2.8, 7.5);
    let scene = build_clean_mist_scene(assets, light);
    let mut renderer =
        Renderer::new(None, 512, 512, assets, &scene).expect("Renderer::new (c0801 forehead)");

    // Permit 10 Junkmonger Permit A-3: ENpcBase 1024567 (c0801, Face=1, Hair=108, FacialFeature=2 -> atr_fv_b gem)
    let spec = resolve_enpc_appearance_spec(assets, 1024567).expect("resolve ENpcBase 1024567");
    let (handle, bounds) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: spec,
                anim: CharacterAnimSpec::BindPose,
                world: Mat4::IDENTITY,
                visible: true,
                cast_shadows: true,
                user_tag: 1024567,
            },
        )
        .expect("spawn ENpcBase 1024567");
    assert!(
        renderer
            .character_draw_diagnostics(handle)
            .iter()
            .any(|d| d.mtrl_path.contains("mt_c0801f0001_fac_a.mtrl")),
        "expected ENpcBase 1024567 to draw mt_c0801f0001_fac_a.mtrl"
    );

    // Tight portrait framing centered on forehead / eyebrow bridge (`y ≈ top_y - 0.14m`).
    let top_y = bounds.world_aabb.1.y;
    let focus_y = top_y - 0.14;
    let camera = Camera::look_at(
        Vec3::new(0.0, focus_y + 0.015, 0.34),
        Vec3::new(0.0, focus_y, 0.08),
    );
    let png_path = out_dir.join("m2_c0801_forehead_after.png");
    let rgba = render_and_save(&mut renderer, &camera, options, &png_path);

    let mut red_gem_px = 0usize;
    for y in 160..210usize {
        for x in 240..275usize {
            let o = (y * 512 + x) * 4;
            let (r, g, b) = (
                i32::from(rgba[o]),
                i32::from(rgba[o + 1]),
                i32::from(rgba[o + 2]),
            );
            if r >= 70 && r > g + 28 && r > b + 28 {
                red_gem_px += 1;
            }
        }
    }
    assert!(
        red_gem_px >= 12,
        "expected visible red center on c0801f0001 atr_fv_b forehead gem, got {red_gem_px} px"
    );
    eprintln!(
        "M2-5 c0801 Forehead AlphaClip PASS: top_y={top_y:.3}m focus_y={focus_y:.3}m red_gem_px={red_gem_px}, PNG={}",
        png_path.display()
    );
}

#[test]
fn character_m2_multispecies_eqp_glass_shadow_and_pbd_parity() {
    let game = game_dir();
    if !game.exists() {
        eprintln!(
            "Skipping character_m2 headless test: Global game dir not found at {}",
            game.display()
        );
        return;
    }

    let out_dir = std::env::temp_dir().join("mirage_prism_m2");
    std::fs::create_dir_all(&out_dir).expect("create $TEMP/mirage_prism_m2");

    let mut assets = GameAssets::open(game).expect("open Global 7.58 GameAssets");
    run_scene1_eqp_and_shadow(&mut assets, &out_dir);
    run_scene2_human_glasses_and_pbd(&mut assets, &out_dir);
    run_scene3_demihumans(&mut assets, &out_dir);
    run_scene4_monsters(&mut assets, &out_dir);
    run_scene5_c0801_forehead_alpha_clip(&mut assets, &out_dir);
}
