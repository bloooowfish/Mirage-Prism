mod prepass;
#[path = "transparent_sort.rs"]
mod transparent_sort;
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::ptr::null_mut;
use transparent_sort::{
    MAX_INSTANCES_PER_DRAW, VisibleInstance, consecutive_batches, sort_back_to_front,
};

use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11DeviceContext1, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

use super::Renderer;
use super::culling::{Frustum, HiZOcclusion, dist_sq_point_to_aabb, transform_aabb};
use super::d3d_helpers::{dxbc_ps_output_count, dxbc_ps_uses_discard, update_dynamic_buffer};
use super::params::{pack_caustics_material_param, pack_decal_parameter_ex};
use super::types::{
    BatchInstance, BatchPass, PreparedBatch, PreparedSubPass, RenderOptions,
    encode_instance_sky_vis,
};
use crate::assets::GameAssets;
use crate::assets::env::EvaluatedEnv;
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::gpu_cache::{CbRole, GpuCache, MaterialPassBinding, SysTexRole, VsSrvRole};
use crate::renderer::shaders::ShaderCache;
use crate::renderer::ssr::pack_water_instance_matrix;
use crate::scene::Scene;

const UNKNOWN_PTR: usize = usize::MAX;

pub(super) struct TransparentScratch {
    visible: Vec<VisibleInstance>,
}

