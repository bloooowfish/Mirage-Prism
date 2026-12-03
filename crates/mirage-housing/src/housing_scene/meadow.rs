//! Procedural SqPack-backed rolling-hills meadow surroundings (0 MB bundled asset footprint).

use std::f32::consts::TAU;

use anyhow::Result;
use glam::{Mat4, Quat, Vec3};

use super::ids::{HouseSize, HousingDistrict};
use crate::assets::mdl::{MeshCategory, RawMdl, RawMesh, RawVertexElement};
use crate::assets::pcb::PCB_MAT_FLOOR;
use crate::assets::tera::{
    TerrainTera, bgplate_dir_from_territory_bg, terrain_tera_path_from_territory_bg,
};
use crate::scene::OwnerTag;
use crate::scene::builder::SceneBuilder;
use crate::scene::load_territory_lgb_bytes;

pub const MEADOW_TERRAIN_MDL_PATH: &str = "procedural://meadow_terrain";

const GRID_RES: usize = 161;
const MEADOW_HALF_EXTENT: f32 = 210.0;
const VERTEX_STRIDE: u8 = 76;
const UV_TILE_PRIMARY_M: f32 = 9.0;
const UV_TILE_SECONDARY_M: f32 = 26.0;

// In FFXIV bg.shpk vertex-blended terrain materials, layer 1 (grnd2 grass) vs layer 0 (grnd3 soil).
const GRASS_BLEND_WEIGHT: f32 = 1.0;
const DIRT_BLEND_WEIGHT: f32 = 0.0;

const PREFERRED_GRASS_MTRLS: &[&str] = &[
    "bg/ffxiv/fst_f1/hou/f1h1/material/f1h1_t1_grnd2a.mtrl",
    "bg/ffxiv/fst_f1/hou/f1h1/material/f1h1_t1_grnd2a_bgs1.mtrl",
    "bg/ffxiv/fst_f1/hou/f1h1/material/f1h1_t1_grnd1a.mtrl",
];

const PREFERRED_TREE_MDLS: &[&str] = &[
    "bg/ffxiv/fst_f1/hou/f1h1/bgparts/f1h1_p1_tree1.mdl",
    "bg/ffxiv/fst_f1/hou/f1h1/bgparts/f1h1_p1_tree2.mdl",
    "bg/ffxiv/fst_f1/hou/f1h1/bgparts/f1h1_p1_tree3.mdl",
    "bg/ffxiv/fst_f1/hou/f1h1/bgparts/f1h1_p1_tree4.mdl",
    "bg/ffxiv/fst_f1/hou/f1h1/bgparts/f1h1_p1_tree5.mdl",
];

#[derive(Clone, Copy, Debug)]
pub(crate) struct ClearingRect {
    pub min_x: f32,
    pub max_x: f32,
    pub min_z: f32,
    pub max_z: f32,
}

impl ClearingRect {
    pub(crate) fn fallback_for_size(size: HouseSize) -> Self {
        let half = match size {
            HouseSize::Small => 13.5,
            HouseSize::Medium => 17.5,
            HouseSize::Large | HouseSize::Apartment | HouseSize::FcRoom => 21.5,
        };
        Self {
            min_x: -half,
            max_x: half,
            min_z: -half,
            max_z: half,
        }
    }

    pub(super) fn from_builder(builder: &SceneBuilder<'_>, size: HouseSize) -> Self {
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        let mut count = 0usize;
        for tri in &builder.shell_collision.triangles {
            if (tri.material & PCB_MAT_FLOOR) == 0 {
                continue;
            }
            for p in [tri.v0, tri.v1, tri.v2] {
                if p.x.abs() <= 35.0 && p.z.abs() <= 35.0 {
                    min_x = min_x.min(p.x);
                    max_x = max_x.max(p.x);
                    min_z = min_z.min(p.z);
                    max_z = max_z.max(p.z);
                    count += 1;
                }
            }
        }
        if count >= 4 && max_x - min_x >= 12.0 && max_z - min_z >= 12.0 {
            Self {
                min_x: min_x - 0.5,
                max_x: max_x + 0.5,
                min_z: min_z - 0.5,
                max_z: max_z + 0.5,
            }
        } else {
            Self::fallback_for_size(size)
        }
    }

