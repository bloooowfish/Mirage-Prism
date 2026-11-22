pub mod native_apricot;
mod shader;

use std::collections::HashMap;
use std::mem::size_of;

use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::{EulerRot, Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::{
    D3D_SRV_DIMENSION_BUFFER, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND, D3D11_BLEND_DESC, D3D11_BLEND_DEST_COLOR,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_ONE, D3D11_BLEND_OP,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_OP_REV_SUBTRACT, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO,
    D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER,
    D3D11_CPU_ACCESS_WRITE, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_INPUT_ELEMENT_DESC,
    D3D11_INPUT_PER_INSTANCE_DATA, D3D11_INPUT_PER_VERTEX_DATA, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_SAMPLER_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_MIRROR, D3D11_TEXTURE_ADDRESS_MODE,
    D3D11_TEXTURE_ADDRESS_WRAP, D3D11_USAGE_DYNAMIC, ID3D11BlendState, ID3D11Buffer,
    ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32_FLOAT,
    DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_UNKNOWN,
};
use windows::core::{Interface, s};

use crate::assets::GameAssets;
use crate::assets::avfx::{
    ApricotRenderBucket, AvfxBlendMode, AvfxModel, AvfxParticleDesc, AvfxParticleKind, AvfxUvSet,
    ParsedAvfx, parse_avfx,
};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::culling::{Frustum, HiZOcclusion};
use crate::renderer::gpu_cache::{GpuCache, create_1x1_bgra_srv, create_immutable_buffer};
use crate::renderer::shaders::compile_hlsl;
use crate::scene::VfxInstance;

use native_apricot::NativeApricotShaders;
use shader::{
    MAX_QUAD_VERTS, MAX_VFX_DRAWS, VFX_HLSL, VfxDrawData, VfxFrameCb, VfxVertex, upload_frame_cb,
    upload_slice,
};

#[derive(Clone)]
struct VfxGpuMesh {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    index_count: u32,
    local_radius: f32,
}

struct VfxModelDraw {
    inst_world: Mat4,
    world_origin: Vec3,
    bound_radius: f32,
    mesh: VfxGpuMesh,
    tc1_srv: ID3D11ShaderResourceView,
    tc2_srv: Option<ID3D11ShaderResourceView>,
    td_srv: Option<ID3D11ShaderResourceView>,
    desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    from_furniture: bool,
    is_chandelier: bool,
    phase: f32,
}

struct VfxQuadEmitter {
    inst_world: Mat4,
    world_pos: Vec3,
    bound_radius: f32,
    inst_scale_x: f32,
    inst_scale_y: f32,
    tc1_srv: ID3D11ShaderResourceView,
    tc2_srv: Option<ID3D11ShaderResourceView>,
    td_srv: Option<ID3D11ShaderResourceView>,
    desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    count: u8,
    from_furniture: bool,
    is_chandelier: bool,
    phase: f32,
}

#[derive(Clone, Copy)]
struct ModelDrawCmd {
    md_idx: usize,
    draw_idx: u32,
}

#[derive(Clone, Copy)]
struct QuadDrawCmd {
    em_idx: usize,
    draw_idx: u32,
    start_vert: u32,
    vert_count: u32,
}

struct CachedAvfxGpu {
    parsed: ParsedAvfx,
    meshes: Vec<Option<VfxGpuMesh>>,
}

pub struct VfxRenderer {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    dynamic_vb: ID3D11Buffer,
    draw_id_vb: ID3D11Buffer,
    cb_frame: ID3D11Buffer,
    draw_buf: ID3D11Buffer,
    draw_srv: ID3D11ShaderResourceView,
    white_srv: ID3D11ShaderResourceView,
    flat_dist_srv: ID3D11ShaderResourceView,
    samplers: [[ID3D11SamplerState; 3]; 3],
    bs_vfx_additive: ID3D11BlendState,
    bs_vfx_screen: ID3D11BlendState,
    bs_vfx_subtract: ID3D11BlendState,
    bs_vfx_multiply: ID3D11BlendState,
    bs_vfx_alpha_pre9: ID3D11BlendState,
    bs_vfx_alpha: ID3D11BlendState,
    native_apricot: NativeApricotShaders,
    model_draws: Vec<VfxModelDraw>,
    quad_emitters: Vec<VfxQuadEmitter>,
    scratch_verts: Vec<VfxVertex>,
    draw_data_scratch: Vec<VfxDrawData>,
    model_cmd_scratch: Vec<ModelDrawCmd>,
    quad_cmd_scratch: Vec<QuadDrawCmd>,
    pub emitter_count: usize,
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
        let vs_bc = compile_hlsl(VFX_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(VFX_HLSL, "PSMain", "ps_5_0")?;

        let mut vs = None;
        let mut ps = None;
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
        }
        let vs = vs.ok_or_else(|| anyhow!("Failed creating VFX VS"))?;
        let ps = ps.ok_or_else(|| anyhow!("Failed creating VFX PS"))?;

        let layout_desc = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("NORMAL"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 12,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 24,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 32,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("COLOR"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 40,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 2,
                Format: DXGI_FORMAT_R32_UINT,
                InputSlot: 1,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
            },
        ];
        let mut layout = None;
        unsafe {
            device.CreateInputLayout(&layout_desc, &vs_bc, Some(&mut layout))?;
        }
        let layout = layout.ok_or_else(|| anyhow!("Failed creating VFX InputLayout"))?;

        let vb_desc = D3D11_BUFFER_DESC {
            ByteWidth: (MAX_QUAD_VERTS * size_of::<VfxVertex>()) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut dynamic_vb = None;
        unsafe {
            device.CreateBuffer(&vb_desc, None, Some(&mut dynamic_vb))?;
        }
        let dynamic_vb = dynamic_vb.ok_or_else(|| anyhow!("Failed creating VFX dynamic VB"))?;

        let draw_ids: Vec<u32> = (0..MAX_VFX_DRAWS as u32).collect();
        let draw_id_vb = create_immutable_buffer(
            device,
            cast_slice(&draw_ids),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<VfxFrameCb>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb_frame = None;
        unsafe {
            device.CreateBuffer(&cb_desc, None, Some(&mut cb_frame))?;
        }
        let cb_frame = cb_frame.ok_or_else(|| anyhow!("Failed creating VFX frame CB"))?;

        let draw_buf_desc = D3D11_BUFFER_DESC {
            ByteWidth: (MAX_VFX_DRAWS * size_of::<VfxDrawData>()) as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: size_of::<VfxDrawData>() as u32,
        };
        let mut draw_buf = None;
        let mut draw_srv = None;
        unsafe {
            device.CreateBuffer(&draw_buf_desc, None, Some(&mut draw_buf))?;
            let db = draw_buf.unwrap();
            let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_UNKNOWN,
                ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                ..Default::default()
            };
            srv_desc.Anonymous.Buffer.Anonymous2.NumElements = MAX_VFX_DRAWS as u32;
            device.CreateShaderResourceView(&db, Some(&srv_desc), Some(&mut draw_srv))?;
            draw_buf = Some(db);
        }

        let white_srv = create_1x1_bgra_srv(device, [255, 255, 255, 255])?;
        let flat_dist_srv = create_1x1_bgra_srv(device, [128, 128, 128, 255])?;
        let samplers = build_vfx_samplers(device)?;
        let make_blend = |src_rgb: D3D11_BLEND,
                          dst_rgb: D3D11_BLEND,
                          op_rgb: D3D11_BLEND_OP,
                          src_a: D3D11_BLEND,
                          dst_a: D3D11_BLEND|
         -> Result<ID3D11BlendState> {
            let mut desc = D3D11_BLEND_DESC {
                IndependentBlendEnable: true.into(),
                ..Default::default()
            };
            desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: src_rgb,
                DestBlend: dst_rgb,
                BlendOp: op_rgb,
                SrcBlendAlpha: src_a,
                DestBlendAlpha: dst_a,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            desc.RenderTarget[1] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut state = None;
            unsafe {
                device.CreateBlendState(&desc, Some(&mut state))?;
            }
            Ok(state.unwrap())
        };
        let bs_vfx_additive = make_blend(
            D3D11_BLEND_ONE,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_screen = make_blend(
            D3D11_BLEND_ONE,
            D3D11_BLEND_INV_SRC_COLOR,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_subtract = make_blend(
            D3D11_BLEND_ONE,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_REV_SUBTRACT,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_multiply = make_blend(
            D3D11_BLEND_DEST_COLOR,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_vfx_alpha_pre9 = make_blend(
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_INV_SRC_ALPHA,
        )?;
        let bs_vfx_alpha = make_blend(
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_INV_SRC_ALPHA,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ONE,
            D3D11_BLEND_INV_SRC_ALPHA,
        )?;
        let native_apricot = NativeApricotShaders::load(device, assets, width, height)?;

        let mut avfx_cache: HashMap<String, CachedAvfxGpu> = HashMap::new();
        let mut model_draws: Vec<VfxModelDraw> = Vec::new();
        let mut quad_emitters: Vec<VfxQuadEmitter> = Vec::new();
        let mut emitter_count = 0usize;

        for (inst_idx, inst) in instances.iter().enumerate() {
            if !avfx_cache.contains_key(&inst.asset_path) {
                let bytes = assets.try_read_bytes(&inst.asset_path);
                let parsed = bytes.as_deref().map(parse_avfx).unwrap_or_default();
                let mut meshes = Vec::with_capacity(parsed.models.len());
                for mdl in &parsed.models {
                    meshes.push(upload_avfx_model(device, mdl)?);
                }
                avfx_cache.insert(inst.asset_path.clone(), CachedAvfxGpu { parsed, meshes });
            }
            let cached = &avfx_cache[&inst.asset_path];
            let p = &cached.parsed;
            let root_mat = Mat4::from_translation(Vec3::from(p.revised_pos))
                * Mat4::from_euler(EulerRot::YXZ, p.revised_rot[1], p.revised_rot[0], p.revised_rot[2])
                * Mat4::from_scale(Vec3::from(p.revised_scale));
            let eff_world = inst.world * root_mat;
            let eff_tint = [
                inst.tint[0] * p.revised_color[0],
                inst.tint[1] * p.revised_color[1],
                inst.tint[2] * p.revised_color[2],
                inst.tint[3],
            ];

            for (ei, desc) in cached.parsed.particles.iter().take(64).enumerate() {
                if desc.texture_path.is_empty() {
                    continue;
                }
                let tc1_srv = gpu.get_or_load_texture(device, assets, &desc.texture_path)?;
                let tc2_srv = match desc.tc2_texture_path.as_deref() {
                    Some(path) if !path.is_empty() => {
                        Some(gpu.get_or_load_texture(device, assets, path)?)
                    }
                    _ => None,
                };
                let td_srv = match desc.td_texture_path.as_deref() {
                    Some(path) if !path.is_empty() => {
                        Some(gpu.get_or_load_texture(device, assets, path)?)
                    }
                    _ => None,
                };
                let phase = (inst_idx as f32 * 0.73 + ei as f32 * 1.37) % std::f32::consts::TAU;
                let emit_mat = Mat4::from_translation(Vec3::from(desc.emit_offset))
                    * Mat4::from_euler(
                        EulerRot::YXZ,
                        desc.emit_rot[1],
                        desc.emit_rot[0],
                        desc.emit_rot[2],
                    )
                    * Mat4::from_scale(Vec3::from(desc.emit_scale));
                let emitter_world = eff_world * emit_mat;
                let world_origin = (emitter_world * Vec4::W).truncate();
                let axis_max_scale = emitter_world
                    .x_axis
                    .truncate()
                    .length()
                    .max(emitter_world.y_axis.truncate().length())
                    .max(emitter_world.z_axis.truncate().length())
                    .clamp(0.1, 8.0);

                if let AvfxParticleKind::Model { model_index } = desc.kind {
                    if let Some(Some(mesh)) = cached.meshes.get(model_index) {
                        let bound_radius = (axis_max_scale * mesh.local_radius * 2.5 + 1.5).max(1.5);
                        model_draws.push(VfxModelDraw {
                            inst_world: emitter_world,
                            world_origin,
                            bound_radius,
                            mesh: mesh.clone(),
                            tc1_srv,
                            tc2_srv,
                            td_srv,
                            desc: desc.clone(),
                            render_bucket: desc.render_bucket,
                            tint_rgba: eff_tint,
                            from_furniture: inst.from_furniture,
                            is_chandelier: inst.is_chandelier,
                            phase,
                        });
                        emitter_count += 1;
                    }
                    continue;
                }

                let inst_scale_x = emitter_world.x_axis.truncate().length().clamp(0.05, 4.0);
                let inst_scale_y = emitter_world.y_axis.truncate().length().clamp(0.05, 4.0);
                let world_pos = (emitter_world
                    * Vec4::new(desc.offset[0], desc.offset[1], desc.offset[2], 1.0))
                .truncate();
                let spawn_count = desc.count.max(desc.emit_count).clamp(1, 8);
                let bound_radius = (inst_scale_x.max(inst_scale_y) * 2.5 + 1.5).max(1.5);
                quad_emitters.push(VfxQuadEmitter {
                    inst_world: emitter_world,
                    world_pos,
                    bound_radius,
                    inst_scale_x,
                    inst_scale_y,
                    tc1_srv,
                    tc2_srv,
                    td_srv,
                    desc: desc.clone(),
                    render_bucket: desc.render_bucket,
                    tint_rgba: eff_tint,
                    count: spawn_count,
                    from_furniture: inst.from_furniture,
                    is_chandelier: inst.is_chandelier,
                    phase,
                });
                emitter_count += 1;
            }
        }

        // Draw alpha/multiply VFX first (sorted by DpOf ascending), then subtract/screen/additive glow VFX on top
        model_draws.sort_by(|a, b| {
            blend_sort_rank(a.desc.blend_kind)
                .cmp(&blend_sort_rank(b.desc.blend_kind))
                .then_with(|| a.desc.depth_offset.total_cmp(&b.desc.depth_offset))
        });
        quad_emitters.sort_by(|a, b| {
            blend_sort_rank(a.desc.blend_kind)
                .cmp(&blend_sort_rank(b.desc.blend_kind))
                .then_with(|| a.desc.depth_offset.total_cmp(&b.desc.depth_offset))
        });

        Ok(Self {
            vs,
            ps,
            layout,
            dynamic_vb,
            draw_id_vb,
            cb_frame,
            draw_buf: draw_buf.unwrap(),
            draw_srv: draw_srv.unwrap(),
            white_srv,
            flat_dist_srv,
            samplers,
            bs_vfx_additive,
            bs_vfx_screen,
            bs_vfx_subtract,
            bs_vfx_multiply,
            bs_vfx_alpha_pre9,
            bs_vfx_alpha,
            native_apricot,
            model_draws,
            quad_emitters,
            scratch_verts: Vec::with_capacity(512),
            draw_data_scratch: Vec::with_capacity(512),
            model_cmd_scratch: Vec::with_capacity(256),
            quad_cmd_scratch: Vec::with_capacity(256),
            emitter_count,
        })
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        self.native_apricot.resize(device, width, height)
    }

    pub fn dof_mask_rtv(&self) -> &ID3D11RenderTargetView {
        &self.native_apricot.dof_mask_rtv
    }

    pub fn has_bucket(&self, bucket: ApricotRenderBucket) -> bool {
        self.model_draws.iter().any(|m| m.render_bucket == bucket)
            || self.quad_emitters.iter().any(|q| q.render_bucket == bucket)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        ctx: &ID3D11DeviceContext,
        camera_pos: Vec3,
        inv_view: Mat4,
        vp_mat: Mat4,
        frustum: &Frustum,
        hiz: Option<&HiZOcclusion>,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        adapted_lum_srv: &ID3D11ShaderResourceView,
        hdr_scale: f32,
        tm_blend: f32,
        level_scale: f32,
        ds_read_only: &ID3D11DepthStencilState,
        rs_cull_none: &ID3D11RasterizerState,
        elapsed_sec: f32,
        show_furniture: bool,
        bucket_filter: Option<ApricotRenderBucket>,
    ) -> Result<usize> {
        if self.model_draws.is_empty() && self.quad_emitters.is_empty() {
            return Ok(0);
        }

        self.draw_data_scratch.clear();
        self.model_cmd_scratch.clear();
        self.quad_cmd_scratch.clear();
        self.scratch_verts.clear();

        // Phase 1: CPU gather, curve evaluation, frustum & conservative Hi-Z culling
        for (md_idx, md) in self.model_draws.iter().enumerate() {
            if self.draw_data_scratch.len() >= MAX_VFX_DRAWS {
                break;
            }
            if let Some(target_bucket) = bucket_filter
                && md.render_bucket != target_bucket
            {
                continue;
            }
            if (md.from_furniture && !show_furniture)
                || (md.is_chandelier && level_scale <= 0.001)
            {
                continue;
            }
            if (md.world_origin - camera_pos).length_squared() > 68.0 * 68.0 {
                continue;
            }
            if !frustum.intersects_sphere(md.world_origin, md.bound_radius) {
                continue;
            }
            if let Some(hz) = hiz {
                let r = Vec3::splat(md.bound_radius);
                if hz.is_aabb_occluded(md.world_origin - r, md.world_origin + r, camera_pos) {
                    continue;
                }
            }

            let (frame, life_fade) = eval_life_frame(&md.desc, elapsed_sec, md.phase);
            let mut tint_rgba = compute_tint_rgba(&md.desc, md.tint_rgba, frame, life_fade, true);
            if md.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }

            let px = md.desc.pos_curves[0].eval(frame, 0.0);
            let py = md.desc.pos_curves[1].eval(frame, 0.0);
            let pz = md.desc.pos_curves[2].eval(frame, 0.0);
            let rx = md.desc.rot_curves[0].eval(frame, 0.0);
            let ry = md.desc.rot_curves[1].eval(frame, 0.0);
            let rz = md.desc.rot_curves[2].eval(frame, 0.0);
            let sx = md.desc.scl_curves[0].eval(frame, 1.0).abs().clamp(0.02, 8.0);
            let sy = md.desc.scl_curves[1].eval(frame, 1.0).abs().clamp(0.02, 8.0);
            let sz = md.desc.scl_curves[2].eval(frame, 1.0).abs().clamp(0.02, 8.0);

            let local_mat = Mat4::from_translation(Vec3::new(px, py, pz))
                * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
                * Mat4::from_scale(Vec3::new(sx, sy, sz));
            let world_mat = md.inst_world * local_mat;

            let mut world_rows = [[0.0f32; 4]; 3];
            write_mat4_rows(&mut world_rows, 0, world_mat, 3);
            let fx = eval_fx_params(&md.desc, &md.tc2_srv, &md.td_srv, frame, true);
            let (fresnel_edge, fresnel_center, fresnel_ctrl) =
                eval_fresnel_params(&md.desc, frame, true);

            let draw_idx = self.draw_data_scratch.len() as u32;
            self.draw_data_scratch.push(VfxDrawData {
                world_rows,
                uv1_st: fx.uv1_st,
                uv2_st: fx.uv2_st,
                uvd_st: fx.uvd_st,
                tint_rgba,
                fx_params: fx.fx_params,
                uv_rot: fx.uv_rot,
                fresnel_edge,
                fresnel_center,
                fresnel_ctrl,
            });
            self.model_cmd_scratch.push(ModelDrawCmd { md_idx, draw_idx });
        }

        let cam_right = inv_view.x_axis.truncate().normalize_or(Vec3::X);
        let cam_up = inv_view
            .y_axis
            .truncate()
            .lerp(Vec3::Y, 0.35)
            .normalize_or(Vec3::Y);
        let mut id_world_rows = [[0.0f32; 4]; 3];
        write_mat4_rows(&mut id_world_rows, 0, Mat4::IDENTITY, 3);

        for (em_idx, em) in self.quad_emitters.iter().enumerate() {
            if self.draw_data_scratch.len() >= MAX_VFX_DRAWS {
                break;
            }
            if let Some(target_bucket) = bucket_filter
                && em.render_bucket != target_bucket
            {
                continue;
            }
            if (em.from_furniture && !show_furniture)
                || (em.is_chandelier && level_scale <= 0.001)
            {
                continue;
            }
            if (em.world_pos - camera_pos).length_squared() > 68.0 * 68.0 {
                continue;
            }
            if !frustum.intersects_sphere(em.world_pos, em.bound_radius) {
                continue;
            }
            if let Some(hz) = hiz {
                let r = Vec3::splat(em.bound_radius);
                if hz.is_aabb_occluded(em.world_pos - r, em.world_pos + r, camera_pos) {
                    continue;
                }
            }

            let (frame, life_fade) = eval_life_frame(&em.desc, elapsed_sec, em.phase);
            let mut tint_rgba = compute_tint_rgba(&em.desc, em.tint_rgba, frame, life_fade, false);
            if em.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let verts_needed = usize::from(em.count) * 6;
            if self.scratch_verts.len() + verts_needed > MAX_QUAD_VERTS {
                break;
            }

            let fx = eval_fx_params(&em.desc, &em.tc2_srv, &em.td_srv, frame, false);
            let (fresnel_edge, fresnel_center, fresnel_ctrl) =
                eval_fresnel_params(&em.desc, frame, false);

            let base_sx = (em.desc.scl_curves[0].eval(frame, em.desc.scale[0]).abs()
                * em.inst_scale_x)
                .clamp(0.04, 2.0);
            let base_sy = (em.desc.scl_curves[1].eval(frame, em.desc.scale[1]).abs()
                * em.inst_scale_y)
                .clamp(0.04, 2.0);

            let start_vert = self.scratch_verts.len() as u32;
            for sub_i in 0..em.count {
                let p = em.phase + f32::from(sub_i) * 1.91;
                let flicker = if em.count == 1 {
                    0.92 + 0.08 * (elapsed_sec * 6.5 + p).sin()
                } else {
                    let cycle = (elapsed_sec * 0.45 + p * 0.159).fract();
                    (cycle * std::f32::consts::PI).sin().max(0.25)
                };
                let drift = if em.count > 1 && em.desc.kind != AvfxParticleKind::Quad {
                    let cycle = (elapsed_sec * 0.45 + p * 0.159).fract();
                    Vec3::new(
                        (elapsed_sec * 2.1 + p).sin() * base_sx * 0.28,
                        (cycle - 0.25) * base_sy * 0.65,
                        (elapsed_sec * 1.7 + p).cos() * base_sx * 0.28,
                    )
                } else if em.count > 1 {
                    let spread = (f32::from(sub_i) / f32::from(em.count.max(2)) - 0.5) * 0.16;
                    em.inst_world.x_axis.truncate().normalize_or(Vec3::X) * spread
                } else {
                    Vec3::new(0.0, (elapsed_sec * 4.2 + p).sin() * base_sy * 0.03, 0.0)
                };
                let center = em.world_pos + drift;
                let (right, up) = match em.desc.kind {
                    AvfxParticleKind::Quad => {
                        let rx_e = em.desc.rot_curves[0].eval(frame, 0.0);
                        let ry_e = em.desc.rot_curves[1].eval(frame, 0.0);
                        let rz_e = em.desc.rot_curves[2].eval(frame, 0.0);
                        let q_mat =
                            em.inst_world * Mat4::from_euler(EulerRot::YXZ, ry_e, rx_e, rz_e);
                        let rx = q_mat.x_axis.truncate().normalize_or(Vec3::X);
                        let ry = q_mat.y_axis.truncate().normalize_or(Vec3::Y);
                        (rx, ry)
                    }
                    AvfxParticleKind::Windmill => {
                        let spin = em.desc.rot_curves[2].eval(frame, 0.0)
                            + em
                                .desc
                                .uv_sets
                                .first()
                                .map(|u| u.rot.eval(frame, 0.0))
                                .unwrap_or(0.0);
                        let (s, c) = spin.sin_cos();
                        (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
                    }
                    _ => (cam_right, cam_up),
                };

                let hx = right * (base_sx * 0.5 * (0.95 + 0.05 * flicker));
                let hy = up * (base_sy * 0.5 * flicker);

                let p0 = (center - hx - hy).to_array();
                let p1 = (center + hx - hy).to_array();
                let p2 = (center + hx + hy).to_array();
                let p3 = (center - hx + hy).to_array();
                let vcol = [flicker, flicker, flicker, flicker];

                let quad_n = [0.0, 0.0, 1.0];
                self.scratch_verts.extend_from_slice(&[
                    VfxVertex { pos: p0, normal: quad_n, uv1: [-0.5, 0.5], uv2: [-0.5, 0.5], color: vcol },
                    VfxVertex { pos: p1, normal: quad_n, uv1: [0.5, 0.5], uv2: [0.5, 0.5], color: vcol },
                    VfxVertex { pos: p2, normal: quad_n, uv1: [0.5, -0.5], uv2: [0.5, -0.5], color: vcol },
                    VfxVertex { pos: p0, normal: quad_n, uv1: [-0.5, 0.5], uv2: [-0.5, 0.5], color: vcol },
                    VfxVertex { pos: p2, normal: quad_n, uv1: [0.5, -0.5], uv2: [0.5, -0.5], color: vcol },
                    VfxVertex { pos: p3, normal: quad_n, uv1: [-0.5, -0.5], uv2: [-0.5, -0.5], color: vcol },
                ]);
            }

            let vert_count = self.scratch_verts.len() as u32 - start_vert;
            if vert_count == 0 {
                continue;
            }
            let draw_idx = self.draw_data_scratch.len() as u32;
            self.draw_data_scratch.push(VfxDrawData {
                world_rows: id_world_rows,
                uv1_st: fx.uv1_st,
                uv2_st: fx.uv2_st,
                uvd_st: fx.uvd_st,
                tint_rgba,
                fx_params: fx.fx_params,
                uv_rot: fx.uv_rot,
                fresnel_edge,
                fresnel_center,
                fresnel_ctrl,
            });
            self.quad_cmd_scratch.push(QuadDrawCmd {
                em_idx,
                draw_idx,
                start_vert,
                vert_count,
            });
        }

        if self.model_cmd_scratch.is_empty() && self.quad_cmd_scratch.is_empty() {
            return Ok(0);
        }

        // Phase 2: Upload frame CB + all draw structs + all quad vertices ONCE
        let mut vp_rows = [[0.0f32; 4]; 4];
        write_mat4_rows(&mut vp_rows, 0, vp_mat, 4);
        let frame_cb = VfxFrameCb {
            vp_rows,
            proj_params: [
                cam_near,
                cam_far,
                1.0 / width.max(1.0),
                1.0 / height.max(1.0),
            ],
            exposure_params: [hdr_scale, tm_blend, 0.0, 0.0],
            camera_pos: [camera_pos.x, camera_pos.y, camera_pos.z, 1.0],
        };
        upload_frame_cb(ctx, &self.cb_frame, &frame_cb)?;
        upload_slice(ctx, &self.draw_buf, &self.draw_data_scratch, MAX_VFX_DRAWS)?;
        upload_slice(ctx, &self.dynamic_vb, &self.scratch_verts, MAX_QUAD_VERTS)?;

        unsafe {
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.RSSetState(rs_cull_none);
            ctx.OMSetDepthStencilState(ds_read_only, 0);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_frame.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_frame.clone())]));
            ctx.VSSetShaderResources(4, Some(&[Some(self.draw_srv.clone())]));
            ctx.PSSetShaderResources(
                3,
                Some(&[
                    Some(depth_copy_srv.clone()),
                    Some(self.draw_srv.clone()),
                    Some(adapted_lum_srv.clone()),
                ]),
            );
            let id_stride = 4u32;
            let id_offset = 0u32;
            ctx.IASetVertexBuffers(
                1,
                1,
                Some(&Some(self.draw_id_vb.clone())),
                Some(&id_stride),
                Some(&id_offset),
            );
        }

        let alpha_bs = if matches!(
            bucket_filter,
            Some(
                ApricotRenderBucket::Pass6PostComposite
                    | ApricotRenderBucket::Pass7SkyLayer
                    | ApricotRenderBucket::Pass8PreWater
            )
        ) {
            &self.bs_vfx_alpha_pre9
        } else {
            &self.bs_vfx_alpha
        };

        let mut draws = 0usize;
        let mut cur_blend: Option<AvfxBlendMode> = None;
        let mut cur_vb0_ptr = 0usize;
        let mut cur_t0 = 0usize;
        let mut cur_t1 = 0usize;
        let mut cur_t2 = 0usize;
        let mut cur_samps: Option<[(u8, u8); 3]> = None;

        // 1. Embedded 3D AVFX Modl draws
        for &cmd in &self.model_cmd_scratch {
            let md = &self.model_draws[cmd.md_idx];
            let t2_srv = md.tc2_srv.as_ref().unwrap_or(&self.white_srv);
            let td_srv = md.td_srv.as_ref().unwrap_or(&self.flat_dist_srv);
            unsafe {
                if cur_blend != Some(md.desc.blend_kind) {
                    let bs = match md.desc.blend_kind {
                        AvfxBlendMode::Alpha => alpha_bs,
                        AvfxBlendMode::Additive => &self.bs_vfx_additive,
                        AvfxBlendMode::Subtract => &self.bs_vfx_subtract,
                        AvfxBlendMode::Screen => &self.bs_vfx_screen,
                        AvfxBlendMode::Multiply => &self.bs_vfx_multiply,
                    };
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                    cur_blend = Some(md.desc.blend_kind);
                }
                let vb_ptr = md.mesh.vb.as_raw() as usize;
                if cur_vb0_ptr != vb_ptr {
                    let stride = size_of::<VfxVertex>() as u32;
                    let offset = 0u32;
                    ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(md.mesh.vb.clone())),
                        Some(&stride),
                        Some(&offset),
                    );
                    ctx.IASetIndexBuffer(&md.mesh.ib, DXGI_FORMAT_R16_UINT, 0);
                    cur_vb0_ptr = vb_ptr;
                }
                let t0_ptr = md.tc1_srv.as_raw() as usize;
                let t1_ptr = t2_srv.as_raw() as usize;
                let t2_ptr = td_srv.as_raw() as usize;
                if cur_t0 != t0_ptr || cur_t1 != t1_ptr || cur_t2 != t2_ptr {
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[
                            Some(md.tc1_srv.clone()),
                            Some(t2_srv.clone()),
                            Some(td_srv.clone()),
                        ]),
                    );
                    cur_t0 = t0_ptr;
                    cur_t1 = t1_ptr;
                    cur_t2 = t2_ptr;
                }
                bind_vfx_samplers_cached(ctx, &self.samplers, &md.desc, &mut cur_samps);
                ctx.DrawIndexedInstanced(md.mesh.index_count, 1, 0, 0, cmd.draw_idx);
            }
            draws += 1;
        }

        // 2. Animated billboard / windmill / quad emitters (single dynamic VB bound once)
        if !self.quad_cmd_scratch.is_empty() {
            unsafe {
                let stride = size_of::<VfxVertex>() as u32;
                let offset = 0u32;
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.dynamic_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
            }
            for &cmd in &self.quad_cmd_scratch {
                let em = &self.quad_emitters[cmd.em_idx];
                let t2_srv = em.tc2_srv.as_ref().unwrap_or(&self.white_srv);
                let td_srv = em.td_srv.as_ref().unwrap_or(&self.flat_dist_srv);
                unsafe {
                    if cur_blend != Some(em.desc.blend_kind) {
                        let bs = match em.desc.blend_kind {
                            AvfxBlendMode::Alpha => alpha_bs,
                            AvfxBlendMode::Additive => &self.bs_vfx_additive,
                            AvfxBlendMode::Subtract => &self.bs_vfx_subtract,
                            AvfxBlendMode::Screen => &self.bs_vfx_screen,
                            AvfxBlendMode::Multiply => &self.bs_vfx_multiply,
                        };
                        ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                        cur_blend = Some(em.desc.blend_kind);
                    }
                    let t0_ptr = em.tc1_srv.as_raw() as usize;
                    let t1_ptr = t2_srv.as_raw() as usize;
                    let t2_ptr = td_srv.as_raw() as usize;
                    if cur_t0 != t0_ptr || cur_t1 != t1_ptr || cur_t2 != t2_ptr {
                        ctx.PSSetShaderResources(
                            0,
                            Some(&[
                                Some(em.tc1_srv.clone()),
                                Some(t2_srv.clone()),
                                Some(td_srv.clone()),
                            ]),
                        );
                        cur_t0 = t0_ptr;
                        cur_t1 = t1_ptr;
                        cur_t2 = t2_ptr;
                    }
                    bind_vfx_samplers_cached(ctx, &self.samplers, &em.desc, &mut cur_samps);
                    ctx.DrawInstanced(cmd.vert_count, 1, cmd.start_vert, cmd.draw_idx);
                }
                draws += 1;
            }
        }

        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 6] = Default::default();
            let empty_vs: [Option<ID3D11ShaderResourceView>; 1] = [None];
            ctx.PSSetShaderResources(0, Some(&empty_ps));
            ctx.VSSetShaderResources(4, Some(&empty_vs));
        }

        Ok(draws)
    }
}