impl TransparentScratch {
    pub(super) fn with_capacity(cap: usize) -> Self {
        Self {
            visible: Vec::with_capacity(cap),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct VisibleBatchSpan {
    pub batch_idx: usize,
    pub start: usize,
    pub len: usize,
    pub dist_sq: f32,
    pub chunk_start: u32,
    pub chunk_count: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CbSlotState {
    ptr: usize,
    first: u32,
    num: u32,
}

impl CbSlotState {
    const UNKNOWN: Self = Self {
        ptr: UNKNOWN_PTR,
        first: 0,
        num: 0,
    };
}

struct PipelineBindCache {
    rs_ptr: usize,
    layout_ptr: usize,
    vs_ptr: usize,
    ps_ptr: usize,
    vb_key: (usize, [u32; 3], [u32; 3]),
    ib_ptr: usize,
    vs_cbs: [CbSlotState; 8],
    ps_cbs: [CbSlotState; 8],
    vs_srvs: [usize; 4],
    ps_srvs: [usize; 16],
    ps_samplers: [usize; 16],
}

impl Default for PipelineBindCache {
    fn default() -> Self {
        Self {
            rs_ptr: 0,
            layout_ptr: 0,
            vs_ptr: 0,
            ps_ptr: 0,
            vb_key: (0, [0; 3], [0; 3]),
            ib_ptr: 0,
            vs_cbs: [CbSlotState::UNKNOWN; 8],
            ps_cbs: [CbSlotState::UNKNOWN; 8],
            vs_srvs: [UNKNOWN_PTR; 4],
            ps_srvs: [UNKNOWN_PTR; 16],
            ps_samplers: [UNKNOWN_PTR; 16],
        }
    }
}

#[derive(Clone, Copy)]
struct InstancingRange<'a> {
    buf: &'a ID3D11Buffer,
    first_const: u32,
    num_consts: u32,
}

/// Temporarily borrows a slice of raw nullable COM pointers as `&[Option<T>]` without AddRef/Release.
///
/// # Safety
/// Every non-null pointer in `raws` must be a valid COM pointer of interface `T` that stays alive
/// for the entire duration of `f`.
unsafe fn with_raw_com_slice<T: Interface>(raws: &[*mut c_void], f: impl FnOnce(&[Option<T>])) {
    const {
        assert!(std::mem::size_of::<Option<T>>() == std::mem::size_of::<*mut c_void>());
        assert!(std::mem::align_of::<Option<T>>() == std::mem::align_of::<*mut c_void>());
    }
    let ptr = raws.as_ptr().cast::<Option<T>>();
    // SAFETY: Caller upholds liveness and interface type for every non-null entry; `Option<T>`
    // matches `*mut c_void` size/alignment (asserted above) and `f` borrows without dropping.
    let slice = unsafe { std::slice::from_raw_parts(ptr, raws.len()) };
    f(slice);
}

fn bind_vertex_buffers_raw(
    ctx: &ID3D11DeviceContext,
    vb: &ID3D11Buffer,
    strides: &[u32; 3],
    offsets: &[u32; 3],
) {
    let raw = vb.as_raw();
    let raws = [raw, raw, raw];
    // SAFETY: `vb` is borrowed across this call and all three streams share its live COM pointer;
    // `strides` and `offsets` each provide three matching entries.
    unsafe {
        with_raw_com_slice::<ID3D11Buffer>(&raws, |vbs| {
            ctx.IASetVertexBuffers(
                0,
                3,
                Some(vbs.as_ptr()),
                Some(strides.as_ptr()),
                Some(offsets.as_ptr()),
            );
        });
    }
}

struct CbStageBindings {
    raws: [*mut c_void; 8],
    firsts: [u32; 8],
    nums: [u32; 8],
    max_slot: usize,
}

struct PsResourceBindings<'a> {
    base_srvs: &'a [Option<ID3D11ShaderResourceView>; 16],
    base_samps: &'a [Option<ID3D11SamplerState>; 16],
    max_srv: u32,
    max_samp: u32,
    sys_tex_slots: &'a [(u32, SysTexRole)],
    sys_sampler_slots: &'a [(u32, SysTexRole)],
}

fn bind_cb_stage_cached(
    ctx: &ID3D11DeviceContext,
    ctx1: Option<&ID3D11DeviceContext1>,
    is_vs: bool,
    bindings: &CbStageBindings,
    cache_slots: &mut [CbSlotState; 8],
) {
    let mut slot = 0usize;
    while slot < bindings.max_slot {
        let desired = CbSlotState {
            ptr: bindings.raws[slot] as usize,
            first: bindings.firsts[slot],
            num: bindings.nums[slot],
        };
        if cache_slots[slot] == desired {
            slot += 1;
            continue;
        }
        if desired.num > 0
            && let Some(c1) = ctx1
        {
            cache_slots[slot] = desired;
            let first = desired.first;
            let num = desired.num;
            // SAFETY: `bindings.raws[slot]` points to a live constant buffer retained by the
            // caller, and `first`/`num` are 16-constant aligned D3D11.1 sub-ranges within bounds.
            unsafe {
                with_raw_com_slice::<ID3D11Buffer>(&bindings.raws[slot..=slot], |bufs| {
                    if is_vs {
                        c1.VSSetConstantBuffers1(
                            slot as u32,
                            1,
                            Some(bufs.as_ptr()),
                            Some(&first),
                            Some(&num),
                        );
                    } else {
                        c1.PSSetConstantBuffers1(
                            slot as u32,
                            1,
                            Some(bufs.as_ptr()),
                            Some(&first),
                            Some(&num),
                        );
                    }
                });
            }
            slot += 1;
            continue;
        }
        let start = slot;
        while slot < bindings.max_slot && bindings.nums[slot] == 0 {
            let d = CbSlotState {
                ptr: bindings.raws[slot] as usize,
                first: 0,
                num: 0,
            };
            if cache_slots[slot] == d {
                break;
            }
            cache_slots[slot] = d;
            slot += 1;
        }
        // SAFETY: Every non-null entry in `bindings.raws[start..slot]` is a live constant buffer
        // borrowed from `self` or `batch` for the duration of this call.
        unsafe {
            with_raw_com_slice::<ID3D11Buffer>(&bindings.raws[start..slot], |bufs| {
                if is_vs {
                    ctx.VSSetConstantBuffers(start as u32, Some(bufs));
                } else {
                    ctx.PSSetConstantBuffers(start as u32, Some(bufs));
                }
            });
        }
    }
}

fn bind_instancing_slot_cached(
    ctx1: &ID3D11DeviceContext1,
    is_vs: bool,
    slot: u32,
    range: InstancingRange<'_>,
    cache_slots: &mut [CbSlotState; 8],
) {
    let idx = slot as usize;
    if idx >= 8 {
        return;
    }
    let raw = range.buf.as_raw();
    let desired = CbSlotState {
        ptr: raw as usize,
        first: range.first_const,
        num: range.num_consts,
    };
    if cache_slots[idx] == desired {
        return;
    }
    cache_slots[idx] = desired;
    let raws = [raw];
    // SAFETY: `range.buf` is a live dynamic CB owned by `PassFrameScratch`; `first_const` and
    // `num_consts` are 16-constant aligned and within the ring buffer allocation.
    unsafe {
        with_raw_com_slice::<ID3D11Buffer>(&raws, |bufs| {
            if is_vs {
                ctx1.VSSetConstantBuffers1(
                    slot,
                    1,
                    Some(bufs.as_ptr()),
                    Some(&range.first_const),
                    Some(&range.num_consts),
                );
            } else {
                ctx1.PSSetConstantBuffers1(
                    slot,
                    1,
                    Some(bufs.as_ptr()),
                    Some(&range.first_const),
                    Some(&range.num_consts),
                );
            }
        });
    }
}

fn pack_lightshaft_instance_rows(
    inst_world: Mat4,
    cam_pos: Vec3,
    clip_distance: f32,
) -> [[f32; 4]; 10] {
    let c0 = inst_world.x_axis.truncate();
    let c1 = inst_world.y_axis.truncate();
    let c2 = inst_world.z_axis.truncate();
    let sx_inst = c0.length().max(0.01);
    let sy_inst = c1.length().max(0.01);
    let sz_inst = c2.length().max(0.01);
    let rx = (c0 / sx_inst).normalize_or(Vec3::X);
    let ry = (c1 / sy_inst).normalize_or(Vec3::Y);
    let rz = (c2 / sz_inst).normalize_or(Vec3::Z);
    let rot = Mat4::from_cols(rx.extend(0.0), ry.extend(0.0), rz.extend(0.0), Vec4::W);

    let dist = (inst_world.w_axis.truncate() - cam_pos).length();
    let dist_fade = if clip_distance > 1e-3 {
        1.0 - (dist / clip_distance).clamp(0.0, 1.0).powi(8)
    } else {
        1.0
    };

    let mut rows = [[0.0f32; 4]; 10];
    write_mat4_rows(&mut rows, 0, inst_world, 3);
    write_mat4_rows(&mut rows, 3, rot, 3);
    rows[6] = [sx_inst, sy_inst, sz_inst, dist];
    rows[7] = [dist_fade, dist_fade, dist_fade, 1.0];
    rows[8] = [1.0; 4];
    rows[9] = [1.0; 4];
    rows
}

fn find_cb_slot(cbs: &[(u32, CbRole)], target: CbRole) -> Option<u32> {
    cbs.iter()
        .find_map(|&(slot, role)| (role == target && slot < 8).then_some(slot))
}

pub(super) struct InitialBatchMeta {
    pub(super) key: super::dynamic_scene::BatchKey,
    pub(super) is_bg_change_slot: bool,
    pub(super) default_mtrl_path: String,
    pub(super) texture_paths: Vec<String>,
    pub(super) default_stains: Vec<[f32; 3]>,
}

pub(super) fn compute_enable_dither(
    has_add_data: bool,
    movable: bool,
    clip_distance: f32,
    scene_diag: f32,
) -> bool {
    if !has_add_data && !movable {
        clip_distance >= 1.0
    } else if clip_distance < 1.0 {
        false
    } else {
        let fade_band = (clip_distance * 0.15).clamp(0.5, 3.0);
        clip_distance - fade_band <= scene_diag + 4.0
    }
}

fn instance_needs_dither(inst: &BatchInstance, scene_diag: f32) -> bool {
    if inst.clip_distance < 1.0 {
        return false;
    }
    let fade_band = (inst.clip_distance * 0.15).clamp(0.5, 3.0);
    // Dither clip only discards when distance exceeds `clip_distance - fade_band`.
    // Inside a bounded scene whose diagonal is strictly below that threshold,
    // `m_DitherAlpha` stays 1.0 everywhere, so the non-dither PS is bit-identical
    // while preserving hardware Early-Z, depth prepass, and depth-only shadows.
    inst.clip_distance - fade_band <= scene_diag + 4.0
}

#[expect(
    clippy::too_many_lines,
    reason = "remediation: split the legacy D3D11 pass and binding ownership"
)]
pub(super) fn build_prepared_batches(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut ShaderCache,
    gpu: &mut GpuCache,
    scene: &Scene,
    water_vs: (&[u8], &[u8]),
    mut meta_out: Option<&mut Vec<InitialBatchMeta>>,
) -> Result<(Vec<PreparedBatch>, usize)> {
    let (water_refl_vs_bc, water_caustics_vs_bc) = water_vs;
    type BatchKey = (String, String, usize);
    let mut grouped: BTreeMap<BatchKey, Vec<BatchInstance>> = BTreeMap::new();
    let mut grouped_default_stains: HashMap<BatchKey, Vec<[f32; 3]>> = HashMap::new();
    let collect_meta = meta_out.is_some();
    for (path, raw) in &scene.procedural_models {
        gpu.insert_procedural_model(device, path, raw)?;
    }
    for item in &scene.draw_items {
        let model = gpu.get_or_load_model(device, assets, &item.mdl_path)?;
        let mesh_metas: Vec<(usize, u16)> = model
            .meshes
            .iter()
            .enumerate()
            .map(|(mi, m)| (mi, m.material_index))
            .collect();
        let meta = scene.mdl_meta(&item.mdl_path);
        let local_bounds = if let Some(m) = meta
            && m.bounds_min.is_finite()
            && m.bounds_max.is_finite()
            && (m.bounds_max - m.bounds_min).length_squared() >= 1e-4
        {
            Some((m.bounds_min, m.bounds_max))
        } else {
            None
        };
        let (aabb_min, aabb_max, always_visible) = if let Some((lmin, lmax)) = local_bounds {
            let (bmin, bmax) = transform_aabb(lmin, lmax, item.world, 0.15);
            (bmin, bmax, !bmin.is_finite() || !bmax.is_finite())
        } else {
            (Vec3::splat(-10000.0), Vec3::splat(10000.0), true)
        };
        for (mi, mat_idx) in mesh_metas {
            let Some(mtrl_path) = scene.resolved_material_path(item, usize::from(mat_idx)) else {
                continue;
            };
            if mtrl_path.is_empty() {
                continue;
            }
            let key = (mtrl_path, item.mdl_path.clone(), mi);
            if collect_meta {
                grouped_default_stains
                    .entry(key.clone())
                    .or_default()
                    .push(item.default_stain_linear);
            }
            grouped.entry(key).or_default().push(BatchInstance {
                world: item.world,
                prev_world: item.world,
                root_world: item.root_world,
                stain_linear: item.stain_linear,
                is_furniture: item.is_furniture,
                receives_room_brightness: item.receives_room_brightness,
                owner_furniture_id: item.owner_furniture_id,
                owner: item.owner,
                is_chandelier: item.is_chandelier,
                cast_dir_shadow: item.cast_dir_shadow,
                cast_omni_shadow: item.cast_omni_shadow,
                clip_distance: item.clip_distance,
                emissive_enabled: item.emissive_enabled,
                base_emissive_enabled: item.emissive_enabled,
                object_behavior: item.object_behavior.clone(),
                shaft_light: item.shaft_light,
                obset_emissive_weight: 1.0,
                emissive_override: item.emissive_override,
                base_visible: item.base_visible,
                editor_hidden: item.editor_hidden,
                shadow_dynamic: false,
                visible: item.visible && !item.editor_hidden,
                local_bounds,
                aabb_min,
                aabb_max,
                always_visible,
                is_animated: !item.anim_chain.is_empty(),
                anim_list_slot: None,
                anim_seed: item.anim_seed,
                anim_chain: item.anim_chain.clone(),
            });
        }
    }

    let scene_diag = if scene.bounds_min.is_finite() && scene.bounds_max.is_finite() {
        (scene.bounds_max - scene.bounds_min).length()
    } else {
        f32::INFINITY
    };
    gpu.ensure_scene_materials_prefetched(device, assets, shaders)?;
    let mut ps_dxbc_cache: HashMap<(String, u32), (u32, bool)> = HashMap::new();
    let mut mtrl_has_add_cache: HashMap<String, bool> = HashMap::new();
    let mut batches = Vec::with_capacity(grouped.len());
    let mut total_triangles = 0usize;
    for ((mtrl_path, mdl_path, mesh_idx), mut instances) in grouped {
        let movable = instances.iter().any(|i| !i.anim_chain.is_empty());
        let has_add_data = *mtrl_has_add_cache
            .entry(mtrl_path.clone())
            .or_insert_with(|| gpu.material_has_additional_data(assets, &mtrl_path));
        // Preserve `build_bg_scene_overrides` entry (detail maps) when `!has_add_data && !movable`;
        // otherwise drop unused dither-clip PS variants when no instance can enter the fade band.
        let enable_dither = if !has_add_data && !movable {
            instances.iter().any(|i| i.clip_distance >= 1.0)
        } else {
            instances
                .iter()
                .any(|i| instance_needs_dither(i, scene_diag))
        };
        let Some(mat) = gpu
            .get_or_load_material_variant(
                device,
                assets,
                shaders,
                &mtrl_path,
                enable_dither,
                movable,
            )?
            .cloned()
        else {
            continue;
        };
        let uses_prev_instancing = mat
            .vs_cbs
            .iter()
            .any(|&(_, role)| role == CbRole::PrevInstancing);
        if mat.is_lightshaft {
            for inst in &mut instances {
                inst.aabb_min -= Vec3::splat(4.5);
                inst.aabb_max += Vec3::splat(4.5);
            }
        }
        let mut batch_aabb_min = Vec3::splat(f32::INFINITY);
        let mut batch_aabb_max = Vec3::splat(f32::NEG_INFINITY);
        let mut any_always_visible = false;
        for inst in &instances {
            if inst.always_visible || !inst.anim_chain.is_empty() {
                any_always_visible = true;
            }
            batch_aabb_min = batch_aabb_min.min(inst.aabb_min);
            batch_aabb_max = batch_aabb_max.max(inst.aabb_max);
        }
        if !batch_aabb_min.is_finite() || !batch_aabb_max.is_finite() {
            any_always_visible = true;
            batch_aabb_min = Vec3::splat(-10000.0);
            batch_aabb_max = Vec3::splat(10000.0);
        }

        let vb = gpu.models[&mdl_path].vb.clone();
        let ib = gpu.models[&mdl_path].ib.clone();
        let mesh = &gpu.models[&mdl_path].meshes[mesh_idx];
        let layout = shaders.get_or_create_input_layout(
            device,
            &mat.shpk_path,
            mat.vs_index,
            &mesh.elements,
        )?;
        let shadow_layout = shaders.get_or_create_shadow_input_layout(device, &mesh.elements)?;
        let (ps_rt_count, uses_discard) = *ps_dxbc_cache
            .entry((mat.shpk_path.clone(), mat.ps_index))
            .or_insert_with(|| {
                shaders
                    .get_shpk(&mat.shpk_path)
                    .and_then(|pkg| pkg.pixel_shaders.bytecode(mat.ps_index as usize))
                    .map(|bc| (dxbc_ps_output_count(bc), dxbc_ps_uses_discard(bc)))
                    .unwrap_or((0, true))
            });
        let shadow_cutout_layout = if uses_discard && mat.cutout_srv.is_some() {
            shaders.get_or_create_shadow_cutout_input_layout(device, &mesh.elements)?
        } else {
            None
        };
        let water_g_semi = mat
            .water_g_semi
            .map(|b| build_prepared_subpass(device, shaders, &mat.shpk_path, &mesh.elements, b))
            .transpose()?;
        let water_light_semi = mat
            .water_light_semi
            .map(|b| build_prepared_subpass(device, shaders, &mat.shpk_path, &mesh.elements, b))
            .transpose()?;
        let water_rlr = mat
            .water_rlr
            .map(|b| build_prepared_subpass(device, shaders, &mat.shpk_path, &mesh.elements, b))
            .transpose()?;
        let water_refl_layout = if mat.is_water {
            shaders.get_or_create_water_refl_input_layout(
                device,
                water_refl_vs_bc,
                &mesh.elements,
            )?
        } else {
            None
        };
        let water_caustics_layout = if mat.is_water {
            shaders.get_or_create_water_caustics_input_layout(
                device,
                water_caustics_vs_bc,
                &mesh.elements,
            )?
        } else {
            None
        };

        if let Some(out) = meta_out.as_deref_mut() {
            let slot = usize::from(mesh.material_index);
            let mdl_meta = scene.mdl_meta(&mdl_path);
            let is_bg_change_slot =
                mdl_meta.is_some_and(|m| usize::from(m.bg_change_material_index) == slot);
            let default_mtrl_path = mdl_meta
                .and_then(|m| m.material_paths.get(slot))
                .cloned()
                .unwrap_or_default();
            let default_stains = grouped_default_stains
                .remove(&(mtrl_path.clone(), mdl_path.clone(), mesh_idx))
                .unwrap_or_default();
            out.push(InitialBatchMeta {
                key: super::dynamic_scene::BatchKey {
                    mtrl_path,
                    mdl_path,
                    mesh_idx,
                    enable_dither,
                    movable,
                },
                is_bg_change_slot,
                default_mtrl_path,
                texture_paths: mat.texture_paths,
                default_stains,
            });
        }

        total_triangles += (mesh.index_count as usize / 3) * instances.len();
        batches.push(PreparedBatch {
            vb,
            ib,
            layout,
            shadow_layout,
            shadow_cutout_layout,
            cutout_srv: mat.cutout_srv,
            cutout_sampler: mat.cutout_sampler,
            cutout_sampler_uv_mode: mat.cutout_sampler_uv_mode,
            mesh_start_index: mesh.start_index,
            mesh_index_count: mesh.index_count,
            vb_offsets: mesh.vertex_buffer_offsets,
            vb_strides: mesh.vertex_buffer_strides.map(u32::from),
            material_cb: mat.material_cb,
            vs: mat.vs,
            ps: mat.ps,
            two_sided: mat.two_sided,
            local_shadow_two_sided: super::omni_shadow::local_shadow_two_sided(
                mesh.category,
                mat.two_sided,
                mat.shadow_material_selector,
            ),
            uses_discard,
            is_transparent: mat.is_transparent,
            is_water: mat.is_water,
            is_lightshaft: mat.is_lightshaft,
            directional_shaft: mat.is_lightshaft && mat.vs_index == 1,
            is_decal: mat.is_decal,
            uses_prev_instancing,
            has_dither_clip: enable_dither && uses_discard,
            caustics_refract_rgb: mat.caustics_refract_rgb,
            decal_param: mat.decal_param,
            decal_mat0: mat.decal_mat0,
            decal_mat1: mat.decal_mat1,
            vs_sys_srvs: mat.vs_sys_srvs,
            sys_tex_slots: mat.sys_tex_slots,
            sys_sampler_slots: mat.sys_sampler_slots,
            ps_rt_count,
            ps_srvs: mat.ps_srvs,
            max_srv_slot: mat.max_srv_slot,
            ps_samplers: mat.ps_samplers,
            ps_sampler_uv_modes: mat.ps_sampler_uv_modes,
            max_sampler_slot: mat.max_sampler_slot,
            vs_cbs: mat.vs_cbs,
            ps_cbs: mat.ps_cbs,
            water_g_semi,
            water_light_semi,
            water_rlr,
            water_refl_layout,
            water_caustics_layout,
            batch_aabb_min,
            batch_aabb_max,
            any_always_visible,
            instances,
        });
    }
    Ok((batches, total_triangles))
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group water SSR pass targets, buffers and draw filters"
)]
pub(super) fn draw_water_ssr_geometry(
    ctx: &ID3D11DeviceContext,
    cb_water_inst: &ID3D11Buffer,
    batches: &[PreparedBatch],
    hiz: &HiZOcclusion,
    active_indices: &mut Vec<usize>,
    rs_cull_back: &ID3D11RasterizerState,
    rs_cull_none: &ID3D11RasterizerState,
    frustum: &Frustum,
    cam_pos: Vec3,
    use_hiz: bool,
    view: Mat4,
    show_furniture: bool,
) -> Result<()> {
    let mut cb_bound = false;
    for batch in batches {
        let Some(layout) = batch.water_refl_layout.as_ref() else {
            continue;
        };
        if !batch.is_water || batch.mesh_index_count == 0 {
            continue;
        }
        collect_filtered_indices(
            batch,
            frustum,
            hiz,
            cam_pos,
            use_hiz,
            show_furniture,
            active_indices,
        );
        if active_indices.is_empty() {
            continue;
        }
        let rs = if batch.two_sided {
            rs_cull_none
        } else {
            rs_cull_back
        };
        // SAFETY: The reflection input layout matches the mesh; the retained u16 index buffer and
        // live water instance CB cover all subsequent draws in this batch.
        unsafe {
            ctx.RSSetState(rs);
            ctx.IASetInputLayout(layout);
            ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
            if !cb_bound {
                let raws = [cb_water_inst.as_raw()];
                with_raw_com_slice::<ID3D11Buffer>(&raws, |bufs| {
                    ctx.VSSetConstantBuffers(2, Some(bufs));
                });
                cb_bound = true;
            }
        }
        bind_vertex_buffers_raw(ctx, &batch.vb, &batch.vb_strides, &batch.vb_offsets);
        for &inst_idx in active_indices.iter() {
            let inst_world = batch.instances[inst_idx].world;
            let bytes = pack_water_instance_matrix(view, inst_world);
            update_dynamic_buffer(ctx, cb_water_inst, &bytes)?;
            // SAFETY: The per-instance water matrix has been uploaded to VS slot 2 and the draw uses
            // the range of the currently bound u16 mesh index buffer.
            unsafe {
                ctx.DrawIndexed(batch.mesh_index_count, batch.mesh_start_index, 0);
            }
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group water caustics pass targets, buffers and draw filters"
)]
pub(super) fn draw_water_caustics_geometry(
    ctx: &ID3D11DeviceContext,
    cb_inst: &ID3D11Buffer,
    cb_mat: Option<&ID3D11Buffer>,
    batches: &[PreparedBatch],
    hiz: &HiZOcclusion,
    active_indices: &mut Vec<usize>,
    frustum: &Frustum,
    cam_pos: Vec3,
    use_hiz: bool,
    view: Mat4,
    show_furniture: bool,
) -> Result<usize> {
    let mut draws = 0usize;
    for batch in batches {
        let Some(layout) = batch.water_caustics_layout.as_ref() else {
            continue;
        };
        if !batch.is_water || batch.mesh_index_count == 0 {
            continue;
        }
        collect_filtered_indices(
            batch,
            frustum,
            hiz,
            cam_pos,
            use_hiz,
            show_furniture,
            active_indices,
        );
        if active_indices.is_empty() {
            continue;
        }
        if let Some(mat_cb) = cb_mat {
            let mat_bytes =
                pack_caustics_material_param(batch.caustics_refract_rgb, 0.0085, 0.0045);
            update_dynamic_buffer(ctx, mat_cb, &mat_bytes)?;
        }
        // SAFETY: The caustics layout and retained u16 index buffer match this water mesh.
        unsafe {
            ctx.IASetInputLayout(layout);
            ctx.IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
        }
        bind_vertex_buffers_raw(ctx, &batch.vb, &batch.vb_strides, &batch.vb_offsets);
        for &inst_idx in active_indices.iter() {
            let inst_world = batch.instances[inst_idx].world;
            let bytes = pack_water_instance_matrix(view, inst_world);
            update_dynamic_buffer(ctx, cb_inst, &bytes)?;
            // SAFETY: The water transform just uploaded corresponds to this instance of the bound
            // caustics mesh.
            unsafe {
                ctx.DrawIndexed(batch.mesh_index_count, batch.mesh_start_index, 0);
            }
            draws += 1;
        }
    }
    Ok(draws)
}

pub(super) fn build_prepared_subpass(
    device: &ID3D11Device,
    shaders: &mut ShaderCache,
    shpk_path: &str,
    elements: &[crate::assets::mdl::RawVertexElement],
    b: MaterialPassBinding,
) -> Result<PreparedSubPass> {
    let layout = shaders.get_or_create_input_layout(device, shpk_path, b.vs_index, elements)?;
    Ok(PreparedSubPass {
        layout,
        vs: b.vs,
        ps: b.ps,
        vs_sys_srvs: b.vs_sys_srvs,
        sys_tex_slots: b.sys_tex_slots,
        sys_sampler_slots: b.sys_sampler_slots,
        ps_srvs: b.ps_srvs,
        max_srv_slot: b.max_srv_slot,
        ps_samplers: b.ps_samplers,
        ps_sampler_uv_modes: b.ps_sampler_uv_modes,
        max_sampler_slot: b.max_sampler_slot,
        vs_cbs: b.vs_cbs,
        ps_cbs: b.ps_cbs,
    })
}

fn instance_dither_alpha(cam_pos: Vec3, inst: &BatchInstance) -> f32 {
    if inst.clip_distance >= 1.0 {
        let dist = dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max).sqrt();
        let fade_band = (inst.clip_distance * 0.15).clamp(0.5, 3.0);
        ((inst.clip_distance - dist) / fade_band).clamp(0.01, 1.0)
    } else {
        1.0
    }
}

