mod shader;

use std::collections::HashMap;
use std::mem::size_of;

use anyhow::{Result, anyhow};
use bytemuck::cast_slice;
use glam::{EulerRot, Mat4, Vec3, Vec4};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_MIRROR,
    D3D11_TEXTURE_ADDRESS_MODE, D3D11_TEXTURE_ADDRESS_WRAP, D3D11_USAGE_DYNAMIC, ID3D11BlendState,
    ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32_FLOAT,
    DXGI_FORMAT_R32G32B32A32_FLOAT,
};
use windows::core::s;

use crate::assets::GameAssets;
use crate::assets::avfx::{
    AvfxModel, AvfxParticleDesc, AvfxParticleKind, AvfxUvSet, ParsedAvfx, parse_avfx,
};
use crate::renderer::camera::write_mat4_rows;
use crate::renderer::gpu_cache::{GpuCache, create_1x1_bgra_srv, create_immutable_buffer};
use crate::renderer::shaders::compile_hlsl;
use crate::scene::VfxInstance;

use shader::{MAX_QUAD_VERTS, VFX_HLSL, VfxDrawCb, VfxVertex, upload_cb, upload_verts};

#[derive(Clone)]
struct VfxGpuMesh {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    index_count: u32,
}

struct VfxModelDraw {
    inst_world: Mat4,
    world_origin: Vec3,
    mesh: VfxGpuMesh,
    tc1_srv: ID3D11ShaderResourceView,
    tc2_srv: Option<ID3D11ShaderResourceView>,
    td_srv: Option<ID3D11ShaderResourceView>,
    desc: AvfxParticleDesc,
    tint_rgba: [f32; 4],
    from_furniture: bool,
    phase: f32,
}

struct VfxQuadEmitter {
    inst_world: Mat4,
    world_pos: Vec3,
    inst_scale_x: f32,
    inst_scale_y: f32,
    tc1_srv: ID3D11ShaderResourceView,
    tc2_srv: Option<ID3D11ShaderResourceView>,
    td_srv: Option<ID3D11ShaderResourceView>,
    desc: AvfxParticleDesc,
    tint_rgba: [f32; 4],
    count: u8,
    from_furniture: bool,
    phase: f32,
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
    cb_draw: ID3D11Buffer,
    white_srv: ID3D11ShaderResourceView,
    flat_dist_srv: ID3D11ShaderResourceView,
    samplers: [[ID3D11SamplerState; 3]; 3],
    model_draws: Vec<VfxModelDraw>,
    quad_emitters: Vec<VfxQuadEmitter>,
    scratch_verts: Vec<VfxVertex>,
    pub emitter_count: usize,
}

impl VfxRenderer {
    pub fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut GpuCache,
        instances: &[VfxInstance],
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
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 12,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD"),
                SemanticIndex: 1,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 20,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("COLOR"),
                SemanticIndex: 0,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                InputSlot: 0,
                AlignedByteOffset: 28,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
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

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<VfxDrawCb>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb_draw = None;
        unsafe {
            device.CreateBuffer(&cb_desc, None, Some(&mut cb_draw))?;
        }
        let cb_draw = cb_draw.ok_or_else(|| anyhow!("Failed creating VFX CB"))?;

        let white_srv = create_1x1_bgra_srv(device, [255, 255, 255, 255])?;
        let flat_dist_srv = create_1x1_bgra_srv(device, [128, 128, 128, 255])?;
        let samplers = build_vfx_samplers(device)?;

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

