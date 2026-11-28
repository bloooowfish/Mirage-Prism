use std::fs::File;
use std::path::Path;

use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::assets::light_clip::LightClipBounds;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::character::assemble::resolve_enpc_appearance_spec;
use crate::scene::character::spec::{
    CharacterAnimSpec, CharacterAppearanceSpec, CharacterSpawnSpec, EquipmentSlotSpec,
    HumanAppearanceSpec, HumanEquipmentSet,
};
use crate::scene::ids::SceneOwner;
use crate::scene::{InteriorOverrides, LightFalloffType, Scene, SceneLight, SceneLightShape};
use crate::tests::fixtures::game_dir;

fn make_c0101_e0084_appearance() -> CharacterAppearanceSpec {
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
            feet: eq,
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

fn default_m3_options() -> RenderOptions {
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
        enable_sgb_anim: true,
        sgb_anim_speed: 1.0,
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

fn count_diff_pixels(a: &[u8], b: &[u8], threshold: i32) -> usize {
    (0..(512 * 512))
        .filter(|&px| pixel_rgb_diff(a, b, px) >= threshold)
        .count()
}

fn count_region_silhouette(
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

fn run_scene1_c0101_idle_and_shadow(assets: &mut GameAssets, out_dir: &Path) {
    let options = default_m3_options();
    let light = make_shadow_point_light(Vec3::new(1.15, 2.05, 1.25), 3.4, 8.5);
    let scene = build_clean_mist_scene(assets, light);
    let camera = Camera::look_at(Vec3::new(0.05, 1.48, 2.55), Vec3::new(-0.14, 0.78, -0.25));

    let mut renderer =
        Renderer::new(None, 512, 512, assets, &scene).expect("Renderer::new (m3 c0101)");
    // Scene 0: zero-character invariant
    renderer.set_synthetic_elapsed(Some(0.0));
    renderer.render(&camera, options).expect("render 0-chara");
    renderer.finish_gpu().expect("finish_gpu 0-chara");
    assert_eq!(renderer.character_count(), 0);
    assert!(!renderer.has_chara_stencil());

    // BindPose baseline
    let (h_c0101, _) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: make_c0101_e0084_appearance(),
                anim: CharacterAnimSpec::BindPose,
                world: Mat4::IDENTITY,
                visible: true,
                cast_shadows: true,
                user_tag: 101,
            },
        )
        .expect("spawn c0101 BindPose");
    let bind_rgba = render_and_save(
        &mut renderer,
        &camera,
        options,
        &out_dir.join("m3_c0101_bind_tmp.png"),
    );
    let bind_hand_y = renderer
        .character_bone_model_pos(h_c0101, "j_te_l")
        .expect("j_te_l bind pos")
        .y;

    // Switch live actor to LoopClip default resident idle (`cbnm_id0`) via `set_character_anim`
    renderer
        .set_character_anim(
            assets,
            h_c0101,
            &CharacterAnimSpec::LoopClip {
                pap_path: None,
                timeline_key: None,
                clip_name: None,
                speed: 1.0,
                phase_offset_sec: 0.0,
            },
        )
        .expect("set_character_anim LoopClip");
    let (clip_name, pap_char_id, clip_dur) = renderer
        .character_active_clip_info(h_c0101)
        .expect("c0101 active clip resolved");
    assert_eq!(clip_name, "cbnm_id0");
    assert_eq!(pap_char_id, 101);
    assert!(clip_dur > 0.5);

    renderer.set_synthetic_elapsed(Some(0.0));
    let t0_png = out_dir.join("m3_c0101_idle_t0.png");
    let t0_rgba = render_and_save(&mut renderer, &camera, options, &t0_png);
    let idle_hand_y = renderer
        .character_bone_model_pos(h_c0101, "j_te_l")
        .expect("j_te_l idle pos")
        .y;
    assert!(
        bind_hand_y > 1.0 && idle_hand_y < 0.95,
        "c0101 idle hands must drop naturally below bind pose: bind={bind_hand_y:.3}m, idle={idle_hand_y:.3}m"
    );

    renderer.set_synthetic_elapsed(Some(1.2));
    let t1_png = out_dir.join("m3_c0101_idle_t1.png");
    let t1_rgba = render_and_save(&mut renderer, &camera, options, &t1_png);

    let bind_vs_idle_px = count_diff_pixels(&bind_rgba, &t0_rgba, 18);
    let t0_vs_t1_px = count_diff_pixels(&t0_rgba, &t1_rgba, 8);
    assert!(
        bind_vs_idle_px >= 6_000,
        "expected strong pixel delta between A-pose bind and relaxed idle+shadow: {bind_vs_idle_px}"
    );
    assert!(
        t0_vs_t1_px >= 120,
        "expected live temporal motion delta between t=0.0s and t=1.2s: {t0_vs_t1_px}"
    );
    assert!(renderer.has_chara_stencil());
    eprintln!(
        "M3-1 c0101 Idle+Shadow PASS: clip={clip_name} dur={clip_dur:.2}s hand_y {bind_hand_y:.3}m -> {idle_hand_y:.3}m, bind_vs_idle_px={bind_vs_idle_px}, t0_vs_t1_px={t0_vs_t1_px}, PNGs={} & {}",
        t0_png.display(),
        t1_png.display()
    );
}

fn run_scene2_nonhuman_idle_trio(assets: &mut GameAssets, out_dir: &Path) {
    let options = default_m3_options();
    let light = make_shadow_point_light(Vec3::new(0.25, 2.55, 3.05), 3.8, 11.0);
    let scene = build_clean_mist_scene(assets, light);
    let camera = Camera::look_at(Vec3::new(0.0, 1.42, 4.65), Vec3::new(0.0, 1.18, 0.0));

    let mut renderer =
        Renderer::new(None, 512, 512, assets, &scene).expect("Renderer::new (m3 trio)");
    renderer.set_synthetic_elapsed(Some(0.5));
    let empty_rgba = render_and_save(
        &mut renderer,
        &camera,
        options,
        &out_dir.join("m3_trio_empty_tmp.png"),
    );

    let idle_anim = CharacterAnimSpec::LoopClip {
        pap_path: None,
        timeline_key: None,
        clip_name: None,
        speed: 1.0,
        phase_offset_sec: 0.0,
    };

    // Left: Allagan Node (ENpcBase 1025039, m0278/b0001/v2) — floats cleanly via preserved n_hara
    let node_spec = resolve_enpc_appearance_spec(assets, 1025039).expect("resolve Allagan Node");
    let (h_node, _) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: node_spec,
                anim: idle_anim.clone(),
                world: Mat4::from_translation(Vec3::new(-1.18, 0.0, 0.0)),
                visible: true,
                cast_shadows: true,
                user_tag: 1025039,
            },
        )
        .expect("spawn Allagan Node m0278");

    // Center: Ananta (ENpcBase 1025043, d1029) — coiled naturally via preserved n_hara
    let ananta_spec = resolve_enpc_appearance_spec(assets, 1025043).expect("resolve Ananta");
    let (h_ananta, _) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: ananta_spec,
                anim: idle_anim.clone(),
                world: Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
                visible: true,
                cast_shadows: true,
                user_tag: 1025043,
            },
        )
        .expect("spawn Ananta d1029");

    // Right: Festive Namazu (ENpcBase 1026169, m0494 -> PLT m0405 + hkaSkeletonMapper)
    let namazu_spec =
        resolve_enpc_appearance_spec(assets, 1026169).expect("resolve Festive Namazu");
    let (h_namazu, _) = renderer
        .spawn_character(
            assets,
            &CharacterSpawnSpec {
                appearance: namazu_spec,
                anim: idle_anim,
                world: Mat4::from_translation(Vec3::new(1.18, 0.0, 0.0)),
                visible: true,
                cast_shadows: true,
                user_tag: 1026169,
            },
        )
        .expect("spawn Festive Namazu m0494");

    let (node_clip, _, _) = renderer
        .character_active_clip_info(h_node)
        .expect("m0278 clip");
    let (ananta_clip, _, _) = renderer
        .character_active_clip_info(h_ananta)
        .expect("d1029 clip");
    let (namazu_clip, namazu_pap_id, _) = renderer
        .character_active_clip_info(h_namazu)
        .expect("m0494 redirected clip");
    assert_eq!(node_clip, "cbnm_id0");
    assert_eq!(ananta_clip, "cbnm_id0");
    assert_eq!(namazu_clip, "cbnm_id0");
    assert_eq!(
        namazu_pap_id,
        (1u32 << 16) | 405u32,
        "m0494 Festive Namazu must redirect via paploadtable.plt to m0405"
    );

    let trio_png = out_dir.join("m3_nonhuman_idle_trio.png");
    let trio_rgba = render_and_save(&mut renderer, &camera, options, &trio_png);

    let node_hara_y = renderer
        .character_bone_model_pos(h_node, "n_hara")
        .expect("m0278 n_hara")
        .y;
    let ananta_hara_y = renderer
        .character_bone_model_pos(h_ananta, "n_hara")
        .expect("d1029 n_hara")
        .y;
    assert!(
        node_hara_y > 1.5,
        "Allagan Node m0278 must hover via n_hara.y > 1.5m, got {node_hara_y:.3}m"
    );
    assert!(
        ananta_hara_y < 1.8,
        "Ananta d1029 must coil via n_hara.y < 1.8m, got {ananta_hara_y:.3}m"
    );

    let (left_sil, left_lit) = count_region_silhouette(&empty_rgba, &trio_rgba, 0..176);
    let (mid_sil, mid_lit) = count_region_silhouette(&empty_rgba, &trio_rgba, 176..340);
    let (right_sil, right_lit) = count_region_silhouette(&empty_rgba, &trio_rgba, 340..512);
    assert!(
        left_sil > 1_200 && left_lit > left_sil / 2,
        "Allagan Node (left) silhouette too small or unlit: sil={left_sil}, lit={left_lit}"
    );
    assert!(
        mid_sil > 3_000 && mid_lit > mid_sil / 2,
        "Ananta (center) silhouette too small or unlit: sil={mid_sil}, lit={mid_lit}"
    );
    assert!(
        right_sil > 1_200 && right_lit > right_sil / 2,
        "Festive Namazu (right) silhouette too small or unlit: sil={right_sil}, lit={right_lit}"
    );
    eprintln!(
        "M3-2 Non-Human Trio PASS: AllaganNode(n_hara.y={node_hara_y:.2}m, sil={left_sil}), Ananta(n_hara.y={ananta_hara_y:.2}m, sil={mid_sil}), FestiveNamazu(m0494->m0405, sil={right_sil}), PNG={}",
        trio_png.display()
    );
}

#[test]
fn character_m3_live_idle_animation_trio_and_shadow_parity() {
    let game = game_dir();
    if !game.exists() {
        eprintln!(
            "Skipping character_m3 headless test: Global game dir not found at {}",
            game.display()
        );
        return;
    }

    let out_dir = std::env::temp_dir().join("mirage_prism_m3");
    std::fs::create_dir_all(&out_dir).expect("create $TEMP/mirage_prism_m3");

    let mut assets = GameAssets::open(game).expect("open Global 7.58 GameAssets");
    run_scene1_c0101_idle_and_shadow(&mut assets, &out_dir);
    run_scene2_nonhuman_idle_trio(&mut assets, &out_dir);
}