#[derive(Clone, Copy)]
struct InstancePackCtx {
    view: Mat4,
    cam_pos: Vec3,
    level_scale: f32,
    sky_vis: f32,
    enable_housing_ssao: bool,
    elapsed_sec: f32,
}

fn pack_instance_record(inst: &BatchInstance, inst_idx: usize, ctx: &InstancePackCtx) -> [f32; 24] {
    let mv_t = (ctx.view * inst.world).transpose();
    let x = mv_t.x_axis.to_array();
    let y = mv_t.y_axis.to_array();
    let z = mv_t.z_axis.to_array();
    let sky = encode_instance_sky_vis(
        inst.receives_room_brightness.then_some(ctx.sky_vis),
        inst.is_furniture,
        ctx.enable_housing_ssao,
    );
    let wave_noise = (ctx.elapsed_sec * 1.9 + inst_idx as f32 * 1.618).sin();
    let dither_alpha = instance_dither_alpha(ctx.cam_pos, inst);
    let emissive_pow = inst.obset_emissive_weight
        * if !inst.emissive_enabled {
            0.0
        } else if inst.is_chandelier {
            ctx.level_scale
        } else {
            1.0
        };
    [
        x[0],
        x[1],
        x[2],
        x[3],
        y[0],
        y[1],
        y[2],
        y[3],
        z[0],
        z[1],
        z[2],
        z[3],
        sky,
        ctx.elapsed_sec,
        wave_noise,
        dither_alpha,
        inst.stain_linear[0],
        inst.stain_linear[1],
        inst.stain_linear[2],
        emissive_pow,
        inst.emissive_override[0],
        inst.emissive_override[1],
        inst.emissive_override[2],
        inst.emissive_override[3],
    ]
}