    pub(crate) fn distance_outside(self, x: f32, z: f32) -> f32 {
        let dx = (self.min_x - x).max(x - self.max_x).max(0.0);
        let dz = (self.min_z - z).max(z - self.max_z).max(0.0);
        (dx * dx + dz * dz).sqrt()
    }

    fn signed_depth_inside(self, x: f32, z: f32) -> f32 {
        let ix = (x - self.min_x).min(self.max_x - x);
        let iz = (z - self.min_z).min(self.max_z - z);
        ix.min(iz).max(0.0)
    }
}

/// Deterministic smoothstep interpolation on `[edge0, edge1]`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash_2d_u32(ix: i32, iz: i32) -> f32 {
    let mut h = (ix as u32).wrapping_mul(374_761_393) ^ (iz as u32).wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn value_noise_2d(x: f32, z: f32) -> f32 {
    let ix = x.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fz = z - iz as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a = hash_2d_u32(ix, iz);
    let b = hash_2d_u32(ix + 1, iz);
    let c = hash_2d_u32(ix, iz + 1);
    let d = hash_2d_u32(ix + 1, iz + 1);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uz
}

fn fbm_2d(x: f32, z: f32) -> f32 {
    let n1 = value_noise_2d(x, z);
    let n2 = value_noise_2d(x * 2.07 + 19.3, z * 2.07 - 11.7);
    let n3 = value_noise_2d(x * 4.31 - 7.1, z * 4.31 + 23.9);
    n1 * 0.57 + n2 * 0.29 + n3 * 0.14
}

/// Evaluates the procedural meadow terrain height at world `(x, z)` around `clearing`.
pub(crate) fn meadow_height(x: f32, z: f32, clearing: ClearingRect) -> f32 {
    let dist_out = clearing.distance_outside(x, z);
    if dist_out <= 0.0 {
        let depth_in = clearing.signed_depth_inside(x, z);
        return -0.02 - 0.20 * smoothstep(0.0, 2.8, depth_in);
    }

    let hill_mask = smoothstep(4.5, 110.0, dist_out);
    let rim_mask = smoothstep(55.0, 195.0, dist_out);
    // Keep front (+Z) valley slightly lower and gentler so natural sunlight reaches the yard.
    let directional_scale = if z > 0.0 {
        let front_factor = smoothstep(0.0, 80.0, z) * (1.0 - smoothstep(40.0, 140.0, x.abs()));
        1.0 - 0.35 * front_factor
    } else {
        1.0 + 0.22 * smoothstep(0.0, 90.0, -z)
    };

    let macro_hill = fbm_2d(x * 0.014 + 4.2, z * 0.014 - 3.1);
    let rolling = fbm_2d(x * 0.036 - 8.7, z * 0.036 + 5.4) - 0.5;
    let micro = (value_noise_2d(x * 0.11, z * 0.11) - 0.5) * 0.45 * smoothstep(1.5, 14.0, dist_out);

    let valley_rise = (8.5 * macro_hill + 6.5) * hill_mask + 14.0 * rim_mask;
    let undulation = (8.0 * rolling) * smoothstep(12.0, 65.0, dist_out);
    -0.02 + (valley_rise + undulation) * directional_scale + micro
}

