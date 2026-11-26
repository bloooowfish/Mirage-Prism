use std::collections::HashMap;

use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CULL_NONE, D3D11_FILL_SOLID, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;

use crate::assets::GameAssets;
use crate::assets::light_clip::LightClipTable;
use crate::assets::mdl::MeshCategory;
use crate::db::FurnitureObjectData;
use crate::editor::delta::ObjectBuildSpec;
use crate::renderer::d3d_helpers::{
    create_dynamic_cb, create_rasterizer_state, update_dynamic_buffer,
};
use crate::renderer::editor_overlay::{GhostPreviewSpec, GhostVisualStatus};
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::shaders::{ShaderCache, compile_hlsl};
use crate::scene::ids::{ObjectId, SceneOwner, ZoneScope};
use crate::scene::{MdlQuickMeta, Scene};

const GHOST_CACHE_LIMIT: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GhostCbData {
    world: [f32; 16],
    view_proj: [f32; 16],
    camera_pos: [f32; 4],
    color: [f32; 4],
}

#[derive(Clone, Debug)]
struct GhostModelPart {
    mdl_path: String,
    local_world: Mat4,
}

pub(crate) struct GhostMeshDraw<'a> {
    pub(crate) vb: &'a ID3D11Buffer,
    pub(crate) ib: &'a ID3D11Buffer,
    pub(crate) layout: &'a ID3D11InputLayout,
    pub(crate) vb_strides: [u32; 3],
    pub(crate) vb_offsets: [u32; 3],
    pub(crate) start_index: u32,
    pub(crate) index_count: u32,
    pub(crate) world: Mat4,
}

pub(crate) struct GhostResolveCtx<'a> {
    pub(crate) device: &'a ID3D11Device,
    pub(crate) ctx: &'a ID3D11DeviceContext,
    pub(crate) assets: &'a mut GameAssets,
    pub(crate) gpu: &'a mut GpuCache,
    pub(crate) shaders: &'a mut ShaderCache,
    pub(crate) light_clips: &'a LightClipTable,
    pub(crate) mdl_meta_cache: &'a mut HashMap<String, MdlQuickMeta>,
}

pub(crate) struct GhostPass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb_param: ID3D11Buffer,
    pub(crate) rs_bias_none: ID3D11RasterizerState,
    resolved_cache: HashMap<(ZoneScope, u16), Vec<GhostModelPart>>,
}

pub(crate) fn status_color(status: GhostVisualStatus) -> [f32; 4] {
    match status {
        GhostVisualStatus::Valid => [0.22, 0.88, 1.0, 0.72],
        GhostVisualStatus::OverLimit => [1.0, 0.70, 0.16, 0.76],
        GhostVisualStatus::Invalid => [1.0, 0.25, 0.22, 0.82],
    }
}

impl GhostPass {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let vs_bc = compile_hlsl(GHOST_HLSL, "VSMain", "vs_5_0")?;
        let ps_bc = compile_hlsl(GHOST_HLSL, "PSMain", "ps_5_0")?;