fn eval_life_frame(desc: &AvfxParticleDesc, elapsed_sec: f32, phase: f32) -> (f32, f32) {
    let life = desc.emit_override_life.unwrap_or(desc.life_frames);
    if life > 1.0 {
        let raw_frames = elapsed_sec * 30.0 + phase * 30.0;
        let local = raw_frames.rem_euclid(life);
        let frac = (local / life).clamp(0.0, 1.0);
        let fade = (frac * std::f32::consts::PI).sin().max(0.25);
        (local, fade)
    } else {
        let raw = elapsed_sec * 30.0 + phase * 30.0 + 120.0;
        if desc.loop_end_frames > 1.0 {
            (raw.rem_euclid(desc.loop_end_frames), 1.0)
        } else {
            (raw, 1.0)
        }
    }
}

fn eval_uv_set(uv_sets: &[AvfxUvSet], idx: usize, frame: f32) -> [f32; 4] {
    let Some(uv) = uv_sets.get(idx) else {
        return [1.0, 1.0, 0.0, 0.0];
    };
    let sx = uv.scale_x.eval(frame, 1.0);
    let sy = uv.scale_y.eval(frame, 1.0);
    let ox = uv.scroll_x.eval(frame, 0.0);
    let oy = uv.scroll_y.eval(frame, 0.0);
    [sx, sy, ox, oy]
}