fn meadow_dirt_weight(x: f32, z: f32, height: f32, normal_y: f32, clearing: ClearingRect) -> f32 {
    let dist_out = clearing.distance_outside(x, z);
    // Subtle winding trail heading away from the +Z front gate plus earthy patches on steeper slopes.
    let mut dirt = 0.0f32;
    if z > clearing.max_z - 1.0 && dist_out > 0.2 && dist_out < 95.0 {
        let path_center_x =
            (z - clearing.max_z).max(0.0) * 0.18 + ((z - clearing.max_z) * 0.08).sin() * 4.5;
        let path_dist = (x - path_center_x).abs();
        let path_mask = (1.0 - smoothstep(1.6, 5.2, path_dist))
            * smoothstep(0.0, 2.5, dist_out)
            * (1.0 - smoothstep(45.0, 95.0, dist_out));
        dirt = dirt.max(path_mask * 0.72);
    }

    let slope = (1.0 - normal_y).max(0.0);
    let slope_dirt = smoothstep(0.04, 0.18, slope) * 0.55;
    let patch_noise = fbm_2d(x * 0.045 + 31.4, z * 0.045 - 14.2);
    let highland_dirt = smoothstep(10.0, 26.0, height) * smoothstep(0.56, 0.76, patch_noise) * 0.42;
    dirt.max(slope_dirt).max(highland_dirt).clamp(0.0, 0.85)
}

fn meadow_surface_frame(x: f32, z: f32, clearing: ClearingRect) -> (Vec3, Vec3, Vec3) {
    let eps = 0.75;
    let hl = meadow_height(x - eps, z, clearing);
    let hr = meadow_height(x + eps, z, clearing);
    let hd = meadow_height(x, z - eps, clearing);
    let hu = meadow_height(x, z + eps, clearing);

    let dx = Vec3::new(2.0 * eps, hr - hl, 0.0).normalize_or_zero();
    let dz = Vec3::new(0.0, hu - hd, 2.0 * eps).normalize_or_zero();
    let normal = dz.cross(dx).normalize_or_zero();
    let normal = if normal.y > 0.01 { normal } else { Vec3::Y };
    let tangent = (dx - normal * dx.dot(normal)).normalize_or_zero();
    let tangent = if tangent.length_squared() > 0.01 {
        tangent
    } else {
        Vec3::X
    };
    let binormal = normal.cross(tangent).normalize_or_zero();
    (normal, tangent, binormal)
}

fn build_meadow_vertex_elements() -> Vec<RawVertexElement> {
    vec![
        RawVertexElement {
            stream: 0,
            offset: 0,
            vertex_type: 2, // R32G32B32_FLOAT
            vertex_usage: 0,
            usage_index: 0,
        },
        RawVertexElement {
            stream: 0,
            offset: 12,
            vertex_type: 2, // R32G32B32_FLOAT
            vertex_usage: 3,
            usage_index: 0,
        },
        RawVertexElement {
            stream: 0,
            offset: 24,
            vertex_type: 3, // R32G32B32A32_FLOAT
            vertex_usage: 6,
            usage_index: 0,
        },
        RawVertexElement {
            stream: 0,
            offset: 40,
            vertex_type: 3, // R32G32B32A32_FLOAT
            vertex_usage: 5,
            usage_index: 0,
        },
        RawVertexElement {
            stream: 0,
            offset: 56,
            vertex_type: 3, // R32G32B32A32_FLOAT
            vertex_usage: 4,
            usage_index: 0,
        },
        RawVertexElement {
            stream: 0,
            offset: 72,
            vertex_type: 8, // R8G8B8A8_UNORM
            vertex_usage: 7,
            usage_index: 0,
        },
    ]
}

