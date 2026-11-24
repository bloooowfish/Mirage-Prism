use crate::assets::GameAssets;
use crate::assets::avfx::AvfxModel;
use crate::renderer::gpu_cache::{GpuCache, create_1x1_bgra_srv, create_immutable_buffer};
use crate::renderer::vfx::native_apricot::{ApricotNeededKinds, NativeApricotShaders};
use crate::renderer::vfx::shader::VfxVertex;
use crate::renderer::vfx::shapes::is_shape_emitter;
use crate::renderer::vfx::sim::VfxClock;
use crate::renderer::vfx::{VfxGpuMesh, VfxRenderer, bucket_bit};
use crate::scene::VfxInstance;
use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER, D3D11_COMPARISON_NEVER,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE_ADDRESS_MIRROR, D3D11_TEXTURE_ADDRESS_MODE, D3D11_TEXTURE_ADDRESS_WRAP,
    ID3D11Device, ID3D11SamplerState,
};

mod emitters;
mod resources;
use super::blend::BlendStates;
use super::{VfxDecalDraw, VfxModelDraw, VfxQuadEmitter};
pub(super) use emitters::SceneEmitters;
use resources::{Buffers, Programs};

pub(super) fn compute_vfx_masks(
    model_draws: &[VfxModelDraw],
    quad_emitters: &[VfxQuadEmitter],
    decal_draws: &[VfxDecalDraw],
) -> (u16, u16, bool) {
    let mut bucket_mask = 0u16;
    let mut bucket_hdr_copy_mask = 0u16;
    for md in model_draws {
        let bit = bucket_bit(md.render_bucket);
        bucket_mask |= bit;
        if md.desc.tc1.use_screen_copy {
            bucket_hdr_copy_mask |= bit;
        }
    }
    for em in quad_emitters {
        let bit = bucket_bit(em.render_bucket);
        bucket_mask |= bit;
        if em.desc.tc1.use_screen_copy {
            bucket_hdr_copy_mask |= bit;
        }
    }
    let mut has_gbuffer_decals_flag = false;
    for dd in decal_draws {
        if dd.gbuffer_decal {
            has_gbuffer_decals_flag = true;
        } else {
            let bit = bucket_bit(dd.render_bucket);
            bucket_mask |= bit;
            if dd.desc.tc1.use_screen_copy {
                bucket_hdr_copy_mask |= bit;
            }
        }
    }
    (bucket_mask, bucket_hdr_copy_mask, has_gbuffer_decals_flag)
}
impl VfxRenderer {
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut GpuCache,
        instances: &[VfxInstance],
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let white_srv = create_1x1_bgra_srv(device, [255, 255, 255, 255])?;
        let (programs, buffers, flat_dist_srv, flat_normal_srv, samplers, blend_states, emitters) =
            std::thread::scope(|s| -> Result<_> {
                let t_prog = s.spawn(|| Programs::create(device));
                let t_buf = s.spawn(|| Buffers::create(device));
                let t_misc = s.spawn(|| -> Result<_> {
                    Ok((
                        create_1x1_bgra_srv(device, [128, 128, 128, 255])?,
                        create_1x1_bgra_srv(device, [255, 128, 128, 255])?,
                        build_vfx_samplers(device)?,
                        BlendStates::create(device)?,
                    ))
                });
                let emitters = SceneEmitters::prepare(device, assets, gpu, instances, &white_srv)?;
                let programs = t_prog
                    .join()
                    .map_err(|_| anyhow!("VFX program worker panicked"))??;
                let buffers = t_buf
                    .join()
                    .map_err(|_| anyhow!("VFX buffer worker panicked"))??;
                let (flat_dist_srv, flat_normal_srv, samplers, blend_states) = t_misc
                    .join()
                    .map_err(|_| anyhow!("VFX state worker panicked"))??;
                Ok((
                    programs,
                    buffers,
                    flat_dist_srv,
                    flat_normal_srv,
                    samplers,
                    blend_states,
                    emitters,
                ))
            })?;
        let Programs { vs, ps, layout } = programs;
        let Buffers {
            dynamic_vb,
            draw_id_vb,
            cb_frame,
            draw_buf,
            draw_srv,
        } = buffers;
        let SceneEmitters {
            parent_anims,
            model_draws,
            quad_emitters,
            decal_draws,
        } = emitters;
        let needed_apricot = ApricotNeededKinds {
            powder: quad_emitters.iter().any(|em| !is_shape_emitter(em)),
            shape: quad_emitters.iter().any(is_shape_emitter),
            model: model_draws.iter().any(|md| !md.is_light_model),
            light_model: model_draws.iter().any(|md| md.is_light_model),
            decal: decal_draws.iter().any(|dd| !dd.gbuffer_decal),
            gbuffer_decal: decal_draws.iter().any(|dd| dd.gbuffer_decal),
        };
        let native_apricot =
            NativeApricotShaders::load(device, assets, width, height, needed_apricot)?;
        // Transient raw SqPack and prefetched MTRL buffers are no longer needed once VFX init ends.
        gpu.clear_prefetch_cache();
        assets.clear_raw_cache();
        let (bucket_mask, bucket_hdr_copy_mask, has_gbuffer_decals_flag) =
            compute_vfx_masks(&model_draws, &quad_emitters, &decal_draws);
        let emitter_count = model_draws.len() + quad_emitters.len() + decal_draws.len();
        Ok(Self {
            vs,
            ps,
            layout,
            dynamic_vb,
            draw_id_vb,
            cb_frame,
            draw_buf,
            draw_srv,
            white_srv,
            flat_dist_srv,
            flat_normal_srv,
            samplers,
            depth_write_state: crate::renderer::d3d_helpers::create_reverse_depth_ds(
                device,
                windows::Win32::Graphics::Direct3D11::D3D11_DEPTH_WRITE_MASK_ALL,
            )?,
            blend_states,
            native_apricot,
            sim_clock: VfxClock::default(),
            parent_anims,
            free_parent_anims: Vec::new(),
            owner_map: std::collections::HashMap::new(),
            next_live_seed_idx: instances.len(),
            last_parent_anim_eval: None,
            model_draws,
            quad_emitters,
            decal_draws,
            bucket_mask,
            bucket_hdr_copy_mask,
            has_gbuffer_decals_flag,
            scratch_verts: Vec::with_capacity(512),
            draw_data_scratch: Vec::with_capacity(512),
            model_cmd_scratch: Vec::with_capacity(256),
            quad_cmd_scratch: Vec::with_capacity(256),
            model_evals_scratch: Vec::with_capacity(64),
            powder_verts_scratch: Vec::with_capacity(512),
            shape_verts_scratch: Vec::with_capacity(512),
            powder_ranges_scratch: Vec::with_capacity(128),
            shape_ranges_scratch: Vec::with_capacity(128),
            decal_cmd_scratch: Vec::with_capacity(64),
            emitter_count,
        })
    }
}
fn upload_avfx_model(device: &ID3D11Device, mdl: &AvfxModel) -> Result<Option<VfxGpuMesh>> {
    if mdl.vertices.is_empty() || mdl.indices.is_empty() {
        return Ok(None);
    }
    let mut verts = Vec::with_capacity(mdl.vertices.len());
    let mut max_r2 = 0.0f32;
    for v in &mdl.vertices {
        max_r2 = max_r2.max(Vec3::from(v.pos).length_squared());
        verts.push(VfxVertex {
            pos: v.pos,
            normal: v.normal,
            uv1: v.uv1,
            uv2: v.uv2,
            color: v.color,
        });
    }
    let vb = create_immutable_buffer(
        device,
        cast_slice(&verts),
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let ib = create_immutable_buffer(
        device,
        cast_slice(&mdl.indices),
        D3D11_BIND_INDEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    let native_bytes: &[u8] = if mdl.raw_vdrw.is_empty() {
        &[0u8; 36]
    } else {
        &mdl.raw_vdrw
    };
    let native_vb = create_immutable_buffer(
        device,
        native_bytes,
        D3D11_BIND_VERTEX_BUFFER.0 as u32,
        0,
        0,
    )?;
    Ok(Some(VfxGpuMesh {
        vb,
        native_vb,
        ib,
        index_count: mdl.indices.len() as u32,
        local_radius: max_r2.sqrt().max(0.25),
    }))
}

fn build_vfx_samplers(device: &ID3D11Device) -> Result<[[ID3D11SamplerState; 3]; 3]> {
    const MODES: [D3D11_TEXTURE_ADDRESS_MODE; 3] = [
        D3D11_TEXTURE_ADDRESS_WRAP,
        D3D11_TEXTURE_ADDRESS_CLAMP,
        D3D11_TEXTURE_ADDRESS_MIRROR,
    ];
    let make = |u_mode: D3D11_TEXTURE_ADDRESS_MODE,
                v_mode: D3D11_TEXTURE_ADDRESS_MODE|
     -> Result<ID3D11SamplerState> {
        let desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: u_mode,
            AddressV: v_mode,
            AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
        };
        let mut out = None;
        // SAFETY: The sampler descriptor and writable COM output slot are valid for the call.
        unsafe {
            device.CreateSamplerState(&desc, Some(&mut out))?;
        }
        out.ok_or_else(|| anyhow!("Failed creating VFX sampler state"))
    };
    Ok([
        [
            make(MODES[0], MODES[0])?,
            make(MODES[0], MODES[1])?,
            make(MODES[0], MODES[2])?,
        ],
        [
            make(MODES[1], MODES[0])?,
            make(MODES[1], MODES[1])?,
            make(MODES[1], MODES[2])?,
        ],
        [
            make(MODES[2], MODES[0])?,
            make(MODES[2], MODES[1])?,
            make(MODES[2], MODES[2])?,
        ],
    ])
}