fn fill_instance_chunk(
    indices: &[usize],
    instances: &[BatchInstance],
    scratch: &mut [f32],
    ctx: &InstancePackCtx,
) -> usize {
    for (ci, &inst_idx) in indices.iter().enumerate() {
        let rec = pack_instance_record(&instances[inst_idx], inst_idx, ctx);
        let off = ci * 24;
        scratch[off..off + 24].copy_from_slice(&rec);
    }
    indices.len() * 24
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: group previous-frame instance packing inputs"
)]
fn fill_prev_instance_chunk(
    indices: &[usize],
    instances: &[BatchInstance],
    scratch: &mut [f32],
    prev_view: Mat4,
    cam_pos: Vec3,
    sky_vis: f32,
    enable_housing_ssao: bool,
    prev_elapsed_sec: f32,
) -> usize {
    for (ci, &inst_idx) in indices.iter().enumerate() {
        let inst = &instances[inst_idx];
        let mv_prev_t = (prev_view * inst.prev_world).transpose();
        let off = ci * 16;
        scratch[off..off + 4].copy_from_slice(&mv_prev_t.x_axis.to_array());
        scratch[off + 4..off + 8].copy_from_slice(&mv_prev_t.y_axis.to_array());
        scratch[off + 8..off + 12].copy_from_slice(&mv_prev_t.z_axis.to_array());
        scratch[off + 12] = encode_instance_sky_vis(
            inst.receives_room_brightness.then_some(sky_vis),
            inst.is_furniture,
            enable_housing_ssao,
        );
        scratch[off + 13] = prev_elapsed_sec;
        scratch[off + 14] = (prev_elapsed_sec * 1.9 + inst_idx as f32 * 1.618).sin();
        scratch[off + 15] = instance_dither_alpha(cam_pos, inst);
    }
    indices.len() * 16
}

fn collect_filtered_indices(
    batch: &PreparedBatch,
    frustum: &Frustum,
    hiz: &HiZOcclusion,
    cam_pos: Vec3,
    use_hiz: bool,
    show_furniture: bool,
    out: &mut Vec<usize>,
) {
    out.clear();
    if !batch.any_always_visible {
        if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
            return;
        }
        if use_hiz && hiz.is_aabb_occluded(batch.batch_aabb_min, batch.batch_aabb_max, cam_pos) {
            return;
        }
    }
    for (i, inst) in batch.instances.iter().enumerate() {
        if !inst.visible || (!show_furniture && inst.is_furniture) {
            continue;
        }
        if inst.clip_distance >= 1.0
            && dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max)
                > inst.clip_distance * inst.clip_distance
        {
            continue;
        }
        if !inst.always_visible {
            if !frustum.intersects_aabb(inst.aabb_min, inst.aabb_max) {
                continue;
            }
            if use_hiz
                && !inst.is_animated
                && hiz.is_aabb_occluded(inst.aabb_min, inst.aabb_max, cam_pos)
            {
                continue;
            }
        }
        out.push(i);
    }
}

fn water_instance_top_clipped(inst: &BatchInstance, frustum: &Frustum, cam_pos: Vec3) -> bool {
    if cam_pos.y > inst.aabb_max.y + 0.5 {
        return false;
    }
    let top = frustum.planes[3];
    let n = top.truncate();
    let xs = [inst.aabb_min.x, inst.aabb_max.x];
    let zs = [inst.aabb_min.z, inst.aabb_max.z];
    let y = inst.aabb_max.y;
    for &x in &xs {
        for &z in &zs {
            if n.dot(Vec3::new(x, y, z)) + top.w < 0.0 {
                return true;
            }
        }
    }
    false
}

impl Renderer {
    fn resolve_batch_cb<'a>(&'a self, batch: &'a PreparedBatch, role: CbRole) -> &'a ID3D11Buffer {
        match role {
            CbRole::Camera => &self.scratch.cb_camera,
            CbRole::Instancing => &self.scratch.cb_instancing,
            CbRole::PrevInstancing => &self.scratch.cb_prev_instancing,
            CbRole::Material => &batch.material_cb,
            CbRole::PbrCommon => &self.scratch.cb_pbr_common,
            CbRole::Wetness => &self.scratch.cb_wetness,
            CbRole::WavingParam => &self.scratch.cb_waving,
            CbRole::PrevWavingParam => &self.scratch.cb_prev_waving,
            CbRole::DecalParam => &self.scratch.cb_decal,
            CbRole::Common => &self.scratch.cb_common,
            CbRole::AmbientParam => &self.scratch.cb_ambient_single,
            CbRole::AmbientExtra => &self.scratch.cb_ambient_extra_water,
            CbRole::WaterParam => &self.scratch.cb_water,
            CbRole::LightShaftParam => &self.scratch.cb_lightshaft_param,
            CbRole::LightShaftInst => &self.scratch.cb_lightshaft_inst,
            CbRole::Zero => &self.scratch.cb_pbr_zero,
        }
    }

    fn bind_vs_sys_srvs_cached(
        &self,
        vs_sys_srvs: &[(u32, VsSrvRole)],
        cache: &mut PipelineBindCache,
    ) {
        if vs_sys_srvs.is_empty() {
            return;
        }
        let mut raws = [null_mut::<c_void>(); 4];
        let mut max_slot = 0usize;
        for &(slot, role) in vs_sys_srvs {
            let s = slot as usize;
            if s < 4 {
                let srv = match role {
                    VsSrvRole::JointMatrixArray | VsSrvRole::JointMatrixArrayPrev => {
                        &self.states.srv_joint_identity
                    }
                };
                raws[s] = srv.as_raw();
                max_slot = max_slot.max(s + 1);
            }
        }
        let mut first_diff = None;
        let mut last_diff = 0usize;
        for (s, &raw) in raws.iter().enumerate().take(max_slot) {
            let ptr = raw as usize;
            if cache.vs_srvs[s] != ptr {
                if first_diff.is_none() {
                    first_diff = Some(s);
                }
                last_diff = s;
                cache.vs_srvs[s] = ptr;
            }
        }
        if let Some(start) = first_diff {
            // SAFETY: Non-null entries in `raws[start..=last_diff]` borrow `srv_joint_identity`
            // owned by `self.states` for the duration of this call.
            unsafe {
                with_raw_com_slice::<ID3D11ShaderResourceView>(&raws[start..=last_diff], |srvs| {
                    self.gpu.ctx.VSSetShaderResources(start as u32, Some(srvs));
                });
            }
        }
    }