fn push_f32(buf: &mut Vec<u8>, v: f32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// Builds the procedural heightfield `RawMdl` covering `[-210, +210]^2` around `clearing`.
pub(crate) fn build_meadow_terrain_mdl(clearing: ClearingRect, mtrl_path: String) -> RawMdl {
    let vert_count = GRID_RES * GRID_RES;
    let quad_count = (GRID_RES - 1) * (GRID_RES - 1);
    let index_count = quad_count * 6;
    let mut vb = Vec::with_capacity(vert_count * usize::from(VERTEX_STRIDE));
    let mut ib = Vec::with_capacity(index_count * 2);

    let mut bounds_min = Vec3::splat(f32::INFINITY);
    let mut bounds_max = Vec3::splat(f32::NEG_INFINITY);
    let step = (2.0 * MEADOW_HALF_EXTENT) / (GRID_RES - 1) as f32;

    for iz in 0..GRID_RES {
        let z = -MEADOW_HALF_EXTENT + iz as f32 * step;
        for ix in 0..GRID_RES {
            let x = -MEADOW_HALF_EXTENT + ix as f32 * step;
            let y = meadow_height(x, z, clearing);
            let p = Vec3::new(x, y, z);
            bounds_min = bounds_min.min(p);
            bounds_max = bounds_max.max(p);

            let (n, t, b) = meadow_surface_frame(x, z, clearing);
            let u0 = x / UV_TILE_PRIMARY_M;
            let v0 = z / UV_TILE_PRIMARY_M;
            let u1 = x / UV_TILE_SECONDARY_M;
            let v1 = z / UV_TILE_SECONDARY_M;

            let tint_var = fbm_2d(x * 0.025 - 2.4, z * 0.025 + 9.1);
            // FFXIV bg.shpk uses 127 (~0.5) as 1.0x vertex color multiplier.
            let shade = (116.0 + tint_var * 20.0 + (n.y - 0.9) * 28.0).clamp(96.0, 142.0);
            let r_u8 = (shade * 0.96).round() as u8;
            let g_u8 = shade.round() as u8;
            let b_u8 = (shade * 0.92).round() as u8;
            let dirt_w = meadow_dirt_weight(x, z, y, n.y, clearing);
            let layer_w = GRASS_BLEND_WEIGHT + (DIRT_BLEND_WEIGHT - GRASS_BLEND_WEIGHT) * dirt_w;
            let a_u8 = (layer_w.clamp(0.0, 1.0) * 255.0).round() as u8;

            push_f32(&mut vb, x);
            push_f32(&mut vb, y);
            push_f32(&mut vb, z);
            push_f32(&mut vb, n.x);
            push_f32(&mut vb, n.y);
            push_f32(&mut vb, n.z);
            push_f32(&mut vb, t.x);
            push_f32(&mut vb, t.y);
            push_f32(&mut vb, t.z);
            push_f32(&mut vb, 1.0);
            push_f32(&mut vb, b.x);
            push_f32(&mut vb, b.y);
            push_f32(&mut vb, b.z);
            push_f32(&mut vb, 1.0);
            push_f32(&mut vb, u0);
            push_f32(&mut vb, v0);
            push_f32(&mut vb, u1);
            push_f32(&mut vb, v1);
            vb.extend_from_slice(&[r_u8, g_u8, b_u8, a_u8]);
        }
    }

    for iz in 0..(GRID_RES - 1) {
        for ix in 0..(GRID_RES - 1) {
            let i00 = (iz * GRID_RES + ix) as u16;
            let i10 = (iz * GRID_RES + ix + 1) as u16;
            let i01 = ((iz + 1) * GRID_RES + ix) as u16;
            let i11 = ((iz + 1) * GRID_RES + ix + 1) as u16;
            for idx in [i00, i01, i10, i10, i01, i11] {
                ib.extend_from_slice(&idx.to_le_bytes());
            }
        }
    }

    RawMdl {
        bg_change_material_index: 0,
        bg_crest_change_material_index: 0,
        flags1: 0,
        model_clip_distance: 0.0,
        material_names: vec![mtrl_path.clone()],
        attributes: Vec::new(),
        bone_names: Vec::new(),
        bone_tables: Vec::new(),
        submeshes: Vec::new(),
        meshes: vec![RawMesh {
            mesh_index: 0,
            category: MeshCategory::Main,
            vertex_count: vert_count as u16,
            index_count: index_count as u32,
            material_index: 0,
            bone_table_index: u16::MAX,
            start_index: 0,
            submesh_index: 0,
            submesh_count: 0,
            vertex_buffer_offsets: [0, 0, 0],
            vertex_buffer_strides: [VERTEX_STRIDE, 0, 0],
            vertex_stream_count: 1,
            elements: build_meadow_vertex_elements(),
        }],
        lod0_vb: vb,
        lod0_ib: ib,
        bounds_min,
        bounds_max,
    }
}

fn resolve_grass_mtrl(builder: &mut SceneBuilder<'_>) -> Option<String> {
    for &cand in PREFERRED_GRASS_MTRLS {
        if builder.assets.exists(cand) {
            return Some(cand.to_owned());
        }
    }
    let tid = HousingDistrict::LavenderBeds.ward_territory_id();
    let Ok((bg_name, _, _, _)) = load_territory_lgb_bytes(builder.assets, tid) else {
        return None;
    };
    let bp_dir = bgplate_dir_from_territory_bg(&bg_name);
    let tera_path = terrain_tera_path_from_territory_bg(&bg_name);
    let Ok(tera_bytes) = builder.assets.read_bytes(&tera_path) else {
        return None;
    };
    let Ok(tera) = TerrainTera::parse(&tera_bytes) else {
        return None;
    };
    for &plate in tera.plates.iter().take(16) {
        let p = TerrainTera::plate_mdl_path(&bp_dir, plate);
        if let Ok(bytes) = builder.assets.read_bytes(&p)
            && let Ok(meta) = RawMdl::parse_meta_only(&bytes)
            && let Some(m) = meta.material_names.into_iter().find(|m| m.contains("grnd"))
        {
            return Some(m);
        }
    }
    None
}

fn resolve_tree_models(builder: &SceneBuilder<'_>) -> Vec<String> {
    PREFERRED_TREE_MDLS
        .iter()
        .copied()
        .filter(|p| builder.assets.exists(p))
        .map(str::to_owned)
        .collect()
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / 16_777_215.0
    }
}