        let mut vs = None;
        let mut ps = None;
        // SAFETY: Compiled DXBC bytecodes and output COM slots remain live during shader creation.
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
        }
        let cb_param = create_dynamic_cb(device, std::mem::size_of::<GhostCbData>() as u32)?;
        let rs_bias_none = create_rasterizer_state(
            device,
            D3D11_FILL_SOLID,
            D3D11_CULL_NONE,
            true,
            false,
            24,
            0.002,
            1.0,
        )?;

        Ok(Self {
            vs: vs.ok_or_else(|| anyhow!("CreateVertexShader (overlay ghost) returned null"))?,
            ps: ps.ok_or_else(|| anyhow!("CreatePixelShader (overlay ghost) returned null"))?,
            cb_param,
            rs_bias_none,
            resolved_cache: HashMap::new(),
        })
    }

    fn ensure_parts_cached(
        &mut self,
        assets: &mut GameAssets,
        light_clips: &LightClipTable,
        mdl_meta_cache: &mut HashMap<String, MdlQuickMeta>,
        scope: ZoneScope,
        catalog_id: u16,
    ) {
        let key = (scope, catalog_id);
        if self.resolved_cache.contains_key(&key) {
            return;
        }
        if self.resolved_cache.len() >= GHOST_CACHE_LIMIT {
            self.resolved_cache.clear();
        }
        let spec = ObjectBuildSpec {
            id: ObjectId::new(1).expect("ghost synthetic id is non-zero"),
            scope,
            catalog_id,
            world: Mat4::IDENTITY,
            stain: 0,
            material_item_key: 0,
            object_data: FurnitureObjectData::default(),
            sgb_state: 0,
            hidden: false,
            vfx_disabled: false,
        };
        let parts = Scene::build_single_object(
            assets,
            light_clips,
            mdl_meta_cache,
            SceneOwner::Shell,
            &spec,
        )
        .map(|built| {
            built
                .draw_items
                .into_iter()
                .filter(|item| item.base_visible && !item.mdl_path.is_empty())
                .map(|item| GhostModelPart {
                    mdl_path: item.mdl_path,
                    local_world: item.world,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
        self.resolved_cache.insert(key, parts);
    }

    pub(crate) fn render_live_batch(
        &mut self,
        io: &mut GhostResolveCtx<'_>,
        vp: Mat4,
        camera_pos: Vec3,
        specs: &[GhostPreviewSpec],
    ) -> Result<()> {
        self.render_live_batch_tinted(io, vp, camera_pos, specs, None)
    }

    pub(crate) fn render_live_batch_tinted(
        &mut self,
        io: &mut GhostResolveCtx<'_>,
        vp: Mat4,
        camera_pos: Vec3,
        specs: &[GhostPreviewSpec],
        color_override: Option<[f32; 4]>,
    ) -> Result<()> {
        if specs.is_empty() {
            return Ok(());
        }
        for spec in specs {
            self.ensure_parts_cached(
                io.assets,
                io.light_clips,
                io.mdl_meta_cache,
                spec.scope,
                spec.catalog_id,
            );
        }

        let mut pipeline_bound = false;
        for spec in specs {
            let Some(parts) = self
                .resolved_cache
                .get(&(spec.scope, spec.catalog_id))
                .filter(|p| !p.is_empty())
            else {
                continue;
            };
            if !pipeline_bound {
                self.bind_pipeline(io.ctx);
                pipeline_bound = true;
            }
            let color = color_override.unwrap_or_else(|| status_color(spec.status));
            for part in parts {
                let Ok(model) = io
                    .gpu
                    .get_or_load_model(io.device, io.assets, &part.mdl_path)
                else {
                    continue;
                };
                let world = spec.world * part.local_world;
                for mesh in &model.meshes {
                    if mesh.index_count == 0 || mesh.category == MeshCategory::LightShaft {
                        continue;
                    }
                    let Ok(layout) = io
                        .shaders
                        .get_or_create_shadow_input_layout(io.device, &mesh.elements)
                    else {
                        continue;
                    };
                    let draw = GhostMeshDraw {
                        vb: &model.vb,
                        ib: &model.ib,
                        layout: &layout,
                        vb_strides: mesh.vertex_buffer_strides.map(u32::from),
                        vb_offsets: mesh.vertex_buffer_offsets,
                        start_index: mesh.start_index,
                        index_count: mesh.index_count,
                        world,
                    };
                    self.submit_mesh(io.ctx, vp, camera_pos, color, &draw)?;
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn draw_meshes(
        &self,
        ctx: &ID3D11DeviceContext,
        vp_jittered: Mat4,
        camera_pos: Vec3,
        status: GhostVisualStatus,
        meshes: &[GhostMeshDraw<'_>],
    ) -> Result<()> {
        if meshes.is_empty() {
            return Ok(());
        }
        let color = status_color(status);
        self.bind_pipeline(ctx);
        for mesh in meshes {
            if mesh.index_count == 0 {
                continue;
            }
            self.submit_mesh(ctx, vp_jittered, camera_pos, color, mesh)?;
        }
        Ok(())
    }

    fn bind_pipeline(&self, ctx: &ID3D11DeviceContext) {
        // SAFETY: Ghost shaders and constant buffer belong to this device and remain owned by `self`.
        unsafe {
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            let cb_ref = [Some(self.cb_param.clone())];
            ctx.VSSetConstantBuffers(0, Some(&cb_ref));
            ctx.PSSetConstantBuffers(0, Some(&cb_ref));
        }
    }

    fn submit_mesh(
        &self,
        ctx: &ID3D11DeviceContext,
        vp_jittered: Mat4,
        camera_pos: Vec3,
        color: [f32; 4],
        draw: &GhostMeshDraw<'_>,
    ) -> Result<()> {
        let cb = GhostCbData {
            world: draw.world.transpose().to_cols_array(),
            view_proj: vp_jittered.transpose().to_cols_array(),
            camera_pos: [camera_pos.x, camera_pos.y, camera_pos.z, 1.0],
            color,
        };
        update_dynamic_buffer(ctx, &self.cb_param, cast_slice(std::slice::from_ref(&cb)))?;

        let vbs = [
            Some(draw.vb.clone()),
            Some(draw.vb.clone()),
            Some(draw.vb.clone()),
        ];
        // SAFETY: Buffers, offsets, strides, and POSITION-only input layout match the ghost VS signature.
        unsafe {
            ctx.IASetInputLayout(draw.layout);
            ctx.IASetVertexBuffers(
                0,
                3,
                Some(vbs.as_ptr()),
                Some(draw.vb_strides.as_ptr()),
                Some(draw.vb_offsets.as_ptr()),
            );
            ctx.IASetIndexBuffer(draw.ib, DXGI_FORMAT_R16_UINT, 0);
            ctx.DrawIndexed(draw.index_count, draw.start_index, 0);
        }
        Ok(())
    }
}

const GHOST_HLSL: &str = r#"
cbuffer OverlayGhostParam : register(b0) {
    row_major float4x4 m_World;
    row_major float4x4 m_ViewProj;
    float4 g_CameraPos;
    float4 g_Color;
};

struct VSOut {
    float4 pos      : SV_Position;
    float3 worldPos : TEXCOORD0;
};

VSOut VSMain(float4 pos : POSITION) {
    float4 wp = mul(m_World, float4(pos.xyz, 1.0));
    VSOut o;
    o.pos = mul(m_ViewProj, wp);
    o.worldPos = wp.xyz;
    return o;
}

float4 PSMain(VSOut i) : SV_Target {
    float3 dpdx = ddx(i.worldPos);
    float3 dpdy = ddy(i.worldPos);
    float3 c = cross(dpdx, dpdy);
    float lenSq = dot(c, c);
    float3 n = (lenSq > 1e-12) ? (c * rsqrt(lenSq)) : float3(0.0, 1.0, 0.0);
    float3 v = normalize(g_CameraPos.xyz - i.worldPos);
    float fresnel = pow(saturate(1.0 - abs(dot(n, v))), 2.1);

    // Subtle horizontal holographic scanline modulation in world Y.
    float scan = 0.90 + 0.10 * sin(i.worldPos.y * 42.0);
    float3 rgb = saturate(g_Color.rgb * (0.72 + 0.65 * fresnel) * scan);
    float alpha = saturate(g_Color.a * (0.28 + 0.72 * fresnel));
    return float4(rgb, alpha);
}
"#;