                if let AvfxParticleKind::Model { model_index } = desc.kind {
                    if let Some(Some(mesh)) = cached.meshes.get(model_index) {
                        model_draws.push(VfxModelDraw {
                            inst_world: emitter_world,
                            world_origin,
                            mesh: mesh.clone(),
                            tc1_srv,
                            tc2_srv,
                            td_srv,
                            desc: desc.clone(),
                            tint_rgba: eff_tint,
                            from_furniture: inst.from_furniture,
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
                quad_emitters.push(VfxQuadEmitter {
                    inst_world: emitter_world,
                    world_pos,
                    inst_scale_x,
                    inst_scale_y,
                    tc1_srv,
                    tc2_srv,
                    td_srv,
                    desc: desc.clone(),
                    tint_rgba: eff_tint,
                    count: spawn_count,
                    from_furniture: inst.from_furniture,
                    phase,
                });
                emitter_count += 1;
            }
        }

        // Draw alpha-blended VFX first, additive glow VFX on top
        model_draws.sort_by_key(|d| d.desc.additive);
        quad_emitters.sort_by_key(|e| e.desc.additive);

        Ok(Self {
            vs,
            ps,
            layout,
            dynamic_vb,
            cb_draw,
            white_srv,
            flat_dist_srv,
            samplers,
            model_draws,
            quad_emitters,
            scratch_verts: Vec::with_capacity(64),
            emitter_count,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        ctx: &ID3D11DeviceContext,
        camera_pos: Vec3,
        inv_view: Mat4,
        vp_mat: Mat4,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        ds_read_only: &ID3D11DepthStencilState,
        rs_cull_none: &ID3D11RasterizerState,
        bs_additive: &ID3D11BlendState,
        bs_alpha: &ID3D11BlendState,
        elapsed_sec: f32,
        show_furniture: bool,
    ) -> Result<()> {
        if self.model_draws.is_empty() && self.quad_emitters.is_empty() {
            return Ok(());
        }

        let proj_params = [
            cam_near,
            cam_far,
            1.0 / width.max(1.0),
            1.0 / height.max(1.0),
        ];
        let mut vp_rows = [[0.0f32; 4]; 4];
        write_mat4_rows(&mut vp_rows, 0, vp_mat, 4);

        unsafe {
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.RSSetState(rs_cull_none);
            ctx.OMSetDepthStencilState(ds_read_only, 0);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
        }

        let mut cur_add: Option<bool> = None;

        // 1. Embedded 3D AVFX Modl draws (waterfalls, flame ribbons, holograms, water rings)
        for md in &self.model_draws {
            if md.from_furniture && !show_furniture {
                continue;
            }
            if (md.world_origin - camera_pos).length_squared() > 68.0 * 68.0 {
                continue;
            }
            let (frame, life_fade) = eval_life_frame(&md.desc, elapsed_sec, md.phase);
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

            let tint_rgba = compute_tint_rgba(&md.desc, md.tint_rgba, frame, life_fade, true);
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let (uv1_st, uv2_st, uvd_st, fx_params) =
                eval_fx_params(&md.desc, &md.tc2_srv, &md.td_srv, frame, true);

            let cb = VfxDrawCb {
                world_rows,
                vp_rows,
                uv1_st,
                uv2_st,
                uvd_st,
                tint_rgba,
                fx_params,
                proj_params,
            };
            upload_cb(ctx, &self.cb_draw, &cb)?;

            let t2_srv = md.tc2_srv.as_ref().unwrap_or(&self.white_srv);
            let td_srv = md.td_srv.as_ref().unwrap_or(&self.flat_dist_srv);
            unsafe {
                if cur_add != Some(md.desc.additive) {
                    let bs = if md.desc.additive { bs_additive } else { bs_alpha };
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                    cur_add = Some(md.desc.additive);
                }
                let stride = size_of::<VfxVertex>() as u32;
                let offset = 0u32;
                ctx.IASetVertexBuffers(0, 1, Some(&Some(md.mesh.vb.clone())), Some(&stride), Some(&offset));
                ctx.IASetIndexBuffer(&md.mesh.ib, DXGI_FORMAT_R16_UINT, 0);
                ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_draw.clone())]));
                ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_draw.clone())]));
                ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(md.tc1_srv.clone()),
                        Some(t2_srv.clone()),
                        Some(td_srv.clone()),
                        Some(depth_copy_srv.clone()),
                    ]),
                );
                bind_vfx_samplers(ctx, &self.samplers, &md.desc);
                ctx.DrawIndexed(md.mesh.index_count, 0, 0);
            }
        }

        // 2. Animated billboard / windmill / quad emitters
        let cam_right = inv_view.x_axis.truncate().normalize_or(Vec3::X);
        let cam_up = inv_view
            .y_axis
            .truncate()
            .lerp(Vec3::Y, 0.35)
            .normalize_or(Vec3::Y);
        let mut id_world_rows = [[0.0f32; 4]; 3];
        write_mat4_rows(&mut id_world_rows, 0, Mat4::IDENTITY, 3);

        for em in &self.quad_emitters {
            if em.from_furniture && !show_furniture {
                continue;
            }
            if (em.world_pos - camera_pos).length_squared() > 68.0 * 68.0 {
                continue;
            }

            let (frame, life_fade) = eval_life_frame(&em.desc, elapsed_sec, em.phase);
            let tint_rgba = compute_tint_rgba(&em.desc, em.tint_rgba, frame, life_fade, false);
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let (uv1_st, uv2_st, uvd_st, fx_params) =
                eval_fx_params(&em.desc, &em.tc2_srv, &em.td_srv, frame, false);

            self.scratch_verts.clear();
            let base_sx = (em.desc.scl_curves[0].eval(frame, em.desc.scale[0]).abs()
                * em.inst_scale_x)
                .clamp(0.04, 2.0);
            let base_sy = (em.desc.scl_curves[1].eval(frame, em.desc.scale[1]).abs()
                * em.inst_scale_y)
                .clamp(0.04, 2.0);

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
                        let q_mat = em.inst_world * Mat4::from_euler(EulerRot::YXZ, ry_e, rx_e, rz_e);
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

                self.scratch_verts.extend_from_slice(&[
                    VfxVertex { pos: p0, uv1: [-0.5, 0.5], uv2: [-0.5, 0.5], color: vcol },
                    VfxVertex { pos: p1, uv1: [0.5, 0.5], uv2: [0.5, 0.5], color: vcol },
                    VfxVertex { pos: p2, uv1: [0.5, -0.5], uv2: [0.5, -0.5], color: vcol },
                    VfxVertex { pos: p0, uv1: [-0.5, 0.5], uv2: [-0.5, 0.5], color: vcol },
                    VfxVertex { pos: p2, uv1: [0.5, -0.5], uv2: [0.5, -0.5], color: vcol },
                    VfxVertex { pos: p3, uv1: [-0.5, -0.5], uv2: [-0.5, -0.5], color: vcol },
                ]);
            }

            if self.scratch_verts.is_empty() {
                continue;
            }

            let cb = VfxDrawCb {
                world_rows: id_world_rows,
                vp_rows,
                uv1_st,
                uv2_st,
                uvd_st,
                tint_rgba,
                fx_params,
                proj_params,
            };
            upload_cb(ctx, &self.cb_draw, &cb)?;
            upload_verts(ctx, &self.dynamic_vb, &self.scratch_verts)?;

            let t2_srv = em.tc2_srv.as_ref().unwrap_or(&self.white_srv);
            let td_srv = em.td_srv.as_ref().unwrap_or(&self.flat_dist_srv);
            unsafe {
                if cur_add != Some(em.desc.additive) {
                    let bs = if em.desc.additive { bs_additive } else { bs_alpha };
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                    cur_add = Some(em.desc.additive);
                }
                let stride = size_of::<VfxVertex>() as u32;
                let offset = 0u32;
                ctx.IASetVertexBuffers(0, 1, Some(&Some(self.dynamic_vb.clone())), Some(&stride), Some(&offset));
                ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_draw.clone())]));
                ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_draw.clone())]));
                ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(em.tc1_srv.clone()),
                        Some(t2_srv.clone()),
                        Some(td_srv.clone()),
                        Some(depth_copy_srv.clone()),
                    ]),
                );
                bind_vfx_samplers(ctx, &self.samplers, &em.desc);
                ctx.Draw(self.scratch_verts.len() as u32, 0);
            }
        }

        unsafe {
            let empty: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty));
        }

        Ok(())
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