fn compute_tint_rgba(
    desc: &AvfxParticleDesc,
    inst_tint: [f32; 4],
    frame: f32,
    life_fade: f32,
    is_model: bool,
) -> [f32; 4] {
    let c = desc.col_rgb.eval(frame, desc.color);
    let a_curve = desc.col_a.eval(frame, 1.0).clamp(0.0, 1.0);
    let scla = desc.col_scla.eval(frame, 1.0).clamp(0.1, 4.0);
    let bri = desc.bri_curve.eval(frame, desc.brightness).clamp(0.1, 12.0);
    let effective_bri = (bri * scla.sqrt()).clamp(0.1, 12.0);
    let (bri_scale, rgb_max) = match (is_model, desc.additive) {
        (true, true) => ((effective_bri * 0.72).clamp(0.35, 5.5), 6.0),
        (true, false) => ((effective_bri * 0.90).clamp(0.45, 2.2), 3.0),
        (false, true) => ((effective_bri * 0.55).clamp(0.20, 4.2), 5.0),
        (false, false) => ((effective_bri * 0.65).clamp(0.25, 1.5), 2.5),
    };
    let alpha = (inst_tint[3] * a_curve * life_fade).clamp(0.0, 1.0);
    [
        (c[0].max(0.0) * inst_tint[0] * bri_scale).min(rgb_max),
        (c[1].max(0.0) * inst_tint[1] * bri_scale).min(rgb_max),
        (c[2].max(0.0) * inst_tint[2] * bri_scale).min(rgb_max),
        alpha,
    ]
}