    fn bind_cb_list_cached(
        &self,
        batch: &PreparedBatch,
        vs_cbs: &[(u32, CbRole)],
        ps_cbs: Option<&[(u32, CbRole)]>,
        inst_range: Option<InstancingRange<'_>>,
        cache: &mut PipelineBindCache,
    ) {
        let ctx1 = inst_range.and_then(|_| self.scratch.device_context1(&self.gpu.ctx));
        let mut vs_bind = CbStageBindings {
            raws: [null_mut::<c_void>(); 8],
            firsts: [0u32; 8],
            nums: [0u32; 8],
            max_slot: 0,
        };
        for &(slot, role) in vs_cbs {
            let s = slot as usize;
            if s < 8 {
                if role == CbRole::Instancing
                    && let Some(range) = inst_range
                {
                    vs_bind.raws[s] = range.buf.as_raw();
                    vs_bind.firsts[s] = range.first_const;
                    vs_bind.nums[s] = range.num_consts;
                } else {
                    vs_bind.raws[s] = self.resolve_batch_cb(batch, role).as_raw();
                }
                vs_bind.max_slot = vs_bind.max_slot.max(s + 1);
            }
        }
        if vs_bind.max_slot > 0 {
            bind_cb_stage_cached(&self.gpu.ctx, ctx1, true, &vs_bind, &mut cache.vs_cbs);
        }

        if let Some(ps_list) = ps_cbs {
            let mut ps_bind = CbStageBindings {
                raws: [null_mut::<c_void>(); 8],
                firsts: [0u32; 8],
                nums: [0u32; 8],
                max_slot: 0,
            };
            for &(slot, role) in ps_list {
                let s = slot as usize;
                if s < 8 {
                    if role == CbRole::Instancing
                        && let Some(range) = inst_range
                    {
                        ps_bind.raws[s] = range.buf.as_raw();
                        ps_bind.firsts[s] = range.first_const;
                        ps_bind.nums[s] = range.num_consts;
                    } else {
                        ps_bind.raws[s] = self.resolve_batch_cb(batch, role).as_raw();
                    }
                    ps_bind.max_slot = ps_bind.max_slot.max(s + 1);
                }
            }
            if ps_bind.max_slot > 0 {
                bind_cb_stage_cached(&self.gpu.ctx, ctx1, false, &ps_bind, &mut cache.ps_cbs);
            }
        }
    }

    fn resolve_sys_srv(&self, role: SysTexRole) -> &ID3D11ShaderResourceView {
        match role {
            SysTexRole::Depth => &self.gpu.targets.depth_copy_srv,
            SysTexRole::VPosition => &self.gpu.targets.view_pos_srv,
            SysTexRole::LightDiffuse => {
                if self.gpu.bank1_active {
                    &self.gpu.bank1.light_diff_srv
                } else {
                    &self.gpu.targets.light_diff_srv
                }
            }
            SysTexRole::LightSpecular => {
                if self.gpu.bank1_active {
                    &self.gpu.bank1.light_spec_srv
                } else {
                    &self.gpu.targets.light_spec_srv
                }
            }
            SysTexRole::ReflectionArray => &self.scene_gpu.reflection_srv,
            SysTexRole::ReflectionCube => &self.scene_gpu.reflection_cube_srv,
            SysTexRole::WaterReflectionMap => self.ssr.water_reflection_srv(),
            SysTexRole::RefractionMap => &self.gpu.targets.hdr_copy_srv,
            SysTexRole::Caustics3D => &self.states.sys_tex.caustics_3d,
            SysTexRole::Caustics02 => &self.states.sys_tex.caustics02,
            SysTexRole::WaterFresnel => &self.states.sys_tex.fresnel,
            SysTexRole::WaterDistortion => &self.states.sys_tex.distortion,
            SysTexRole::WaterNoise => &self.states.sys_tex.noise,
            SysTexRole::Dither => &self.states.sys_tex.dither,
            SysTexRole::BlueNoise => self
                .states
                .sys_tex
                .blue_noise_for_frame(self.history.frame_index),
            SysTexRole::SssKernel => &self.states.sys_tex.sss_kernel,
            SysTexRole::DetailNormal => &self.states.sys_tex.detail_normal,
            SysTexRole::DetailColor => &self.states.sys_tex.detail_color,
        }
    }

    fn resolve_sys_sampler(&self, role: SysTexRole) -> &ID3D11SamplerState {
        match role {
            SysTexRole::Depth
            | SysTexRole::VPosition
            | SysTexRole::LightDiffuse
            | SysTexRole::LightSpecular => &self.states.point_clamp,
            SysTexRole::ReflectionArray
            | SysTexRole::ReflectionCube
            | SysTexRole::WaterReflectionMap
            | SysTexRole::RefractionMap
            | SysTexRole::WaterFresnel
            | SysTexRole::SssKernel => &self.states.linear_clamp,
            SysTexRole::Caustics3D
            | SysTexRole::Caustics02
            | SysTexRole::WaterDistortion
            | SysTexRole::DetailColor
            | SysTexRole::DetailNormal
            | SysTexRole::WaterNoise => &self.states.linear_wrap,
            SysTexRole::Dither | SysTexRole::BlueNoise => &self.states.point_wrap,
        }
    }

    fn bind_ps_resources_cached(
        &self,
        res: &PsResourceBindings<'_>,
        cache: &mut PipelineBindCache,
    ) {
        let mut srv_raws = [null_mut::<c_void>(); 16];
        let mut srv_n = (res.max_srv as usize).min(16);
        for (dst, src) in srv_raws[..srv_n].iter_mut().zip(&res.base_srvs[..srv_n]) {
            *dst = src.as_ref().map_or(null_mut(), Interface::as_raw);
        }
        for &(slot, role) in res.sys_tex_slots {
            let s = slot as usize;
            if s < 16 {
                srv_raws[s] = self.resolve_sys_srv(role).as_raw();
                srv_n = srv_n.max(s + 1);
            }
        }
        let mut srv_first = None;
        let mut srv_last = 0usize;
        for (s, &raw) in srv_raws.iter().enumerate().take(srv_n) {
            let ptr = raw as usize;
            if cache.ps_srvs[s] != ptr {
                if srv_first.is_none() {
                    srv_first = Some(s);
                }
                srv_last = s;
                cache.ps_srvs[s] = ptr;
            }
        }
        if let Some(start) = srv_first {
            // SAFETY: Non-null entries in `srv_raws[start..=srv_last]` borrow live SRVs from
            // `res.base_srvs` or `self` for the duration of this call.
            unsafe {
                with_raw_com_slice::<ID3D11ShaderResourceView>(
                    &srv_raws[start..=srv_last],
                    |srvs| {
                        self.gpu.ctx.PSSetShaderResources(start as u32, Some(srvs));
                    },
                );
            }
        }

        let mut samp_raws = [null_mut::<c_void>(); 16];
        let mut samp_n = (res.max_samp as usize).min(16);
        for (dst, src) in samp_raws[..samp_n]
            .iter_mut()
            .zip(&res.base_samps[..samp_n])
        {
            *dst = src.as_ref().map_or(null_mut(), Interface::as_raw);
        }
        for &(slot, role) in res.sys_sampler_slots {
            let s = slot as usize;
            if s < 16 {
                samp_raws[s] = self.resolve_sys_sampler(role).as_raw();
                samp_n = samp_n.max(s + 1);
            }
        }
        let mut samp_first = None;
        let mut samp_last = 0usize;
        for (s, &raw) in samp_raws.iter().enumerate().take(samp_n) {
            let ptr = raw as usize;
            if cache.ps_samplers[s] != ptr {
                if samp_first.is_none() {
                    samp_first = Some(s);
                }
                samp_last = s;
                cache.ps_samplers[s] = ptr;
            }
        }
        if let Some(start) = samp_first {
            // SAFETY: Non-null entries in `samp_raws[start..=samp_last]` borrow live samplers
            // from `res.base_samps` or `self.states` for the duration of this call.
            unsafe {
                with_raw_com_slice::<ID3D11SamplerState>(&samp_raws[start..=samp_last], |samps| {
                    self.gpu.ctx.PSSetSamplers(start as u32, Some(samps));
                });
            }
        }
    }

    fn prepare_batch_pipeline_cached(
        &self,
        batch: &PreparedBatch,
        options: RenderOptions,
        bind_ps: bool,
        inst_range: Option<InstancingRange<'_>>,
        cache: &mut PipelineBindCache,
    ) {
        let rs = if options.debug_mode == 7 {
            &self.states.raster.wireframe
        } else if batch.two_sided {
            &self.states.raster.cull_none
        } else {
            &self.states.raster.cull_back
        };

        let rs_ptr = rs.as_raw() as usize;
        let layout_ptr = batch.layout.as_raw() as usize;
        let vs_ptr = batch.vs.as_raw() as usize;
        let ps_ptr = if bind_ps {
            batch.ps.as_raw() as usize
        } else {
            0
        };
        let vb_key = (
            batch.vb.as_raw() as usize,
            batch.vb_offsets,
            batch.vb_strides,
        );
        let ib_ptr = batch.ib.as_raw() as usize;

        // SAFETY: The batch retains its VS, PS, layout, and u16 index buffer for the duration of
        // this draw setup.
        unsafe {
            if cache.rs_ptr != rs_ptr {
                self.gpu.ctx.RSSetState(rs);
                cache.rs_ptr = rs_ptr;
            }
            if cache.layout_ptr != layout_ptr {
                self.gpu.ctx.IASetInputLayout(&batch.layout);
                cache.layout_ptr = layout_ptr;
            }
            if cache.ib_ptr != ib_ptr {
                self.gpu
                    .ctx
                    .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                cache.ib_ptr = ib_ptr;
            }
            if cache.vs_ptr != vs_ptr {
                self.gpu.ctx.VSSetShader(&batch.vs, None);
                cache.vs_ptr = vs_ptr;
            }
            if bind_ps && cache.ps_ptr != ps_ptr {
                self.gpu.ctx.PSSetShader(&batch.ps, None);
                cache.ps_ptr = ps_ptr;
            }
        }
        if cache.vb_key != vb_key {
            bind_vertex_buffers_raw(
                &self.gpu.ctx,
                &batch.vb,
                &batch.vb_strides,
                &batch.vb_offsets,
            );
            cache.vb_key = vb_key;
        }

        self.bind_cb_list_cached(
            batch,
            &batch.vs_cbs,
            bind_ps.then_some(&batch.ps_cbs[..]),
            inst_range,
            cache,
        );
        self.bind_vs_sys_srvs_cached(&batch.vs_sys_srvs, cache);
    }