fn eval_fx_params(
    desc: &AvfxParticleDesc,
    tc2_srv: &Option<ID3D11ShaderResourceView>,
    td_srv: &Option<ID3D11ShaderResourceView>,
    frame: f32,
    is_model: bool,
) -> ([f32; 4], [f32; 4], [f32; 4], [f32; 4]) {
    let uv1_st = eval_uv_set(&desc.uv_sets, desc.tc1.uv_set, frame);
    let uv2_st = eval_uv_set(&desc.uv_sets, desc.tc2.uv_set, frame);
    let uvd_st = eval_uv_set(&desc.uv_sets, desc.td.uv_set, frame);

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
    if desc.tc1.color_to_alpha || (desc.additive && desc.tc1.alpha_op == 0) {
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
    (
        uv1_st,
        uv2_st,
        uvd_st,
        [tc2_mode, dist_power, dist_flags as f32, c2a_flags as f32],
    )
}

fn upload_avfx_model(device: &ID3D11Device, mdl: &AvfxModel) -> Result<Option<VfxGpuMesh>> {
    if mdl.vertices.is_empty() || mdl.indices.is_empty() {
        return Ok(None);
    }
    let mut verts = Vec::with_capacity(mdl.vertices.len());
    for v in &mdl.vertices {
        verts.push(VfxVertex {
            pos: v.pos,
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

unsafe fn bind_vfx_samplers(
    ctx: &ID3D11DeviceContext,
    samplers: &[[ID3D11SamplerState; 3]; 3],
    desc: &AvfxParticleDesc,
) {
    let s0 = &samplers[usize::from(desc.tc1.wrap_u.min(2))][usize::from(desc.tc1.wrap_v.min(2))];
    let s1 = &samplers[usize::from(desc.tc2.wrap_u.min(2))][usize::from(desc.tc2.wrap_v.min(2))];
    let s2 = &samplers[usize::from(desc.td.wrap_u.min(2))][usize::from(desc.td.wrap_v.min(2))];
    unsafe {
        ctx.PSSetSamplers(0, Some(&[Some(s0.clone()), Some(s1.clone()), Some(s2.clone())]));
    }
}
