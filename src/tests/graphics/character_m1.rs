use std::fs::File;
use std::path::Path;

use glam::{Mat4, Vec3};

use crate::assets::GameAssets;
use crate::assets::light_clip::LightClipBounds;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::character::spec::{
    CharacterAnimSpec, CharacterAppearanceSpec, CharacterSpawnSpec, EquipmentSlotSpec,
    HumanAppearanceSpec, HumanEquipmentSet,
};
use crate::scene::ids::SceneOwner;
use crate::scene::{InteriorOverrides, LightFalloffType, Scene, SceneLight, SceneLightShape};
use crate::tests::fixtures::game_dir;

fn make_c0101_e0084_appearance(stain0: u8, stain1: u8) -> CharacterAppearanceSpec {
    let mut customize = [0u8; 26];
    customize[0x00] = 1; // Hyur
    customize[0x01] = 0; // Male
    customize[0x02] = 1; // BodyType 1
    customize[0x03] = 50; // Height 50
    customize[0x04] = 1; // Midlander
    customize[0x05] = 1; // Face 1 (8-bone U16x4)
    customize[0x06] = 1; // Hair 1 (usage 5 + 6)
    customize[0x08] = 24; // Warm fair skin
    customize[0x09] = 40; // Right eye blue
    customize[0x0A] = 46; // Rich dark brown hair (human.cmp 0x4C00 + 46*8)
    customize[0x0D] = 46; // Eyebrow / tattoo tint
    customize[0x0F] = 40; // Left eye blue
    customize[0x15] = 50; // Muscle tone

    let eq = EquipmentSlotSpec {
        model_id: 84, // e0084 Hyur Midlander Male starter set (Dawntrail character.shpk)
        variant: 1,
        stain0,
        stain1,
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

fn make_indoor_point_light(pos: Vec3) -> SceneLight {
    let world = Mat4::from_translation(pos);
    SceneLight {
        shape: SceneLightShape::Point,
        position: pos,
        direction: Vec3::NEG_Y,
        world,
        root_world: world,
        world_scale: 1.0,
        base_color_linear: [3.6, 2.8, 2.1],
        color_linear: [3.6, 2.8, 2.1],
        intensity: 2.5,
        falloff_type: LightFalloffType::Quadratic,
        range_rate: 1.0,
        effective_range: 7.5,
        attenuation_scale: 1.0,
        spot_angle_deg: 0.0,
        spot_cone_falloff_deg: 0.0,
        flat_skew_rad: [0.0, 0.0],
        specular_enabled: true,
        bg_shadow_enabled: false,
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

fn read_png_rgba(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = File::open(path).expect("open saved diagnostic png");
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().expect("read png info");
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("decode png frame");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn render_and_read(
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

fn assert_m1_pixel_parity(
    empty_rgba: &[u8],
    unlit_rgba: &[u8],
    undyed_rgba: &[u8],
    dyed_rgba: &[u8],
    undyed_png: &Path,
    dyed_png: &Path,
) {
    let px_count = 512 * 512;
    let mut sil_pixels = 0usize;
    let mut non_black_sil = 0usize;
    let mut unlit_luma_sum = 0.0f64;
    let mut lit_luma_sum = 0.0f64;
    let mut dye_changed_pixels = 0usize;
    let mut dye_diff_sum = 0.0f64;

    for px in 0..px_count {
        if pixel_rgb_diff(unlit_rgba, empty_rgba, px) >= 12 {
            sil_pixels += 1;
            let lit_y = pixel_luma(undyed_rgba, px);
            let unlit_y = pixel_luma(unlit_rgba, px);
            if lit_y > 8.0 {
                non_black_sil += 1;
            }
            unlit_luma_sum += f64::from(unlit_y);
            lit_luma_sum += f64::from(lit_y);

            let dye_diff = pixel_rgb_diff(dyed_rgba, undyed_rgba, px);
            if dye_diff >= 18 {
                dye_changed_pixels += 1;
            }
            dye_diff_sum += f64::from(dye_diff);
        }
    }

    assert!(
        sil_pixels > 4_000,
        "expected visible character silhouette (>4000 px), got {sil_pixels}"
    );
    assert!(
        non_black_sil > sil_pixels / 2,
        "expected non-black shaded character pixels, got {non_black_sil}/{sil_pixels}"
    );
    let mean_unlit = unlit_luma_sum / sil_pixels as f64;
    let mean_lit = lit_luma_sum / sil_pixels as f64;
    assert!(
        mean_lit > mean_unlit + 8.0,
        "indoor point light must visibly illuminate character (0xB8 stencil + Pass 2 0x20): unlit={mean_unlit:.2}, lit={mean_lit:.2}"
    );
    let mean_dye_diff = dye_diff_sum / sil_pixels as f64;
    assert!(
        dye_changed_pixels > 1_000 && mean_dye_diff > 10.0,
        "2-channel dye (Stain0=1 Snow White, Stain1=10 Dalamud Red) must visibly recolor e0084: changed_px={dye_changed_pixels}, mean_rgb_diff={mean_dye_diff:.2}"
    );
    eprintln!(
        "M1 PASS: sil_px={sil_pixels}, non_black={non_black_sil}, luma unlit={mean_unlit:.1} -> lit={mean_lit:.1}, dye_changed_px={dye_changed_pixels} (mean_diff={mean_dye_diff:.1}), PNGs: {} & {}",
        undyed_png.display(),
        dyed_png.display()
    );
}

#[test]
fn character_m1_c0101_e0084_bind_pose_lighting_and_two_channel_dye() {
    let game = game_dir();
    if !game.exists() {
        eprintln!(
            "Skipping character_m1 headless test: Global game dir not found at {}",
            game.display()
        );
        return;
    }

    let out_dir = std::env::temp_dir().join("mirage_prism_m1");
    std::fs::create_dir_all(&out_dir).expect("create $TEMP/mirage_prism_m1");

    let mut assets = GameAssets::open(game).expect("open Global 7.58 GameAssets");
    let mut base_scene = Scene::build_estate(
        &mut assets,
        None,
        0,
        true,
        Some(282), // Mist Cottage interior
        &InteriorOverrides::default(),
        0,
    )
    .expect("build Mist cottage interior");
    // Strip ambient room point lights from the baseline so the indoor point light A/B is crisp.
    base_scene.point_lights.clear();

    let camera = Camera::look_at(Vec3::new(0.0, 1.05, 2.35), Vec3::new(0.0, 0.92, 0.0));
    let options = RenderOptions {
        enable_taa: false,
        enable_auto_exposure: false,
        enable_dof: false,
        enable_bloom: false,
        enable_godrays: false,
        enable_motion_blur: false,
        enable_vignette: false,
        exposure: 1.0,
        ..RenderOptions::default()
    };

    // 1. 0-character scene must incur zero character runtime / stencil flag
    let mut base_renderer =
        Renderer::new(None, 512, 512, &mut assets, &base_scene).expect("Renderer::new (empty)");
    assert_eq!(base_renderer.character_count(), 0);
    assert!(!base_renderer.has_chara_stencil());
    let empty_rgba = render_and_read(
        &mut base_renderer,
        &camera,
        options,
        &out_dir.join("m1_room_empty.png"),
    );
    assert!(!base_renderer.has_chara_stencil());

    // 2. Spawn c0101 + e0084 (undyed) in unlit baseline room
    let undyed_spec = CharacterSpawnSpec {
        appearance: make_c0101_e0084_appearance(0, 0),
        anim: CharacterAnimSpec::BindPose,
        world: Mat4::IDENTITY,
        visible: true,
        cast_shadows: true,
        user_tag: 0xC0101,
    };
    let (h_base, bounds) = base_renderer
        .spawn_character(&mut assets, &undyed_spec)
        .expect("spawn c0101+e0084");
    assert_eq!(base_renderer.character_count(), 1);
    assert!(
        bounds.local_aabb.1.y > 1.4,
        "expected humanoid height > 1.4m, got {:?}",
        bounds.local_aabb
    );
    let ray_hits =
        base_renderer.raycast_characters(Vec3::new(0.0, 1.0, 2.5), Vec3::new(0.0, 0.0, -1.0));
    assert_eq!(ray_hits.len(), 1);
    assert_eq!(ray_hits[0].user_tag, 0xC0101);

    let unlit_rgba = render_and_read(
        &mut base_renderer,
        &camera,
        options,
        &out_dir.join("m1_c0101_unlit_room.png"),
    );
    assert!(base_renderer.has_chara_stencil());

    // Exercise Tier-1 transform, visibility, bounds & anim lifecycle helpers
    assert!(base_renderer.character_bounds(h_base).is_some());
    assert!(
        base_renderer
            .set_character_transform(h_base, Mat4::IDENTITY, true)
            .is_some()
    );
    base_renderer.set_character_visible(h_base, false);
    base_renderer.set_character_visible(h_base, true);
    base_renderer
        .set_character_anim(&mut assets, h_base, &CharacterAnimSpec::BindPose)
        .expect("set_character_anim");

    // Remove actor -> count drops to 0 & stencil flag clears
    assert!(base_renderer.remove_character(h_base));
    assert_eq!(base_renderer.character_count(), 0);
    base_renderer
        .render(&camera, options)
        .expect("render after remove");
    assert!(!base_renderer.has_chara_stencil());
    drop(base_renderer);

    // 3. Indoor room WITH strong warm point light + initial Scene::characters spawn
    let mut lit_scene = Scene::build_estate(
        &mut assets,
        None,
        0,
        true,
        Some(282),
        &InteriorOverrides::default(),
        0,
    )
    .expect("build lit Mist cottage interior");
    lit_scene
        .point_lights
        .push(make_indoor_point_light(Vec3::new(0.85, 1.45, 1.45)));
    lit_scene.characters.push(undyed_spec);

    let mut lit_renderer =
        Renderer::new(None, 512, 512, &mut assets, &lit_scene).expect("Renderer::new (lit chara)");
    assert_eq!(lit_renderer.character_count(), 1);
    let lit_handle = lit_renderer
        .raycast_characters(Vec3::new(0.0, 1.0, 2.5), Vec3::new(0.0, 0.0, -1.0))[0]
        .handle;

    let undyed_png = out_dir.join("m1_c0101_undyed.png");
    let undyed_rgba = render_and_read(&mut lit_renderer, &camera, options, &undyed_png);
    assert!(lit_renderer.has_chara_stencil());

    // 4. Atomic replace with 2-channel dye (Stain0 = 1 Snow White, Stain1 = 10 Dalamud Red)
    let dyed_appearance = make_c0101_e0084_appearance(1, 10);
    lit_renderer
        .replace_character(
            &mut assets,
            lit_handle,
            &dyed_appearance,
            &CharacterAnimSpec::BindPose,
        )
        .expect("replace_character with 2-channel dye");
    let dyed_png = out_dir.join("m1_c0101_dyed.png");
    let dyed_rgba = render_and_read(&mut lit_renderer, &camera, options, &dyed_png);
    assert_m1_pixel_parity(
        &empty_rgba,
        &unlit_rgba,
        &undyed_rgba,
        &dyed_rgba,
        &undyed_png,
        &dyed_png,
    );
}