fn scatter_meadow_trees(
    builder: &mut SceneBuilder<'_>,
    clearing: ClearingRect,
    tree_mdls: &[String],
) -> Result<()> {
    if tree_mdls.is_empty() {
        return Ok(());
    }
    let mut rng = SplitMix64(0x4D45_4144_4F57_3031);
    let mut placed: Vec<(f32, f32)> = Vec::with_capacity(260);

    // Scatter trees across a jittered polar/grid lattice outside the flat yard perimeter.
    for ring in 0..11 {
        let radius_base = 29.0 + ring as f32 * 13.5;
        let ring_count = 16 + ring * 4;
        for i in 0..ring_count {
            let theta = (i as f32 + rng.next_f32() * 0.85) / (ring_count as f32) * TAU;
            let r = radius_base + (rng.next_f32() - 0.5) * 9.0;
            let x = theta.cos() * r;
            let z = theta.sin() * r;
            let dist_out = clearing.distance_outside(x, z);
            if !(16.0..=170.0).contains(&dist_out) {
                continue;
            }
            // Keep the immediate front-gate path sightline open.
            if z > clearing.max_z && z < clearing.max_z + 32.0 && x.abs() < 14.0 {
                continue;
            }
            let min_spacing_sq = if dist_out < 45.0 { 95.0 } else { 72.0 };
            if placed
                .iter()
                .any(|&(px, pz)| (px - x) * (px - x) + (pz - z) * (pz - z) < min_spacing_sq)
            {
                continue;
            }
            placed.push((x, z));

            let y = meadow_height(x, z, clearing) - 0.45;
            let yaw = rng.next_f32() * TAU;
            let scale = 0.82 + rng.next_f32() * 0.46;
            let tree_idx = (rng.next_u64() as usize) % tree_mdls.len();
            let world = Mat4::from_scale_rotation_translation(
                Vec3::splat(scale),
                Quat::from_rotation_y(yaw),
                Vec3::new(x, y, z),
            );
            let cast_dir_shadow = dist_out < 95.0;
            builder.add_static_mdl_prop(
                &tree_mdls[tree_idx],
                world,
                cast_dir_shadow,
                "meadow_tree",
            )?;
        }
    }
    Ok(())
}