    pub(super) fn has_visible_forward_batches(
        &self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        show_furniture: bool,
        kind: &str,
    ) -> bool {
        let buckets = self.scratch.buckets(&self.scene_gpu.batches);
        let list: &[usize] = match kind {
            "water" => &buckets.water,
            "transparent" => &buckets.transparent,
            "lightshaft" => &buckets.lightshaft,
            "decal" => &buckets.decal,
            _ => return false,
        };
        if list.is_empty() {
            return false;
        }
        let is_water = kind == "water";
        let mut any_visible = false;

        for &batch_idx in list {
            let batch = &self.scene_gpu.batches[batch_idx];
            if !batch.any_always_visible {
                if !frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max) {
                    continue;
                }
                if use_hiz
                    && self.scene_gpu.hiz.is_aabb_occluded(
                        batch.batch_aabb_min,
                        batch.batch_aabb_max,
                        cam_pos,
                    )
                {
                    continue;
                }
            }
            for inst in &batch.instances {
                if !inst.visible || (!show_furniture && inst.is_furniture) {
                    continue;
                }
                let d2 = if inst.clip_distance >= 1.0 || is_water {
                    dist_sq_point_to_aabb(cam_pos, inst.aabb_min, inst.aabb_max)
                } else {
                    0.0
                };
                if inst.clip_distance >= 1.0 && d2 > inst.clip_distance * inst.clip_distance {
                    continue;
                }
                let passes = inst.always_visible
                    || (frustum.intersects_aabb(inst.aabb_min, inst.aabb_max)
                        && (!use_hiz
                            || inst.is_animated
                            || !self.scene_gpu.hiz.is_aabb_occluded(
                                inst.aabb_min,
                                inst.aabb_max,
                                cam_pos,
                            )));
                if !passes {
                    continue;
                }
                if !is_water {
                    return true;
                }
                any_visible = true;
                if inst.always_visible
                    || inst.is_animated
                    || d2 < 2.5 * 2.5
                    || water_instance_top_clipped(inst, frustum, cam_pos)
                {
                    return true;
                }
            }
        }
        if !any_visible {
            return false;
        }
        if is_water
            && use_hiz
            && self
                .scratch
                .water_occ
                .is_occluded_for(cam_pos, frustum, show_furniture)
        {
            return false;
        }
        true
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn draw_material_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        prev_view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        prev_elapsed_sec: f32,
        options: RenderOptions,
        pass_kind: BatchPass,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        self.scratch.visible_material_scratch.visible.clear();
        let buckets = self
            .scratch
            .batch_buckets
            .get_or_init(|| super::scene_gpu::BatchBuckets::from_batches(&self.scene_gpu.batches));
        let bucket_list: &[usize] = match pass_kind {
            BatchPass::Opaque => &buckets.opaque,
            BatchPass::Transparent => &buckets.transparent,
        };
        for &batch_idx in bucket_list {
            let batch = &self.scene_gpu.batches[batch_idx];
            collect_filtered_indices(
                batch,
                frustum,
                &self.scene_gpu.hiz,
                cam_pos,
                use_hiz,
                options.show_furniture,
                &mut self.scratch.active_indices_scratch,
            );
            for &instance_idx in &self.scratch.active_indices_scratch {
                let inst = &batch.instances[instance_idx];
                let center = if inst.local_bounds.is_some() && !inst.always_visible {
                    0.5 * inst.aabb_min + 0.5 * inst.aabb_max
                } else {
                    inst.world.w_axis.truncate()
                };
                self.scratch
                    .visible_material_scratch
                    .visible
                    .push(VisibleInstance::new(batch_idx, instance_idx, center, view));
            }
        }
        if pass_kind == BatchPass::Transparent {
            sort_back_to_front(&mut self.scratch.visible_material_scratch.visible);
        }
        let pack_ctx = InstancePackCtx {
            view,
            cam_pos,
            level_scale,
            sky_vis,
            enable_housing_ssao: options.enable_housing_ssao,
            elapsed_sec,
        };
        let mut indices = [0; MAX_INSTANCES_PER_DRAW];
        let mut visible = std::mem::take(&mut self.scratch.visible_material_scratch.visible);
        for run in consecutive_batches(&visible) {
            let batch_idx = run[0].batch_idx;
            let (mesh_index_count, mesh_start_index, uses_prev) = {
                let batch = &self.scene_gpu.batches[batch_idx];
                self.prepare_batch_pipeline_cached(batch, options, true, None, &mut cache);
                let sys_tex: &[(u32, SysTexRole)] = if pass_kind == BatchPass::Transparent {
                    &batch.sys_tex_slots
                } else {
                    &[]
                };
                let sys_samp: &[(u32, SysTexRole)] = if pass_kind == BatchPass::Transparent {
                    &batch.sys_sampler_slots
                } else {
                    &[]
                };
                self.bind_ps_resources_cached(
                    &PsResourceBindings {
                        base_srvs: &batch.ps_srvs,
                        base_samps: &batch.ps_samplers,
                        max_srv: batch.max_srv_slot,
                        max_samp: batch.max_sampler_slot,
                        sys_tex_slots: sys_tex,
                        sys_sampler_slots: sys_samp,
                    },
                    &mut cache,
                );
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    batch.uses_prev_instancing,
                )
            };

