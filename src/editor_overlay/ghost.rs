use std::collections::HashMap;

use anyhow::{Result, anyhow};
use bytemuck::{Pod, Zeroable, cast_slice};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_FLAG, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_VERTEX_BUFFER, D3D11_BUFFER_DESC,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_SUBRESOURCE_DATA, D3D11_USAGE_IMMUTABLE, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32G32B32_FLOAT,
};
use windows::core::{Interface, PCSTR};

use crate::assets::GameAssets;
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::light_clip::LightClipTable;
use crate::assets::mdl::MeshCategory;
use crate::db::FurnitureObjectData;
use crate::editor::delta::ObjectBuildSpec;
use crate::editor_overlay::{GhostPreviewSpec, GhostVisualStatus};
use crate::housing_assets::HousingAssetTables;
use crate::housing_scene::ids::{ObjectId, SceneOwner, ZoneScope};
use crate::renderer::d3d_helpers::{
    RasterizerDescSpec, create_dynamic_cb, create_rasterizer_state, update_dynamic_buffer,
};
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::shaders::{ShaderCache, compile_hlsl};
use crate::scene::MdlQuickMeta;
use crate::scene::character::assemble::CharaAssemblyTables;
use crate::scene::character::ghost_mesh::{HUMAN_CMP_PATH, bake_character_ghost_mesh_with_tables};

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

struct BakedGhostGpuMesh {
    vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "verified by M4 placement ghost stats tests")
    )]
    vertex_count: u32,
    index_count: u32,
}

enum CachedGhostGeometry {
    BgParts(Vec<GhostModelPart>),
    BakedMesh(BakedGhostGpuMesh),
    Empty,
}

type GhostIaKey = (usize, usize, usize, [u32; 3], [u32; 3]);

fn create_immutable_buffer(
    device: &ID3D11Device,
    bind_flag: D3D11_BIND_FLAG,
    data: &[u8],
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: u32::try_from(data.len())?,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind_flag.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut buf = None;
    // SAFETY: `desc` and `init.pSysMem` point to the live `data` slice during immutable buffer creation.
    unsafe {
        device.CreateBuffer(&desc, Some(&init), Some(&mut buf))?;
    }
    buf.ok_or_else(|| anyhow!("CreateBuffer (ghost baked mesh) returned null"))
}

#[cfg(test)]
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

#[cfg(not(test))]
struct GhostMeshDraw<'a> {
    vb: &'a ID3D11Buffer,
    ib: &'a ID3D11Buffer,
    layout: &'a ID3D11InputLayout,
    vb_strides: [u32; 3],
    vb_offsets: [u32; 3],
    start_index: u32,
    index_count: u32,
    world: Mat4,
}

pub(crate) struct GhostResolveCtx<'a> {
    pub(crate) device: &'a ID3D11Device,
    pub(crate) ctx: &'a ID3D11DeviceContext,
    pub(crate) assets: &'a mut GameAssets,
    pub(crate) housing_assets: &'a HousingAssetTables,
    pub(crate) gpu: &'a mut GpuCache,
    pub(crate) shaders: &'a mut ShaderCache,
    pub(crate) light_clips: &'a LightClipTable,
    pub(crate) mdl_meta_cache: &'a mut HashMap<String, MdlQuickMeta>,
}