fn blend_sort_rank(kind: AvfxBlendMode) -> u8 {
    match kind {
        AvfxBlendMode::Alpha => 0,
        AvfxBlendMode::Multiply => 1,
        AvfxBlendMode::Subtract => 2,
        AvfxBlendMode::Screen => 3,
        AvfxBlendMode::Additive => 4,
    }
}

fn eval_uv_rot(uv_sets: &[AvfxUvSet], idx: usize, frame: f32) -> (f32, f32) {
    let Some(uv) = uv_sets.get(idx) else {
        return (1.0, 0.0);
    };
    let (s, c) = uv.rot.eval(frame, 0.0).sin_cos();
    (c, s)
}

fn eval_fresnel_params(
    desc: &AvfxParticleDesc,
    frame: f32,
    is_model: bool,
) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let blend_enc = match desc.blend_kind {
        AvfxBlendMode::Alpha => 0.0,
        AvfxBlendMode::Additive | AvfxBlendMode::Subtract => 1.0,
        AvfxBlendMode::Screen => 2.0,
        AvfxBlendMode::Multiply => 3.0,
    };
    if is_model && desc.fresnel.fresnel_type != 0 {
        let exp = desc.fresnel.exp_curve.eval(frame, 1.0).clamp(0.05, 16.0);
        let c_b = desc.fresnel.col_begin_rgb.eval(frame, [1.0, 1.0, 1.0]);
        let a_b = desc.fresnel.col_begin_a.eval(frame, 1.0).clamp(0.0, 1.0);
        let c_e = desc.fresnel.col_end_rgb.eval(frame, [1.0, 1.0, 1.0]);
        let a_e = desc.fresnel.col_end_a.eval(frame, 1.0).clamp(0.0, 1.0);
        (
            [c_e[0].max(0.0), c_e[1].max(0.0), c_e[2].max(0.0), a_e],
            [c_b[0].max(0.0), c_b[1].max(0.0), c_b[2].max(0.0), a_b],
            [exp, 1.0, blend_enc, 0.0],
        )
    } else {
        ([1.0; 4], [1.0; 4], [1.0, 0.0, blend_enc, 0.0])
    }
}