/// Appends the procedural grassy rolling-hills mesh and scattered SqPack forest trees
/// around the plot built in `&builder.draw_items[..plot_draw_count]`.
pub(super) fn load_meadow_surroundings(
    builder: &mut SceneBuilder<'_>,
    size: HouseSize,
) -> Result<()> {
    use std::sync::{Mutex, OnceLock};

    type MeadowCacheEntry = ([u32; 4], String, RawMdl);
    static MEADOW_CACHE: OnceLock<Mutex<Vec<MeadowCacheEntry>>> = OnceLock::new();

    let clearing = ClearingRect::from_builder(builder, size);
    if let Some(grass_mtrl) = resolve_grass_mtrl(builder) {
        let key_bits = [
            clearing.min_x.to_bits(),
            clearing.max_x.to_bits(),
            clearing.min_z.to_bits(),
            clearing.max_z.to_bits(),
        ];
        let cache = MEADOW_CACHE.get_or_init(|| Mutex::new(Vec::new()));
        let cached_mdl = cache.lock().ok().and_then(|mut list| {
            let pos = list
                .iter()
                .position(|(b, m, _)| *b == key_bits && *m == grass_mtrl)?;
            let entry = list.remove(pos);
            let mdl = entry.2.clone();
            list.push(entry);
            Some(mdl)
        });
        let terrain_mdl = match cached_mdl {
            Some(mdl) => mdl,
            None => {
                let mdl = build_meadow_terrain_mdl(clearing, grass_mtrl.clone());
                if let Ok(mut list) = cache.lock() {
                    if list.len() >= 8 {
                        list.remove(0);
                    }
                    list.push((key_bits, grass_mtrl.clone(), mdl.clone()));
                }
                mdl
            }
        };
        builder.add_procedural_mesh(
            MEADOW_TERRAIN_MDL_PATH.to_owned(),
            terrain_mdl,
            grass_mtrl,
            OwnerTag::WORLD,
            false,
            "meadow_terrain",
        );
    }
    let tree_mdls = resolve_tree_models(builder);
    scatter_meadow_trees(builder, clearing, &tree_mdls)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meadow_height_recesses_clearing_and_rises_into_hills() {
        let clearing = ClearingRect::fallback_for_size(HouseSize::Large);
        let center_y = meadow_height(0.0, 0.0, clearing);
        let edge_y = meadow_height(clearing.max_x, 0.0, clearing);
        let rim_y = meadow_height(-160.0, -160.0, clearing);

        assert!(
            center_y < -0.15 && center_y > -0.30,
            "unexpected clearing center height {center_y}"
        );
        assert!(
            (edge_y - (-0.02)).abs() < 0.05,
            "expected clearing perimeter height near -0.02, got {edge_y}"
        );
        assert!(
            rim_y > 8.0,
            "expected scenic hillside elevation outside clearing, got {rim_y}"
        );
    }

    #[test]
    fn meadow_terrain_mdl_has_valid_vertices_and_u16_indices() {
        let clearing = ClearingRect::fallback_for_size(HouseSize::Medium);
        let mdl = build_meadow_terrain_mdl(
            clearing,
            "bg/ffxiv/fst_f1/hou/f1h1/material/f1h1_t1_grnd2a.mtrl".to_owned(),
        );
        assert_eq!(mdl.meshes.len(), 1);
        let mesh = &mdl.meshes[0];
        let vcount = GRID_RES * GRID_RES;
        assert!(vcount <= usize::from(u16::MAX));
        assert_eq!(usize::from(mesh.vertex_count), vcount);
        assert_eq!(
            mesh.index_count as usize,
            (GRID_RES - 1) * (GRID_RES - 1) * 6
        );
        assert_eq!(mdl.lod0_vb.len(), vcount * usize::from(VERTEX_STRIDE));
        assert_eq!(mdl.lod0_ib.len(), mesh.index_count as usize * 2);
        assert!(mdl.bounds_min.is_finite() && mdl.bounds_max.is_finite());
        assert!(mdl.bounds_max.y > 10.0);

        for pair in mdl.lod0_ib.chunks_exact(2) {
            let idx = u16::from_le_bytes([pair[0], pair[1]]);
            assert!(usize::from(idx) < vcount);
        }
    }
}