pub(crate) struct GhostPass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb_param: ID3D11Buffer,
    baked_layout: ID3D11InputLayout,
    pub(crate) rs_bias_none: ID3D11RasterizerState,
    resolved_cache: HashMap<(ZoneScope, u16), CachedGhostGeometry>,
    chara_tables: Option<CharaAssemblyTables>,
    chara_cmp: Option<HumanCmp>,
    order_scratch: Vec<usize>,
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

        let baked_desc = D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"POSITION".as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        };
        let mut vs = None;
        let mut ps = None;
        let mut baked_layout = None;
        // SAFETY: Compiled DXBC bytecodes, semantic literal, and output COM slots remain live during creation.
        unsafe {
            device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
            device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
            device.CreateInputLayout(&[baked_desc], &vs_bc, Some(&mut baked_layout))?;
        }
        let cb_param = create_dynamic_cb(device, std::mem::size_of::<GhostCbData>() as u32)?;
        let rs_bias_none = create_rasterizer_state(
            device,
            RasterizerDescSpec {
                fill: D3D11_FILL_SOLID,
                cull: D3D11_CULL_NONE,
                front_ccw: true,
                scissor: false,
                depth_bias: 24,
                depth_bias_clamp: 0.002,
                slope_bias: 1.0,
            },
        )?;

        Ok(Self {
            vs: vs.ok_or_else(|| anyhow!("CreateVertexShader (overlay ghost) returned null"))?,
            ps: ps.ok_or_else(|| anyhow!("CreatePixelShader (overlay ghost) returned null"))?,
            cb_param,
            baked_layout: baked_layout
                .ok_or_else(|| anyhow!("CreateInputLayout (ghost baked mesh) returned null"))?,
            rs_bias_none,
            resolved_cache: HashMap::new(),
            chara_tables: None,
            chara_cmp: None,
            order_scratch: Vec::new(),
        })
    }

    fn ensure_parts_cached(
        &mut self,
        io: &mut GhostResolveCtx<'_>,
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
        let entry = match crate::housing_scene::build_single_object(
            io.assets,
            io.housing_assets,
            io.light_clips,
            io.mdl_meta_cache,
            SceneOwner::Shell,
            &spec,
        ) {
            Ok(built) if built.character.is_some() => {
                let chara = built.character.expect("checked above");
                self.bake_character_entry(io.device, io.assets, &chara.appearance)
            }
            Ok(built) => {
                let parts: Vec<GhostModelPart> = built
                    .draw_items
                    .into_iter()
                    .filter(|item| item.base_visible && !item.mdl_path.is_empty())
                    .map(|item| GhostModelPart {
                        mdl_path: item.mdl_path,
                        local_world: item.world,
                    })
                    .collect();
                if parts.is_empty() {
                    CachedGhostGeometry::Empty
                } else {
                    CachedGhostGeometry::BgParts(parts)
                }
            }
            Err(_) => CachedGhostGeometry::Empty,
        };
        self.resolved_cache.insert(key, entry);
    }

    fn bake_character_entry(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        appearance: &crate::scene::character::CharacterAppearanceSpec,
    ) -> CachedGhostGeometry {
        let tables = self
            .chara_tables
            .get_or_insert_with(|| CharaAssemblyTables::load(assets));
        if self.chara_cmp.is_none() {
            self.chara_cmp = assets
                .try_read_bytes(HUMAN_CMP_PATH)
                .and_then(|b| HumanCmp::parse(&b).ok());
        }
        let Ok(baked) = bake_character_ghost_mesh_with_tables(
            assets,
            tables,
            self.chara_cmp.as_ref(),
            appearance,
        ) else {
            return CachedGhostGeometry::Empty;
        };
        if baked.positions.is_empty() || baked.indices.len() < 3 {
            return CachedGhostGeometry::Empty;
        }
        let (Ok(vb), Ok(ib)) = (
            create_immutable_buffer(
                device,
                D3D11_BIND_VERTEX_BUFFER,
                cast_slice(&baked.positions),
            ),
            create_immutable_buffer(device, D3D11_BIND_INDEX_BUFFER, cast_slice(&baked.indices)),
        ) else {
            return CachedGhostGeometry::Empty;
        };
        CachedGhostGeometry::BakedMesh(BakedGhostGpuMesh {
            vb,
            ib,
            vertex_count: baked.positions.len() as u32,
            index_count: baked.indices.len() as u32,
        })
    }

    #[cfg(test)]
    pub(crate) fn cached_baked_mesh_counts(
        &mut self,
        io: &mut GhostResolveCtx<'_>,
        scope: ZoneScope,
        catalog_id: u16,
    ) -> Option<(u32, u32)> {
        self.ensure_parts_cached(io, scope, catalog_id);
        match self.resolved_cache.get(&(scope, catalog_id)) {
            Some(CachedGhostGeometry::BakedMesh(mesh)) => {
                Some((mesh.vertex_count, mesh.index_count))
            }
            _ => None,
        }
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
            self.ensure_parts_cached(io, spec.scope, spec.catalog_id);
        }

        let mut order = std::mem::take(&mut self.order_scratch);
        order.clear();
        order.extend(0..specs.len());
        if specs.len() > 1 {
            order.sort_unstable_by_key(|&i| (specs[i].scope as u8, specs[i].catalog_id));
        }

        let mut pipeline_bound = false;
        let mut last_ia: Option<GhostIaKey> = None;
        for &idx in &order {
            let spec = specs[idx];
            let Some(cached) = self.resolved_cache.get(&(spec.scope, spec.catalog_id)) else {
                continue;
            };
            if matches!(cached, CachedGhostGeometry::Empty) {
                continue;
            }
            if !pipeline_bound {
                self.bind_pipeline(io.ctx);
                pipeline_bound = true;
            }
            let color = color_override.unwrap_or_else(|| status_color(spec.status));
            match cached {
                CachedGhostGeometry::Empty => {}
                CachedGhostGeometry::BakedMesh(mesh) => {
                    last_ia = None;
                    self.submit_baked_mesh(io.ctx, vp, camera_pos, color, spec.world, mesh)?;
                }
                CachedGhostGeometry::BgParts(parts) => {
                    for part in parts {
                        let Ok(model) =
                            io.gpu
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
                            self.submit_mesh_cached(
                                io.ctx,
                                vp,
                                camera_pos,
                                color,
                                &draw,
                                &mut last_ia,
                            )?;
                        }
                    }
                }
            }
        }
        self.order_scratch = order;
        Ok(())
    }

    fn submit_baked_mesh(
        &self,
        ctx: &ID3D11DeviceContext,
        vp_jittered: Mat4,
        camera_pos: Vec3,
        color: [f32; 4],
        world: Mat4,
        mesh: &BakedGhostGpuMesh,
    ) -> Result<()> {
        let cb = GhostCbData {
            world: world.transpose().to_cols_array(),
            view_proj: vp_jittered.transpose().to_cols_array(),
            camera_pos: [camera_pos.x, camera_pos.y, camera_pos.z, 1.0],
            color,
        };
        update_dynamic_buffer(ctx, &self.cb_param, cast_slice(std::slice::from_ref(&cb)))?;
        let vb_ref = [Some(mesh.vb.clone())];
        let stride = [12u32];
        let offset = [0u32];
        // SAFETY: Baked VB (`R32G32B32_FLOAT`), IB (`R32_UINT`), and `baked_layout` match `GHOST_HLSL` `VSMain`.
        unsafe {
            ctx.IASetInputLayout(&self.baked_layout);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(vb_ref.as_ptr()),
                Some(stride.as_ptr()),
                Some(offset.as_ptr()),
            );
            ctx.IASetIndexBuffer(&mesh.ib, DXGI_FORMAT_R32_UINT, 0);
            ctx.DrawIndexed(mesh.index_count, 0, 0);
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

    #[cfg(test)]
    fn submit_mesh(
        &self,
        ctx: &ID3D11DeviceContext,
        vp_jittered: Mat4,
        camera_pos: Vec3,
        color: [f32; 4],
        draw: &GhostMeshDraw<'_>,
    ) -> Result<()> {
        let mut last_ia = None;
        self.submit_mesh_cached(ctx, vp_jittered, camera_pos, color, draw, &mut last_ia)
    }

    fn submit_mesh_cached(
        &self,
        ctx: &ID3D11DeviceContext,
        vp_jittered: Mat4,
        camera_pos: Vec3,
        color: [f32; 4],
        draw: &GhostMeshDraw<'_>,
        last_ia: &mut Option<GhostIaKey>,
    ) -> Result<()> {
        let cb = GhostCbData {
            world: draw.world.transpose().to_cols_array(),
            view_proj: vp_jittered.transpose().to_cols_array(),
            camera_pos: [camera_pos.x, camera_pos.y, camera_pos.z, 1.0],
            color,
        };
        update_dynamic_buffer(ctx, &self.cb_param, cast_slice(std::slice::from_ref(&cb)))?;

        let ia_key = (
            draw.vb.as_raw() as usize,
            draw.ib.as_raw() as usize,
            draw.layout.as_raw() as usize,
            draw.vb_strides,
            draw.vb_offsets,
        );
        if *last_ia != Some(ia_key) {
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
            }
            *last_ia = Some(ia_key);
        }
        // SAFETY: `DrawIndexed` uses the bound IA buffers and valid mesh slice.
        unsafe {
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

    float scan = 0.90 + 0.10 * sin(i.worldPos.y * 42.0);
    float3 rgb = saturate(g_Color.rgb * (0.72 + 0.65 * fresnel) * scan);
    float alpha = saturate(g_Color.a * (0.28 + 0.72 * fresnel));
    return float4(rgb, alpha);
}
"#;