struct FxParamsEval {
    uv1_st: [f32; 4],
    uv2_st: [f32; 4],
    uvd_st: [f32; 4],
    uv_rot: [f32; 4],
    fx_params: [f32; 4],
}

fn eval_fx_params(
    desc: &AvfxParticleDesc,
    tc2_srv: &Option<ID3D11ShaderResourceView>,
    td_srv: &Option<ID3D11ShaderResourceView>,
    frame: f32,
    is_model: bool,
) -> FxParamsEval {
    let uv1_st = eval_uv_set(&desc.uv_sets, desc.tc1.uv_set, frame);
    let uv2_st = eval_uv_set(&desc.uv_sets, desc.tc2.uv_set, frame);
    let uvd_st = eval_uv_set(&desc.uv_sets, desc.td.uv_set, frame);
    let (cos1, sin1) = eval_uv_rot(&desc.uv_sets, desc.tc1.uv_set, frame);
    let (cos2, sin2) = eval_uv_rot(&desc.uv_sets, desc.tc2.uv_set, frame);

    let tc2_mode = if desc.tc2.enabled && tc2_srv.is_some() {
        if desc.tc2.color_op == 2 {
            2.0
        } else if desc.tc2.color_op != 0 {
            1.0
        } else {
            3.0
        }
    } else {
        0.0
    };
    let dist_power = if desc.td.enabled && td_srv.is_some() {
        (desc.td.power.eval(frame, 0.08).abs() * 0.18).clamp(0.0, 0.35)
    } else {
        0.0
    };
    let mut dist_flags = 0u32;
    if desc.td.affect_t1 {
        dist_flags |= 1;
    }
    if desc.td.affect_t2 {
        dist_flags |= 2;
    }
    if desc.additive {
        dist_flags |= 4;
    }
    if is_model {
        dist_flags |= 8;
    }
    let mut c2a_flags = 0u32;
    if desc.tc1.color_to_alpha {
        c2a_flags |= 16;
    } else if desc.additive && desc.tc1.alpha_op == 0 {
        c2a_flags |= 1;
    }
    if desc.tc2.color_to_alpha {
        c2a_flags |= 2;
    }
    if desc.tc2.enabled && desc.tc2.alpha_op == 0 {
        c2a_flags |= 4;
    }
    if desc.tc1.color_op == 0 {
        c2a_flags |= 8;
    }
    FxParamsEval {
        uv1_st,
        uv2_st,
        uvd_st,
        uv_rot: [cos1, sin1, cos2, sin2],
        fx_params: [tc2_mode, dist_power, dist_flags as f32, c2a_flags as f32],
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
    Ok(Some(VfxGpuMesh {
        vb,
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
        unsafe {
            device.CreateSamplerState(&desc, Some(&mut out))?;
        }
        out.ok_or_else(|| anyhow!("Failed creating VFX sampler state"))
    };
    Ok([
        [make(MODES[0], MODES[0])?, make(MODES[0], MODES[1])?, make(MODES[0], MODES[2])?],
        [make(MODES[1], MODES[0])?, make(MODES[1], MODES[1])?, make(MODES[1], MODES[2])?],
        [make(MODES[2], MODES[0])?, make(MODES[2], MODES[1])?, make(MODES[2], MODES[2])?],
    ])
}

unsafe fn bind_vfx_samplers_cached(
    ctx: &ID3D11DeviceContext,
    samplers: &[[ID3D11SamplerState; 3]; 3],
    desc: &AvfxParticleDesc,
    cache: &mut Option<[(u8, u8); 3]>,
) {
    let key = [
        (desc.tc1.wrap_u.min(2), desc.tc1.wrap_v.min(2)),
        (desc.tc2.wrap_u.min(2), desc.tc2.wrap_v.min(2)),
        (desc.td.wrap_u.min(2), desc.td.wrap_v.min(2)),
    ];
    if *cache == Some(key) {
        return;
    }
    let s0 = &samplers[usize::from(key[0].0)][usize::from(key[0].1)];
    let s1 = &samplers[usize::from(key[1].0)][usize::from(key[1].1)];
    let s2 = &samplers[usize::from(key[2].0)][usize::from(key[2].1)];
    unsafe {
        ctx.PSSetSamplers(0, Some(&[Some(s0.clone()), Some(s1.clone()), Some(s2.clone())]));
    }
    *cache = Some(key);
}