            for chunk in run.chunks(MAX_INSTANCES_PER_DRAW) {
                let count = chunk.len();
                for (dst, src) in indices.iter_mut().zip(chunk) {
                    *dst = src.instance_idx;
                }
                let floats = fill_instance_chunk(
                    &indices[..count],
                    &self.scene_gpu.batches[batch_idx].instances,
                    &mut self.scratch.instance_scratch,
                    &pack_ctx,
                );
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_instancing,
                    cast_slice(&self.scratch.instance_scratch[..floats]),
                )?;
                if uses_prev {
                    let prev_floats = fill_prev_instance_chunk(
                        &indices[..count],
                        &self.scene_gpu.batches[batch_idx].instances,
                        &mut self.scratch.prev_instance_scratch,
                        prev_view,
                        cam_pos,
                        sky_vis,
                        options.enable_housing_ssao,
                        prev_elapsed_sec,
                    );
                    update_dynamic_buffer(
                        &self.gpu.ctx,
                        &self.scratch.cb_prev_instancing,
                        cast_slice(&self.scratch.prev_instance_scratch[..prev_floats]),
                    )?;
                }
                // SAFETY: The instance count is at most 33 and matches the uploaded transform chunk;
                // this mesh supplies the bound index range.
                unsafe {
                    self.gpu.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        count as u32,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
            }
        }
        visible.clear();
        self.scratch.visible_material_scratch.visible = visible;
        Ok(draws)
    }

    fn bind_water_pass_state(
        &self,
        batch: &PreparedBatch,
        options: RenderOptions,
        use_water_rlr: bool,
        cache: &mut PipelineBindCache,
    ) -> bool {
        let rs = if options.debug_mode == 7 {
            &self.states.raster.wireframe
        } else if batch.two_sided {
            &self.states.raster.cull_none
        } else {
            &self.states.raster.cull_back
        };
        let rs_ptr = rs.as_raw() as usize;
        let vb_key = (
            batch.vb.as_raw() as usize,
            batch.vb_offsets,
            batch.vb_strides,
        );
        let ib_ptr = batch.ib.as_raw() as usize;

        if cache.vb_key != vb_key {
            bind_vertex_buffers_raw(
                &self.gpu.ctx,
                &batch.vb,
                &batch.vb_strides,
                &batch.vb_offsets,
            );
            cache.vb_key = vb_key;
        }
        let (
            layout,
            vs,
            ps,
            vs_cbs,
            ps_cbs,
            vs_sys_srvs,
            ps_srvs,
            ps_samps,
            max_srv,
            max_samp,
            sys_tex,
            sys_samp,
        ) = if use_water_rlr && let Some(sub) = batch.water_rlr.as_ref() {
            (
                &sub.layout,
                &sub.vs,
                &sub.ps,
                &sub.vs_cbs[..],
                &sub.ps_cbs[..],
                &sub.vs_sys_srvs[..],
                &sub.ps_srvs,
                &sub.ps_samplers,
                sub.max_srv_slot,
                sub.max_sampler_slot,
                &sub.sys_tex_slots[..],
                &sub.sys_sampler_slots[..],
            )
        } else {
            (
                &batch.layout,
                &batch.vs,
                &batch.ps,
                &batch.vs_cbs[..],
                &batch.ps_cbs[..],
                &batch.vs_sys_srvs[..],
                &batch.ps_srvs,
                &batch.ps_samplers,
                batch.max_srv_slot,
                batch.max_sampler_slot,
                &batch.sys_tex_slots[..],
                &batch.sys_sampler_slots[..],
            )
        };

        let layout_ptr = layout.as_raw() as usize;
        let vs_ptr = vs.as_raw() as usize;
        let ps_ptr = ps.as_raw() as usize;
        // SAFETY: The water subpass layout, shaders, rasterizer state, and u16 index buffer are
        // retained by `batch` and `self.states`.
        unsafe {
            if cache.rs_ptr != rs_ptr {
                self.gpu.ctx.RSSetState(rs);
                cache.rs_ptr = rs_ptr;
            }
            if cache.ib_ptr != ib_ptr {
                self.gpu
                    .ctx
                    .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                cache.ib_ptr = ib_ptr;
            }
            if cache.layout_ptr != layout_ptr {
                self.gpu.ctx.IASetInputLayout(layout);
                cache.layout_ptr = layout_ptr;
            }
            if cache.vs_ptr != vs_ptr {
                self.gpu.ctx.VSSetShader(vs, None);
                cache.vs_ptr = vs_ptr;
            }
            if cache.ps_ptr != ps_ptr {
                self.gpu.ctx.PSSetShader(ps, None);
                cache.ps_ptr = ps_ptr;
            }
        }
        self.bind_cb_list_cached(batch, vs_cbs, Some(ps_cbs), None, cache);
        self.bind_vs_sys_srvs_cached(vs_sys_srvs, cache);
        self.bind_ps_resources_cached(
            &PsResourceBindings {
                base_srvs: ps_srvs,
                base_samps: ps_samps,
                max_srv,
                max_samp,
                sys_tex_slots: sys_tex,
                sys_sampler_slots: sys_samp,
            },
            cache,
        );
        vs_cbs
            .iter()
            .any(|&(_, role)| role == CbRole::LightShaftInst)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn draw_water_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        options: RenderOptions,
        use_water_rlr: bool,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        self.scratch.water_order_scratch.clear();
        {
            let buckets = self.scratch.batch_buckets.get_or_init(|| {
                super::scene_gpu::BatchBuckets::from_batches(&self.scene_gpu.batches)
            });
            for &i in &buckets.water {
                let b = &self.scene_gpu.batches[i];
                let c = 0.5 * (b.batch_aabb_min + b.batch_aabb_max);
                self.scratch
                    .water_order_scratch
                    .push((i, c.distance_squared(cam_pos)));
            }
        }
        self.scratch
            .water_order_scratch
            .sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let pack_ctx = InstancePackCtx {
            view,
            cam_pos,
            level_scale,
            sky_vis,
            enable_housing_ssao: options.enable_housing_ssao,
            elapsed_sec,
        };
        let occ_slot = self.scratch.water_occ.begin_probe(&self.gpu.ctx);
        let order_len = self.scratch.water_order_scratch.len();
        let draw_result: Result<()> = (|| {
            for oi in 0..order_len {
                let batch_idx = self.scratch.water_order_scratch[oi].0;
                {
                    let batch = &self.scene_gpu.batches[batch_idx];
                    collect_filtered_indices(
                        batch,
                        frustum,
                        &self.scene_gpu.hiz,
                        cam_pos,
                        use_hiz,
                        options.show_furniture,
                        &mut self.scratch.active_indices_scratch,
                    );
                }
                let active_len = self.scratch.active_indices_scratch.len();
                if active_len == 0 {
                    continue;
                }
                if active_len > 1 {
                    let instances = &self.scene_gpu.batches[batch_idx].instances;
                    self.scratch.active_indices_scratch.sort_by(|&a, &b| {
                        let da = dist_sq_point_to_aabb(
                            cam_pos,
                            instances[a].aabb_min,
                            instances[a].aabb_max,
                        );
                        let db = dist_sq_point_to_aabb(
                            cam_pos,
                            instances[b].aabb_min,
                            instances[b].aabb_max,
                        );
                        db.total_cmp(&da)
                    });
                }

                let uses_single_inst = self.bind_water_pass_state(
                    &self.scene_gpu.batches[batch_idx],
                    options,
                    use_water_rlr,
                    &mut cache,
                );
                let mesh_index_count = self.scene_gpu.batches[batch_idx].mesh_index_count;
                let mesh_start_index = self.scene_gpu.batches[batch_idx].mesh_start_index;
                if uses_single_inst {
                    for si in 0..active_len {
                        let inst_idx = self.scratch.active_indices_scratch[si];
                        let inst_world =
                            self.scene_gpu.batches[batch_idx].instances[inst_idx].world;
                        let mv_t = (view * inst_world).transpose();
                        let mut rows = [[0.0f32; 4]; 10];
                        rows[0] = mv_t.x_axis.to_array();
                        rows[1] = mv_t.y_axis.to_array();
                        rows[2] = mv_t.z_axis.to_array();
                        rows[3] = [1.0, 1.0, 1.0, 1.0];
                        update_dynamic_buffer(
                            &self.gpu.ctx,
                            &self.scratch.cb_lightshaft_inst,
                            cast_slice(&rows),
                        )?;
                        // SAFETY: The single-instance water shader has the current mesh transform
                        // uploaded and uses the range of its bound index buffer.
                        unsafe {
                            self.gpu
                                .ctx
                                .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                        }
                        draws += 1;
                    }
                } else {
                    let mut off = 0usize;
                    while off < active_len {
                        let count = (active_len - off).min(33);
                        let floats = fill_instance_chunk(
                            &self.scratch.active_indices_scratch[off..off + count],
                            &self.scene_gpu.batches[batch_idx].instances,
                            &mut self.scratch.instance_scratch,
                            &pack_ctx,
                        );
                        update_dynamic_buffer(
                            &self.gpu.ctx,
                            &self.scratch.cb_instancing,
                            cast_slice(&self.scratch.instance_scratch[..floats]),
                        )?;
                        // SAFETY: This water draw uses at most 33 visible transforms written into
                        // the current instancing buffer.
                        unsafe {
                            self.gpu.ctx.DrawIndexedInstanced(
                                mesh_index_count,
                                count as u32,
                                mesh_start_index,
                                0,
                                0,
                            );
                        }
                        draws += 1;
                        off += count;
                    }
                }
            }
            Ok(())
        })();
        if let Some(slot) = occ_slot {
            self.scratch.water_occ.end_probe(
                &self.gpu.ctx,
                slot,
                self.scene_gpu.anim_motion_epoch,
                draws > 0 && draw_result.is_ok(),
            );
        }
        draw_result?;
        Ok(draws)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn draw_water_subpass_batches(
        &mut self,
        is_light_semi: bool,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        level_scale: f32,
        sky_vis: f32,
        elapsed_sec: f32,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let pack_ctx = InstancePackCtx {
            view,
            cam_pos,
            level_scale,
            sky_vis,
            enable_housing_ssao: options.enable_housing_ssao,
            elapsed_sec,
        };
        let bucket_len = {
            let buckets = self.scratch.buckets(&self.scene_gpu.batches);
            if is_light_semi {
                buckets.water_light_semi.len()
            } else {
                buckets.water_g_semi.len()
            }
        };
        for bi in 0..bucket_len {
            let batch_idx = {
                let buckets = self.scratch.buckets(&self.scene_gpu.batches);
                if is_light_semi {
                    buckets.water_light_semi[bi]
                } else {
                    buckets.water_g_semi[bi]
                }
            };
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                collect_filtered_indices(
                    batch,
                    frustum,
                    &self.scene_gpu.hiz,
                    cam_pos,
                    use_hiz,
                    options.show_furniture,
                    &mut self.scratch.active_indices_scratch,
                );
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            let (mesh_index_count, mesh_start_index) = {
                let batch = &self.scene_gpu.batches[batch_idx];
                let sub = if is_light_semi {
                    batch.water_light_semi.as_ref().unwrap()
                } else {
                    batch.water_g_semi.as_ref().unwrap()
                };
                let rs = if options.debug_mode == 7 {
                    &self.states.raster.wireframe
                } else if batch.two_sided {
                    &self.states.raster.cull_none
                } else {
                    &self.states.raster.cull_back
                };
                let rs_ptr = rs.as_raw() as usize;
                let layout_ptr = sub.layout.as_raw() as usize;
                let vs_ptr = sub.vs.as_raw() as usize;
                let ps_ptr = sub.ps.as_raw() as usize;
                let vb_key = (
                    batch.vb.as_raw() as usize,
                    batch.vb_offsets,
                    batch.vb_strides,
                );
                let ib_ptr = batch.ib.as_raw() as usize;
                // SAFETY: The semitransparent subpass layout, shaders, and u16 index buffer belong
                // to this retained water batch.
                unsafe {
                    if cache.rs_ptr != rs_ptr {
                        self.gpu.ctx.RSSetState(rs);
                        cache.rs_ptr = rs_ptr;
                    }
                    if cache.layout_ptr != layout_ptr {
                        self.gpu.ctx.IASetInputLayout(&sub.layout);
                        cache.layout_ptr = layout_ptr;
                    }
                    if cache.ib_ptr != ib_ptr {
                        self.gpu
                            .ctx
                            .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                        cache.ib_ptr = ib_ptr;
                    }
                    if cache.vs_ptr != vs_ptr {
                        self.gpu.ctx.VSSetShader(&sub.vs, None);
                        cache.vs_ptr = vs_ptr;
                    }
                    if cache.ps_ptr != ps_ptr {
                        self.gpu.ctx.PSSetShader(&sub.ps, None);
                        cache.ps_ptr = ps_ptr;
                    }
                }
                if cache.vb_key != vb_key {
                    bind_vertex_buffers_raw(
                        &self.gpu.ctx,
                        &batch.vb,
                        &batch.vb_strides,
                        &batch.vb_offsets,
                    );
                    cache.vb_key = vb_key;
                }
                self.bind_cb_list_cached(batch, &sub.vs_cbs, Some(&sub.ps_cbs), None, &mut cache);
                self.bind_vs_sys_srvs_cached(&sub.vs_sys_srvs, &mut cache);
                self.bind_ps_resources_cached(
                    &PsResourceBindings {
                        base_srvs: &sub.ps_srvs,
                        base_samps: &sub.ps_samplers,
                        max_srv: sub.max_srv_slot,
                        max_samp: sub.max_sampler_slot,
                        sys_tex_slots: &sub.sys_tex_slots,
                        sys_sampler_slots: &sub.sys_sampler_slots,
                    },
                    &mut cache,
                );
                (batch.mesh_index_count, batch.mesh_start_index)
            };

            let mut off = 0usize;
            while off < active_len {
                let count = (active_len - off).min(33);
                let floats = fill_instance_chunk(
                    &self.scratch.active_indices_scratch[off..off + count],
                    &self.scene_gpu.batches[batch_idx].instances,
                    &mut self.scratch.instance_scratch,
                    &pack_ctx,
                );
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_instancing,
                    cast_slice(&self.scratch.instance_scratch[..floats]),
                )?;
                // SAFETY: The Bank 1 subpass uses the prepared mesh index range and at most 33
                // just-uploaded instance records.
                unsafe {
                    self.gpu.ctx.DrawIndexedInstanced(
                        mesh_index_count,
                        count as u32,
                        mesh_start_index,
                        0,
                        0,
                    );
                }
                draws += 1;
                off += count;
            }
        }
        Ok(draws)
    }

    pub(super) fn draw_lightshaft_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        eval_env: &EvaluatedEnv,
        elapsed_sec: f32,
        show_furniture: bool,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let bucket_len = self
            .scratch
            .buckets(&self.scene_gpu.batches)
            .lightshaft
            .len();
        for bi in 0..bucket_len {
            let batch_idx = self.scratch.buckets(&self.scene_gpu.batches).lightshaft[bi];
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                collect_filtered_indices(
                    batch,
                    frustum,
                    &self.scene_gpu.hiz,
                    cam_pos,
                    use_hiz,
                    show_furniture,
                    &mut self.scratch.active_indices_scratch,
                );
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                let rs = if batch.two_sided {
                    &self.states.raster.cull_none
                } else {
                    &self.states.raster.cull_back
                };
                let rs_ptr = rs.as_raw() as usize;
                let layout_ptr = batch.layout.as_raw() as usize;
                let vs_ptr = batch.vs.as_raw() as usize;
                let ps_ptr = batch.ps.as_raw() as usize;
                let vb_key = (
                    batch.vb.as_raw() as usize,
                    batch.vb_offsets,
                    batch.vb_strides,
                );
                let ib_ptr = batch.ib.as_raw() as usize;
                // SAFETY: The shaft mesh supplies its own retained layout, shaders, rasterizer
                // state (`0x1402AF040` honors material `two_sided`), and u16 index buffer.
                unsafe {
                    if cache.rs_ptr != rs_ptr {
                        self.gpu.ctx.RSSetState(rs);
                        cache.rs_ptr = rs_ptr;
                    }
                    if cache.layout_ptr != layout_ptr {
                        self.gpu.ctx.IASetInputLayout(&batch.layout);
                        cache.layout_ptr = layout_ptr;
                    }
                    if cache.ib_ptr != ib_ptr {
                        self.gpu
                            .ctx
                            .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                        cache.ib_ptr = ib_ptr;
                    }
                    if cache.vs_ptr != vs_ptr {
                        self.gpu.ctx.VSSetShader(&batch.vs, None);
                        cache.vs_ptr = vs_ptr;
                    }
                    if cache.ps_ptr != ps_ptr {
                        self.gpu.ctx.PSSetShader(&batch.ps, None);
                        cache.ps_ptr = ps_ptr;
                    }
                }
                if cache.vb_key != vb_key {
                    bind_vertex_buffers_raw(
                        &self.gpu.ctx,
                        &batch.vb,
                        &batch.vb_strides,
                        &batch.vb_offsets,
                    );
                    cache.vb_key = vb_key;
                }
                self.bind_cb_list_cached(
                    batch,
                    &batch.vs_cbs,
                    Some(&batch.ps_cbs),
                    None,
                    &mut cache,
                );
                self.bind_vs_sys_srvs_cached(&batch.vs_sys_srvs, &mut cache);
                self.bind_ps_resources_cached(
                    &PsResourceBindings {
                        base_srvs: &batch.ps_srvs,
                        base_samps: &batch.ps_samplers,
                        max_srv: batch.max_srv_slot,
                        max_samp: batch.max_sampler_slot,
                        sys_tex_slots: &[],
                        sys_sampler_slots: &[],
                    },
                    &mut cache,
                );
            }
            let mesh_index_count = self.scene_gpu.batches[batch_idx].mesh_index_count;
            let mesh_start_index = self.scene_gpu.batches[batch_idx].mesh_start_index;
            for si in 0..active_len {
                let inst_idx = self.scratch.active_indices_scratch[si];
                let batch = &self.scene_gpu.batches[batch_idx];
                let instance = &batch.instances[inst_idx];
                let emitter = instance
                    .shaft_light
                    .and_then(|index| self.scene_gpu.scene_lights.get(index));
                let Some((beam_dir, shaft_rgb)) =
                    super::lightshaft::shaft_lighting(batch.directional_shaft, emitter, eval_env)
                else {
                    continue;
                };
                let inst_world = instance.world;
                let ls_param =
                    super::lightshaft::pack_lightshaft_param(beam_dir, shaft_rgb, elapsed_sec);
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_lightshaft_param,
                    cast_slice(&ls_param),
                )?;

                let rows =
                    pack_lightshaft_instance_rows(inst_world, cam_pos, instance.clip_distance);
                update_dynamic_buffer(
                    &self.gpu.ctx,
                    &self.scratch.cb_lightshaft_inst,
                    cast_slice(&rows),
                )?;
                // SAFETY: The shaft instance constants have been uploaded and the draw uses the
                // bound shaft mesh's start index and count.
                unsafe {
                    self.gpu
                        .ctx
                        .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }

    pub(super) fn draw_decal_batches(
        &mut self,
        frustum: &Frustum,
        cam_pos: Vec3,
        use_hiz: bool,
        view: Mat4,
        proj: Mat4,
        options: RenderOptions,
    ) -> Result<usize> {
        let mut draws = 0usize;
        let mut cache = PipelineBindCache::default();
        let bucket_len = self.scratch.buckets(&self.scene_gpu.batches).decal.len();
        for bi in 0..bucket_len {
            let batch_idx = self.scratch.buckets(&self.scene_gpu.batches).decal[bi];
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                collect_filtered_indices(
                    batch,
                    frustum,
                    &self.scene_gpu.hiz,
                    cam_pos,
                    use_hiz,
                    options.show_furniture,
                    &mut self.scratch.active_indices_scratch,
                );
            }
            let active_len = self.scratch.active_indices_scratch.len();
            if active_len == 0 {
                continue;
            }
            let (mesh_index_count, mesh_start_index, decal_param, decal_mat0, decal_mat1) = {
                let batch = &self.scene_gpu.batches[batch_idx];
                self.prepare_batch_pipeline_cached(batch, options, true, None, &mut cache);
                self.bind_ps_resources_cached(
                    &PsResourceBindings {
                        base_srvs: &batch.ps_srvs,
                        base_samps: &batch.ps_samplers,
                        max_srv: batch.max_srv_slot,
                        max_samp: batch.max_sampler_slot,
                        sys_tex_slots: &batch.sys_tex_slots,
                        sys_sampler_slots: &batch.sys_sampler_slots,
                    },
                    &mut cache,
                );
                (
                    batch.mesh_index_count,
                    batch.mesh_start_index,
                    batch.decal_param,
                    batch.decal_mat0,
                    batch.decal_mat1,
                )
            };
            for si in 0..active_len {
                let inst_idx = self.scratch.active_indices_scratch[si];
                let inst = &self.scene_gpu.batches[batch_idx].instances[inst_idx];
                let mut param = decal_param;
                param[2] = instance_dither_alpha(cam_pos, inst);
                let mat0 = [
                    decal_mat0[0] * inst.stain_linear[0],
                    decal_mat0[1] * inst.stain_linear[1],
                    decal_mat0[2] * inst.stain_linear[2],
                    decal_mat0[3],
                ];
                let mat1 = if inst.emissive_enabled {
                    decal_mat1
                } else {
                    [0.0; 4]
                };
                let decal_bytes =
                    pack_decal_parameter_ex(inst.world, view, proj, param, mat0, mat1);
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_decal, &decal_bytes)?;
                // SAFETY: The bound decal mesh index range is drawn after uploading this
                // instance's projector and material constants.
                unsafe {
                    self.gpu
                        .ctx
                        .DrawIndexed(mesh_index_count, mesh_start_index, 0);
                }
                draws += 1;
            }
        }
        Ok(draws)
    }
}
