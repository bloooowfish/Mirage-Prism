pub mod native_apricot;
mod shader;
pub mod sim;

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
    D3D11_BLEND_OP_ADD, D3D11_BLEND_OP_REV_SUBTRACT, D3D11_BLEND_SRC_ALPHA,
    D3D11_BLEND_SRC_COLOR, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COLOR_WRITE_ENABLE_BLUE, D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_INSTANCE_DATA,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_RENDER_TARGET_BLEND_DESC,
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
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::gpu_cache::{
    GpuCache, create_1x1_bgra_srv, create_immutable_buffer, load_cubemap_array_srv,
};
use crate::renderer::shaders::compile_hlsl;
use crate::scene::{
    AnimChainStep, AnimEvalContext, SceneLight, SceneLightShape, VfxInstance, eval_anim_chain,
};

use native_apricot::{
    ApricotPowderVertex, ApricotSceneRequest, ApricotShapeVertex, ApricotShpkKind,
    ApricotTexSlot, CompiledApricotPs, CompiledApricotVs, NativeApricotShaders,
    pack_apricot_decal_specific, pack_apricot_document_params, pack_apricot_dof_coc_param,
    pack_apricot_instance_extra, pack_apricot_mat4, pack_apricot_model_light_params,
    pack_apricot_model_specific, pack_apricot_per_instance, pack_apricot_ps_parameters,
    pack_apricot_shading_params, pack_apricot_tonemap_param, pack_apricot_uv_transform,
};
use shader::{
    MAX_QUAD_VERTS, MAX_VFX_DRAWS, VFX_HLSL, VfxDrawData, VfxFrameCb, VfxVertex, upload_frame_cb,
    upload_slice,
};
use sim::{
    EmitterPoolState, SimulatedParticle, VfxClock, eval_emit_transform, eval_ptcl_pos_offset,
};

#[derive(Clone)]
struct VfxGpuMesh {
    vb: ID3D11Buffer,
    native_vb: ID3D11Buffer,
    ib: ID3D11Buffer,
    index_count: u32,
    local_radius: f32,
}

#[derive(Clone, Default)]
struct VfxExtraTexSrvs {
    tc2: Option<ID3D11ShaderResourceView>,
    tc3: Option<ID3D11ShaderResourceView>,
    tc4: Option<ID3D11ShaderResourceView>,
    td: Option<ID3D11ShaderResourceView>,
    tn: Option<ID3D11ShaderResourceView>,
    tr: Option<ID3D11ShaderResourceView>,
    tp: Option<ID3D11ShaderResourceView>,
}

struct VfxParentAnim {
    root_world: Mat4,
    root_mat: Mat4,
    anim_chain: Vec<AnimChainStep>,
    base_vfx_active: bool,
    anim_seed: u64,
    cur_eff_world: Mat4,
    visible: bool,
}

struct VfxModelDraw {
    base_world: Mat4,
    inst_world: Mat4,
    world_origin: Vec3,
    bound_radius: f32,
    is_light_model: bool,
    mesh: VfxGpuMesh,
    tc1_srv: ID3D11ShaderResourceView,
    extra: VfxExtraTexSrvs,
    desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    from_furniture: bool,
    is_chandelier: bool,
    parent_anim_idx: Option<usize>,
    binder_vec: Vec3,
    static_emit_mat: Mat4,
    visible: bool,
    phase: f32,
    seed: u32,
    pool: EmitterPoolState,
}

struct VfxQuadEmitter {
    base_world: Mat4,
    inst_world: Mat4,
    world_pos: Vec3,
    bound_radius: f32,
    inst_scale_x: f32,
    inst_scale_y: f32,
    tc1_srv: ID3D11ShaderResourceView,
    extra: VfxExtraTexSrvs,
    desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    count: u8,
    from_furniture: bool,
    is_chandelier: bool,
    parent_anim_idx: Option<usize>,
    binder_vec: Vec3,
    static_emit_mat: Mat4,
    visible: bool,
    phase: f32,
    seed: u32,
    pool: EmitterPoolState,
}

struct VfxDecalDraw {
    base_world: Mat4,
    inst_world: Mat4,
    world_origin: Vec3,
    bound_radius: f32,
    gbuffer_decal: bool,
    scaling_scale: f32,
    tc1_srv: ID3D11ShaderResourceView,
    extra: VfxExtraTexSrvs,
    desc: AvfxParticleDesc,
    render_bucket: ApricotRenderBucket,
    tint_rgba: [f32; 4],
    from_furniture: bool,
    is_chandelier: bool,
    parent_anim_idx: Option<usize>,
    binder_vec: Vec3,
    static_emit_mat: Mat4,
    visible: bool,
    phase: f32,
    seed: u32,
    pool: EmitterPoolState,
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

#[derive(Clone, Copy)]
struct NativeQuadRange {
    em_idx: usize,
    start_vert: u32,
    vert_count: u32,
    frame: f32,
    #[expect(dead_code, reason = "Keep the evaluated tint with the native quad draw range.")]
    color_sqrt: [f32; 4],
    dist_power: f32,
}

#[derive(Clone, Copy)]
struct NativeDecalCmd {
    dd_idx: usize,
    frame: f32,
    world_mat: Mat4,
    color_sqrt: [f32; 4],
    dist_power: f32,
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
    flat_normal_srv: ID3D11ShaderResourceView,
    samplers: [[ID3D11SamplerState; 3]; 3],
    bs_vfx_additive: ID3D11BlendState,
    bs_vfx_screen: ID3D11BlendState,
    bs_vfx_subtract: ID3D11BlendState,
    bs_vfx_multiply: ID3D11BlendState,
    bs_vfx_alpha_pre9: ID3D11BlendState,
    bs_native_additive: ID3D11BlendState,
    bs_native_subtract: ID3D11BlendState,
    bs_gbuffer_decal: ID3D11BlendState,
    native_apricot: NativeApricotShaders,
    sim_clock: VfxClock,
    parent_anims: Vec<VfxParentAnim>,
    last_parent_anim_eval: Option<(bool, f32, f32)>,
    model_draws: Vec<VfxModelDraw>,
    quad_emitters: Vec<VfxQuadEmitter>,
    decal_draws: Vec<VfxDecalDraw>,
    scratch_verts: Vec<VfxVertex>,
    draw_data_scratch: Vec<VfxDrawData>,
    model_cmd_scratch: Vec<ModelDrawCmd>,
    quad_cmd_scratch: Vec<QuadDrawCmd>,
    powder_verts_scratch: Vec<ApricotPowderVertex>,
    shape_verts_scratch: Vec<ApricotShapeVertex>,
    powder_ranges_scratch: Vec<NativeQuadRange>,
    shape_ranges_scratch: Vec<NativeQuadRange>,
    decal_cmd_scratch: Vec<NativeDecalCmd>,
    #[expect(dead_code, reason = "Keep the prepared emitter count for scene inspection.")]
    pub emitter_count: usize,
}

impl VfxRenderer {
    #[expect(clippy::too_many_lines, reason = "remediation: move device setup and scene emitter preparation into separate owners")]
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
        // SAFETY: The compiled shader bytecode and writable COM output slots live through creation.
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
        // SAFETY: The static semantic strings, layout array and vertex bytecode live through input layout creation.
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
        // SAFETY: The descriptor requests an uninitialized dynamic vertex buffer and the COM output slot is live.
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
        // SAFETY: The aligned constant buffer descriptor and writable COM output slot live through creation.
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
        // SAFETY: The SRV selects the buffer union member and its element count matches the structured buffer allocation.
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
        let flat_normal_srv = create_1x1_bgra_srv(device, [255, 128, 128, 255])?;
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
            // SAFETY: The blend descriptor is initialized and the writable COM output slot lives through the call.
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
        let bs_native_additive = make_blend(
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_native_subtract = make_blend(
            D3D11_BLEND_SRC_ALPHA,
            D3D11_BLEND_ONE,
            D3D11_BLEND_OP_REV_SUBTRACT,
            D3D11_BLEND_ZERO,
            D3D11_BLEND_ONE,
        )?;
        let bs_gbuffer_decal = {
            let mut desc = D3D11_BLEND_DESC {
                IndependentBlendEnable: true.into(),
                ..Default::default()
            };
            // Target 0 (GBuf0 albedo): untouched
            desc.RenderTarget[0].RenderTargetWriteMask = 0;
            // Target 1 (GBuf1 normal.rg + gloss.b + flags.a): multiply Blue channel only
            desc.RenderTarget[1] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ZERO,
                DestBlend: D3D11_BLEND_SRC_COLOR,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_BLUE.0 as u8,
            };
            // Target 2 (GBuf2 material.rgb + shading_mode.a): alpha blend RGB, preserve GB2.a!
            desc.RenderTarget[2] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut state = None;
            // SAFETY: All render target blend entries and the writable output slot are initialized.
            unsafe {
                device.CreateBlendState(&desc, Some(&mut state))?;
            }
            state.unwrap()
        };
        let native_apricot = NativeApricotShaders::load(device, assets, width, height)?;

        let mut avfx_cache: HashMap<String, CachedAvfxGpu> = HashMap::new();
        let mut parent_anims: Vec<VfxParentAnim> = Vec::new();
        let mut model_draws: Vec<VfxModelDraw> = Vec::new();
        let mut quad_emitters: Vec<VfxQuadEmitter> = Vec::new();
        let mut decal_draws: Vec<VfxDecalDraw> = Vec::new();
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
            let parent_anim_idx = if !inst.anim_chain.is_empty() {
                let idx = parent_anims.len();
                parent_anims.push(VfxParentAnim {
                    root_world: inst.root_world,
                    root_mat,
                    anim_chain: inst.anim_chain.clone(),
                    base_vfx_active: inst.base_vfx_active,
                    anim_seed: inst.anim_seed,
                    cur_eff_world: eff_world,
                    visible: inst.visible,
                });
                Some(idx)
            } else {
                None
            };
            let eff_tint = [
                inst.tint[0] * p.revised_color[0],
                inst.tint[1] * p.revised_color[1],
                inst.tint[2] * p.revised_color[2],
                inst.tint[3],
            ];

            let mut tr_cube_cache: HashMap<String, Option<ID3D11ShaderResourceView>> = HashMap::new();
            fn load_opt_2d(
                device: &ID3D11Device,
                gpu: &mut GpuCache,
                assets: &mut GameAssets,
                path: Option<&str>,
            ) -> Result<Option<ID3D11ShaderResourceView>> {
                match path {
                    Some(p) if !p.is_empty() => Ok(Some(gpu.get_or_load_texture(device, assets, p)?)),
                    _ => Ok(None),
                }
            }

            for (ei, desc) in cached.parsed.particles.iter().take(64).enumerate() {
                let has_geom = matches!(
                    desc.kind,
                    AvfxParticleKind::Polyline
                        | AvfxParticleKind::Line
                        | AvfxParticleKind::Laser
                        | AvfxParticleKind::Disc
                        | AvfxParticleKind::DecalRing { .. }
                );
                let has_any_extra = desc.tc2.enabled
                    || desc.tc3.enabled
                    || desc.tc4.enabled
                    || desc.tn.enabled
                    || desc.tr.enabled
                    || desc.tp.enabled
                    || matches!(
                        desc.kind,
                        AvfxParticleKind::Model { is_light_model, .. }
                            if desc.fresnel.fresnel_type != 0 || is_light_model
                    );
                if desc.texture_path.is_empty()
                    && !desc.tc1.use_screen_copy
                    && !has_any_extra
                    && !has_geom
                {
                    continue;
                }
                let tc1_srv = if desc.texture_path.is_empty() {
                    white_srv.clone()
                } else {
                    gpu.get_or_load_texture(device, assets, &desc.texture_path)?
                };
                let tr_srv = match desc.tr_texture_path.as_deref() {
                    Some(path) if !path.is_empty() => {
                        if let Some(cached_tr) = tr_cube_cache.get(path) {
                            cached_tr.clone()
                        } else {
                            let loaded = load_cubemap_array_srv(device, assets, path)
                                .ok()
                                .map(|(_, cube)| cube);
                            tr_cube_cache.insert(path.to_string(), loaded.clone());
                            loaded
                        }
                    }
                    _ => None,
                };
                let extra = VfxExtraTexSrvs {
                    tc2: load_opt_2d(device, gpu, assets, desc.tc2_texture_path.as_deref())?,
                    tc3: load_opt_2d(device, gpu, assets, desc.tc3_texture_path.as_deref())?,
                    tc4: load_opt_2d(device, gpu, assets, desc.tc4_texture_path.as_deref())?,
                    td: load_opt_2d(device, gpu, assets, desc.td_texture_path.as_deref())?,
                    tn: load_opt_2d(device, gpu, assets, desc.tn_texture_path.as_deref())?,
                    tr: tr_srv,
                    tp: load_opt_2d(device, gpu, assets, desc.tp_texture_path.as_deref())?,
                };
                let phase = (inst_idx as f32 * 0.73 + ei as f32 * 1.37) % std::f32::consts::TAU;
                let seed = ((inst_idx as u32).wrapping_mul(0x9E37_79B9))
                    ^ ((ei as u32).wrapping_mul(0x85EB_CA6B))
                    ^ 0x1B87_3593;
                let binder_vec = Vec3::from(desc.binder_offset);
                let base_world = eff_world * Mat4::from_translation(binder_vec);
                let emit_mat = Mat4::from_translation(Vec3::from(desc.emit_offset))
                    * Mat4::from_euler(
                        EulerRot::YXZ,
                        desc.emit_rot[1],
                        desc.emit_rot[0],
                        desc.emit_rot[2],
                    )
                    * Mat4::from_scale(Vec3::from(desc.emit_scale));
                let emitter_world = base_world * emit_mat;
                let world_origin = (emitter_world * Vec4::W).truncate();
                let axis_max_scale = emitter_world
                    .x_axis
                    .truncate()
                    .length()
                    .max(emitter_world.y_axis.truncate().length())
                    .max(emitter_world.z_axis.truncate().length())
                    .clamp(0.1, 8.0);

                if let AvfxParticleKind::Model {
                    model_index,
                    is_light_model,
                } = desc.kind
                {
                    if let Some(Some(mesh)) = cached.meshes.get(model_index) {
                        let bound_radius = (axis_max_scale * mesh.local_radius * 2.5 + 1.5).max(1.5);
                        let pool = EmitterPoolState::new(desc, 1, seed);
                        model_draws.push(VfxModelDraw {
                            base_world,
                            inst_world: emitter_world,
                            world_origin,
                            bound_radius,
                            is_light_model,
                            mesh: mesh.clone(),
                            tc1_srv,
                            extra,
                            desc: desc.clone(),
                            render_bucket: desc.render_bucket,
                            tint_rgba: eff_tint,
                            from_furniture: inst.from_furniture,
                            is_chandelier: inst.is_chandelier,
                            parent_anim_idx,
                            binder_vec,
                            static_emit_mat: emit_mat,
                            visible: inst.visible,
                            phase,
                            seed,
                            pool,
                        });
                        emitter_count += 1;
                    }
                    continue;
                }

                if matches!(
                    desc.kind,
                    AvfxParticleKind::Decal { .. } | AvfxParticleKind::DecalRing { .. }
                ) {
                    let (gbuffer_decal, raw_scale_bits) = match desc.kind {
                        AvfxParticleKind::Decal {
                            gbuffer_decal,
                            scaling_scale,
                        } => (gbuffer_decal, scaling_scale),
                        AvfxParticleKind::DecalRing { scaling_scale, .. } => {
                            (false, scaling_scale)
                        }
                        _ => (false, 1.0f32.to_bits()),
                    };
                    let base_mul = if raw_scale_bits == 0 {
                        1.0
                    } else if raw_scale_bits < 1000 {
                        raw_scale_bits as f32
                    } else {
                        f32::from_bits(raw_scale_bits).clamp(0.1, 16.0)
                    };
                    let scale_mul = desc
                        .geom
                        .width
                        .eval(0.0, base_mul)
                        .abs()
                        .clamp(0.1, 16.0);
                    let bound_radius = (axis_max_scale * scale_mul * 2.0 + 1.5).max(1.5);
                    let pool = EmitterPoolState::new(desc, 1, seed);
                    decal_draws.push(VfxDecalDraw {
                        base_world,
                        inst_world: emitter_world,
                        world_origin,
                        bound_radius,
                        gbuffer_decal,
                        scaling_scale: scale_mul,
                        tc1_srv,
                        extra,
                        desc: desc.clone(),
                        render_bucket: desc.render_bucket,
                        tint_rgba: eff_tint,
                        from_furniture: inst.from_furniture,
                        is_chandelier: inst.is_chandelier,
                        parent_anim_idx,
                        binder_vec,
                        static_emit_mat: emit_mat,
                        visible: inst.visible,
                        phase,
                        seed,
                        pool,
                    });
                    emitter_count += 1;
                    continue;
                }

                let inst_scale_x = emitter_world.x_axis.truncate().length().clamp(0.05, 4.0);
                let inst_scale_y = emitter_world.y_axis.truncate().length().clamp(0.05, 4.0);
                let world_pos = (emitter_world
                    * Vec4::new(desc.offset[0], desc.offset[1], desc.offset[2], 1.0))
                .truncate();
                let spawn_count = desc.count.max(desc.emit_count).clamp(1, 8);
                let area_pad = desc
                    .simple
                    .as_ref()
                    .map_or(0.0, |s| s.area[0].max(s.area[1]).max(s.area[2]) + 1.0);
                let ptcl_scale = desc.scale[0].max(desc.scale[1]).clamp(0.1, 8.0);
                let bound_radius = (inst_scale_x.max(inst_scale_y) * ptcl_scale.max(2.0) * 1.5
                    + 1.5
                    + area_pad)
                    .max(ptcl_scale * 0.75)
                    .max(1.5);
                let pool = EmitterPoolState::new(desc, spawn_count, seed);
                quad_emitters.push(VfxQuadEmitter {
                    base_world,
                    inst_world: emitter_world,
                    world_pos,
                    bound_radius,
                    inst_scale_x,
                    inst_scale_y,
                    tc1_srv,
                    extra,
                    desc: desc.clone(),
                    render_bucket: desc.render_bucket,
                    tint_rgba: eff_tint,
                    count: spawn_count,
                    from_furniture: inst.from_furniture,
                    is_chandelier: inst.is_chandelier,
                    parent_anim_idx,
                    binder_vec,
                    static_emit_mat: emit_mat,
                    visible: inst.visible,
                    phase,
                    seed,
                    pool,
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
        decal_draws.sort_by(|a, b| {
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
            flat_normal_srv,
            samplers,
            bs_vfx_additive,
            bs_vfx_screen,
            bs_vfx_subtract,
            bs_vfx_multiply,
            bs_vfx_alpha_pre9,
            bs_native_additive,
            bs_native_subtract,
            bs_gbuffer_decal,
            native_apricot,
            sim_clock: VfxClock::default(),
            parent_anims,
            last_parent_anim_eval: None,
            model_draws,
            quad_emitters,
            decal_draws,
            scratch_verts: Vec::with_capacity(512),
            draw_data_scratch: Vec::with_capacity(512),
            model_cmd_scratch: Vec::with_capacity(256),
            quad_cmd_scratch: Vec::with_capacity(256),
            powder_verts_scratch: Vec::with_capacity(512),
            shape_verts_scratch: Vec::with_capacity(512),
            powder_ranges_scratch: Vec::with_capacity(128),
            shape_ranges_scratch: Vec::with_capacity(128),
            decal_cmd_scratch: Vec::with_capacity(64),
            emitter_count,
        })
    }

    pub fn resize(&mut self, device: &ID3D11Device, width: u32, height: u32) -> Result<()> {
        self.native_apricot.resize(device, width, height)
    }

    pub fn dof_mask_rtv(&self) -> &ID3D11RenderTargetView {
        &self.native_apricot.dof_mask_rtv
    }

    pub fn dof_mask_srv(&self) -> &ID3D11ShaderResourceView {
        &self.native_apricot.dof_mask_srv
    }

    pub fn update_animated_transforms(
        &mut self,
        anim_time: f32,
        eorzea_hour: f32,
        enable_anim: bool,
    ) {
        if self.parent_anims.is_empty() {
            return;
        }
        let t = if enable_anim { anim_time } else { 0.0 };
        if self.last_parent_anim_eval == Some((enable_anim, t, eorzea_hour)) {
            return;
        }
        self.last_parent_anim_eval = Some((enable_anim, t, eorzea_hour));

        for pa in &mut self.parent_anims {
            let ev = eval_anim_chain(
                pa.root_world,
                &pa.anim_chain,
                AnimEvalContext {
                    time_sec: t,
                    eorzea_hour,
                    seed: pa.anim_seed,
                },
                true,
                true,
                pa.base_vfx_active,
            );
            pa.cur_eff_world = ev.world * pa.root_mat;
            pa.visible = ev.visible && ev.vfx_active;
        }

        for md in &mut self.model_draws {
            if let Some(pidx) = md.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                md.visible = pa.visible;
                md.base_world = pa.cur_eff_world * Mat4::from_translation(md.binder_vec);
                md.inst_world = md.base_world * md.static_emit_mat;
                md.world_origin = (md.inst_world * Vec4::W).truncate();
            }
        }
        for dd in &mut self.decal_draws {
            if let Some(pidx) = dd.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                dd.visible = pa.visible;
                dd.base_world = pa.cur_eff_world * Mat4::from_translation(dd.binder_vec);
                dd.inst_world = dd.base_world * dd.static_emit_mat;
                dd.world_origin = (dd.inst_world * Vec4::W).truncate();
            }
        }
        for em in &mut self.quad_emitters {
            if let Some(pidx) = em.parent_anim_idx {
                let pa = &self.parent_anims[pidx];
                em.visible = pa.visible;
                em.base_world = pa.cur_eff_world * Mat4::from_translation(em.binder_vec);
                em.inst_world = em.base_world * em.static_emit_mat;
                em.inst_scale_x = em.inst_world.x_axis.truncate().length().clamp(0.05, 4.0);
                em.inst_scale_y = em.inst_world.y_axis.truncate().length().clamp(0.05, 4.0);
                em.world_pos = (em.inst_world
                    * Vec4::new(em.desc.offset[0], em.desc.offset[1], em.desc.offset[2], 1.0))
                .truncate();
            }
        }
    }

    pub fn step_simulation(
        &mut self,
        elapsed_sec: f32,
        camera_pos: Vec3,
        show_furniture: bool,
        level_scale: f32,
    ) {
        let (ticks, reset) = self.sim_clock.ticks_to_advance(elapsed_sec);
        if reset {
            for md in &mut self.model_draws {
                md.pool = EmitterPoolState::new(&md.desc, 1, md.seed);
            }
            for em in &mut self.quad_emitters {
                em.pool = EmitterPoolState::new(&em.desc, em.count, em.seed);
            }
            for dd in &mut self.decal_draws {
                dd.pool = EmitterPoolState::new(&dd.desc, 1, dd.seed);
            }
            return;
        }
        let max_d2 = 72.0 * 72.0;
        let check_sleep = |visible: bool, origin: Vec3, from_fur: bool, is_chan: bool| {
            !visible
                || (from_fur && !show_furniture)
                || (is_chan && level_scale <= 0.001)
                || (origin - camera_pos).length_squared() > max_d2
        };
        for md in &mut self.model_draws {
            md.pool.set_sleeping(check_sleep(
                md.visible,
                md.world_origin,
                md.from_furniture,
                md.is_chandelier,
            ));
        }
        for em in &mut self.quad_emitters {
            em.pool.set_sleeping(check_sleep(
                em.visible,
                em.world_pos,
                em.from_furniture,
                em.is_chandelier,
            ));
        }
        for dd in &mut self.decal_draws {
            dd.pool.set_sleeping(check_sleep(
                dd.visible,
                dd.world_origin,
                dd.from_furniture,
                dd.is_chandelier,
            ));
        }
        if ticks == 0 {
            return;
        }
        for _ in 0..ticks {
            for md in &mut self.model_draws {
                md.pool.step_one_tick(&md.desc);
            }
            for em in &mut self.quad_emitters {
                em.pool.step_one_tick(&em.desc);
            }
            for dd in &mut self.decal_draws {
                dd.pool.step_one_tick(&dd.desc);
            }
        }
    }

    pub fn has_bucket(&self, bucket: ApricotRenderBucket) -> bool {
        self.model_draws.iter().any(|m| m.render_bucket == bucket)
            || self.quad_emitters.iter().any(|q| q.render_bucket == bucket)
            || self
                .decal_draws
                .iter()
                .any(|d| !d.gbuffer_decal && d.render_bucket == bucket)
    }

    pub fn has_gbuffer_decals(&self) -> bool {
        self.decal_draws.iter().any(|d| d.gbuffer_decal)
    }

    pub fn bucket_needs_hdr_copy(&self, bucket: ApricotRenderBucket) -> bool {
        self.model_draws
            .iter()
            .any(|m| m.render_bucket == bucket && m.desc.tc1.use_screen_copy)
            || self
                .quad_emitters
                .iter()
                .any(|q| q.render_bucket == bucket && q.desc.tc1.use_screen_copy)
            || self.decal_draws.iter().any(|d| {
                !d.gbuffer_decal && d.render_bucket == bucket && d.desc.tc1.use_screen_copy
            })
    }

    #[expect(clippy::too_many_arguments, reason = "remediation: carry typed frame inputs through the existing VFX draw path")]
    pub fn render(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        camera_pos: Vec3,
        inv_view: Mat4,
        vp_mat: Mat4,
        proj: Mat4,
        frustum: &Frustum,
        hiz: Option<&HiZOcclusion>,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        reflection_cube_srv: &ID3D11ShaderResourceView,
        adapted_lum_srv: &ID3D11ShaderResourceView,
        scene_lights: &[SceneLight],
        ambient_lin: [f32; 3],
        dir_toward_surface: Vec3,
        dir_col_lin: [f32; 3],
        hdr_scale: f32,
        tm_blend: f32,
        level_scale: f32,
        ds_read_only: &ID3D11DepthStencilState,
        ds_disabled: &ID3D11DepthStencilState,
        rs_cull_back: &ID3D11RasterizerState,
        rs_cull_front: &ID3D11RasterizerState,
        rs_cull_none: &ID3D11RasterizerState,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        elapsed_sec: f32,
        show_furniture: bool,
        legacy_vfx_hlsl: bool,
        bucket_filter: Option<ApricotRenderBucket>,
        dof_lut_override: Option<(&ID3D11ShaderResourceView, f32, f32)>,
    ) -> Result<usize> {
        if legacy_vfx_hlsl {
            return self.render_legacy_hlsl(
                ctx,
                camera_pos,
                inv_view,
                vp_mat,
                frustum,
                hiz,
                cam_near,
                cam_far,
                width,
                height,
                depth_copy_srv,
                adapted_lum_srv,
                hdr_scale,
                tm_blend,
                level_scale,
                ds_read_only,
                rs_cull_none,
                elapsed_sec,
                show_furniture,
                bucket_filter,
            );
        }
        self.render_native_apricot(
            device,
            ctx,
            camera_pos,
            inv_view,
            vp_mat,
            proj,
            frustum,
            hiz,
            cam_near,
            cam_far,
            width,
            height,
            depth_copy_srv,
            hdr_copy_srv,
            reflection_cube_srv,
            adapted_lum_srv,
            scene_lights,
            ambient_lin,
            dir_toward_surface,
            dir_col_lin,
            hdr_scale,
            tm_blend,
            level_scale,
            ds_read_only,
            ds_disabled,
            rs_cull_back,
            rs_cull_front,
            rs_cull_none,
            point_clamp,
            linear_clamp,
            elapsed_sec,
            show_furniture,
            bucket_filter,
            dof_lut_override,
        )
    }

    #[expect(clippy::too_many_arguments, clippy::undocumented_unsafe_blocks, reason = "remediation: isolate the existing G-buffer decal submission and resource bindings")]
    pub fn render_gbuffer_decals(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        camera_pos: Vec3,
        vp_mat: Mat4,
        proj: Mat4,
        frustum: &Frustum,
        hiz: Option<&HiZOcclusion>,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        reflection_cube_srv: &ID3D11ShaderResourceView,
        adapted_lum_srv: &ID3D11ShaderResourceView,
        level_scale: f32,
        ds_disabled: &ID3D11DepthStencilState,
        rs_cull_front: &ID3D11RasterizerState,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        elapsed_sec: f32,
        show_furniture: bool,
    ) -> Result<usize> {
        self.decal_cmd_scratch.clear();
        for (dd_idx, dd) in self.decal_draws.iter().enumerate() {
            if !dd.gbuffer_decal || !dd.visible {
                continue;
            }
            let eff_hiz = if dd.parent_anim_idx.is_some() {
                None
            } else {
                hiz
            };
            if !is_vfx_visible(
                dd.world_origin,
                dd.bound_radius,
                dd.from_furniture,
                dd.is_chandelier,
                dd.render_bucket,
                None,
                show_furniture,
                level_scale,
                camera_pos,
                frustum,
                eff_hiz,
            ) {
                continue;
            }
            let (frame, life_fade) = eval_life_frame(&dd.desc, elapsed_sec, dd.phase);
            let mut tint_rgba = compute_tint_rgba(&dd.desc, dd.tint_rgba, frame, life_fade, true);
            if dd.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let emit_world = eval_emitter_world(dd.base_world, dd.inst_world, &dd.desc, &dd.pool);
            let world_mat = compute_decal_world(&dd.desc, emit_world, dd.scaling_scale, frame);
            let dist_power = eval_dist_power(&dd.desc, &dd.extra.td, frame);
            self.decal_cmd_scratch.push(NativeDecalCmd {
                dd_idx,
                frame,
                world_mat,
                color_sqrt: tint_rgba,
                dist_power,
            });
        }
        if self.decal_cmd_scratch.is_empty() {
            return Ok(0);
        }

        upload_apricot_per_frame_cbs(
            ctx,
            &self.native_apricot,
            vp_mat,
            proj,
            1.0,
            0.0,
            cam_near,
            cam_far,
            None,
        )?;
        unsafe {
            let stride = size_of::<[f32; 4]>() as u32;
            let offset = 0u32;
            ctx.IASetInputLayout(&self.native_apricot.decal_layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native_apricot.decal_vb.clone())),
                Some(&stride),
                Some(&offset),
            );
            ctx.IASetIndexBuffer(&self.native_apricot.decal_ib, DXGI_FORMAT_R16_UINT, 0);
            ctx.RSSetState(rs_cull_front);
            ctx.OMSetDepthStencilState(ds_disabled, 0);
            ctx.OMSetBlendState(&self.bs_gbuffer_decal, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }

        let mut draws = 0usize;
        for idx in 0..self.decal_cmd_scratch.len() {
            let cmd = self.decal_cmd_scratch[idx];
            let dd = &self.decal_draws[cmd.dd_idx];
            let decal_mvp = vp_mat * cmd.world_mat;
            update_cb(
                ctx,
                &self.native_apricot.cb_vs_view_proj,
                &pack_apricot_mat4(decal_mvp),
            )?;
            update_cb(
                ctx,
                &self.native_apricot.cb_ps_view_proj_inv,
                &pack_apricot_mat4(decal_mvp.inverse()),
            )?;
            update_apricot_common_instance_cbs(
                ctx,
                &self.native_apricot,
                &dd.desc,
                cmd.world_mat,
                cmd.frame,
                cmd.color_sqrt,
                cmd.dist_power,
                width,
                height,
                cam_near,
                cam_far,
                true,
            )?;
            update_cb(
                ctx,
                &self.native_apricot.cb_ps_decal_specific,
                &pack_apricot_decal_specific([1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0]),
            )?;
            let req = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
            let (vs_idx, ps_idx) = self
                .native_apricot
                .package_mut(ApricotShpkKind::GBufferDecal)
                .resolve_and_compile(device, ApricotShpkKind::GBufferDecal, req)?;
            let (vs, ps) = self
                .native_apricot
                .package(ApricotShpkKind::GBufferDecal)
                .compiled(vs_idx, ps_idx);
                bind_apricot_shader_and_resources(
                    ctx,
                    &self.native_apricot,
                    vs,
                    ps,
                    &dd.desc,
                    &dd.tc1_srv,
                    &dd.extra,
                    &self.white_srv,
                    &self.flat_dist_srv,
                    &self.flat_normal_srv,
                    depth_copy_srv,
                    hdr_copy_srv,
                    reflection_cube_srv,
                    adapted_lum_srv,
                    None,
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
                );
            unsafe {
                ctx.DrawIndexed(36, 0, 0);
            }
            draws += 1;
        }
        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty_ps));
        }
        Ok(draws)
    }

    #[expect(clippy::too_many_arguments, clippy::too_many_lines, clippy::cognitive_complexity, clippy::undocumented_unsafe_blocks, reason = "remediation: split the existing Apricot submission loops and audit their D3D11 bindings")]
    fn render_native_apricot(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        camera_pos: Vec3,
        inv_view: Mat4,
        vp_mat: Mat4,
        proj: Mat4,
        frustum: &Frustum,
        hiz: Option<&HiZOcclusion>,
        cam_near: f32,
        cam_far: f32,
        width: f32,
        height: f32,
        depth_copy_srv: &ID3D11ShaderResourceView,
        hdr_copy_srv: &ID3D11ShaderResourceView,
        reflection_cube_srv: &ID3D11ShaderResourceView,
        adapted_lum_srv: &ID3D11ShaderResourceView,
        scene_lights: &[SceneLight],
        ambient_lin: [f32; 3],
        dir_toward_surface: Vec3,
        dir_col_lin: [f32; 3],
        hdr_scale: f32,
        tm_blend: f32,
        level_scale: f32,
        ds_read_only: &ID3D11DepthStencilState,
        ds_disabled: &ID3D11DepthStencilState,
        rs_cull_back: &ID3D11RasterizerState,
        rs_cull_front: &ID3D11RasterizerState,
        rs_cull_none: &ID3D11RasterizerState,
        point_clamp: &ID3D11SamplerState,
        linear_clamp: &ID3D11SamplerState,
        elapsed_sec: f32,
        show_furniture: bool,
        bucket_filter: Option<ApricotRenderBucket>,
        dof_lut_override: Option<(&ID3D11ShaderResourceView, f32, f32)>,
    ) -> Result<usize> {
        self.model_cmd_scratch.clear();
        self.powder_verts_scratch.clear();
        self.shape_verts_scratch.clear();
        self.powder_ranges_scratch.clear();
        self.shape_ranges_scratch.clear();
        self.decal_cmd_scratch.clear();

        let cam_right = inv_view.x_axis.truncate().normalize_or(Vec3::X);
        let cam_true_up = inv_view.y_axis.truncate().normalize_or(Vec3::Y);
        let cam_up = cam_true_up.lerp(Vec3::Y, 0.35).normalize_or(Vec3::Y);

        let mut model_evals: Vec<(usize, f32, Mat4, [f32; 4], f32)> =
            Vec::with_capacity(self.model_draws.len().min(64));
        for (md_idx, md) in self.model_draws.iter().enumerate() {
            if model_evals.len() >= MAX_VFX_DRAWS {
                break;
            }
            if !md.visible {
                continue;
            }
            let eff_hiz = if md.parent_anim_idx.is_some() {
                None
            } else {
                hiz
            };
            if !is_vfx_visible(
                md.world_origin,
                md.bound_radius,
                md.from_furniture,
                md.is_chandelier,
                md.render_bucket,
                bucket_filter,
                show_furniture,
                level_scale,
                camera_pos,
                frustum,
                eff_hiz,
            ) {
                continue;
            }
            let (frame, life_fade) = eval_pool_frame_and_fade(
                &md.desc,
                &md.pool,
                md.pool.particles.first(),
                elapsed_sec,
                md.phase,
            );
            let mut tint_rgba = compute_tint_rgba(&md.desc, md.tint_rgba, frame, life_fade, true);
            if md.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let emit_world = eval_emitter_world(md.base_world, md.inst_world, &md.desc, &md.pool);
            let mut world_mat = eval_model_world(
                &md.desc,
                emit_world,
                frame,
                camera_pos,
                cam_right,
                cam_true_up,
            );
            if !md.pool.is_persistent
                && let Some(p0) = md.pool.particles.first()
            {
                world_mat =
                    Mat4::from_translation((emit_world * p0.pos_local.extend(0.0)).truncate())
                        * world_mat;
            }
            let dist_power = eval_dist_power(&md.desc, &md.extra.td, frame);
            model_evals.push((md_idx, frame, world_mat, tint_rgba, dist_power));
        }

        for (em_idx, em) in self.quad_emitters.iter().enumerate() {
            if !em.visible {
                continue;
            }
            let eff_hiz = if em.parent_anim_idx.is_some() {
                None
            } else {
                hiz
            };
            if !is_vfx_visible(
                em.world_pos,
                em.bound_radius,
                em.from_furniture,
                em.is_chandelier,
                em.render_bucket,
                bucket_filter,
                show_furniture,
                level_scale,
                camera_pos,
                frustum,
                eff_hiz,
            ) {
                continue;
            }
            let (frame, life_fade) = eval_life_frame(&em.desc, elapsed_sec, em.phase);
            let mut tint_rgba = compute_tint_rgba(&em.desc, em.tint_rgba, frame, life_fade, false);
            if em.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            let is_shape = is_shape_emitter(em);
            if (em.pool.is_persistent || (is_shape && em.desc.simple.is_none()))
                && tint_rgba[3] <= 0.005
            {
                continue;
            }
            let color_sqrt = tint_rgba;
            let dist_power = eval_dist_power(&em.desc, &em.extra.td, frame);
            let emit_world = eval_emitter_world(em.base_world, em.inst_world, &em.desc, &em.pool);
            let base_sx = (em.desc.scl_curves[0].eval(frame, em.desc.scale[0]).abs()
                * em.inst_scale_x)
                .clamp(0.04, 10.0);
            let base_sy = (em.desc.scl_curves[1].eval(frame, em.desc.scale[1]).abs()
                * em.inst_scale_y)
                .clamp(0.04, 10.0);

            if is_shape {
                let start_vert = self.shape_verts_scratch.len() as u32;
                let particles: &[SimulatedParticle] = &em.pool.particles;
                match em.desc.kind {
                    AvfxParticleKind::Polyline => {
                        for p in particles {
                            emit_polyline_shape_verts(
                                &mut self.shape_verts_scratch,
                                em,
                                p,
                                emit_world,
                                frame,
                                color_sqrt,
                                dist_power,
                                camera_pos,
                                cam_right,
                            );
                        }
                    }
                    AvfxParticleKind::Line => {
                        for p in particles {
                            emit_line_shape_verts(
                                &mut self.shape_verts_scratch,
                                em,
                                p,
                                emit_world,
                                frame,
                                base_sx,
                                color_sqrt,
                                dist_power,
                                camera_pos,
                                cam_right,
                            );
                        }
                    }
                    AvfxParticleKind::Laser => {
                        for p in particles {
                            emit_laser_shape_verts(
                                &mut self.shape_verts_scratch,
                                em,
                                p,
                                emit_world,
                                frame,
                                base_sx,
                                color_sqrt,
                                dist_power,
                                camera_pos,
                                cam_right,
                            );
                        }
                    }
                    AvfxParticleKind::Disc => {
                        emit_disc_shape_verts(
                            &mut self.shape_verts_scratch,
                            em,
                            emit_world,
                            frame,
                            color_sqrt,
                            dist_power,
                        );
                    }
                    _ => {
                        let count = if em.pool.is_persistent {
                            usize::from(em.count)
                        } else {
                            particles.len()
                        };
                        let verts_per_inst = if em.desc.kind == AvfxParticleKind::Windmill {
                            24
                        } else {
                            6
                        };
                        if self.shape_verts_scratch.len() + count * verts_per_inst > MAX_QUAD_VERTS
                        {
                            continue;
                        }
                        if em.pool.is_persistent {
                            let quad_up = if em.desc.kind == AvfxParticleKind::Windmill {
                                cam_true_up
                            } else {
                                cam_up
                            };
                            for sub_i in 0..em.count {
                                let (center, right, up, _spin_z, flicker, sx, sy) =
                                    eval_quad_motion(
                                        em,
                                        sub_i,
                                        frame,
                                        elapsed_sec,
                                        base_sx,
                                        base_sy,
                                        cam_right,
                                        quad_up,
                                    );
                                push_shape_quad(
                                    &mut self.shape_verts_scratch,
                                    &em.desc,
                                    frame,
                                    center,
                                    right,
                                    up,
                                    sx,
                                    sy,
                                    [
                                        color_sqrt[0] * flicker,
                                        color_sqrt[1] * flicker,
                                        color_sqrt[2] * flicker,
                                        color_sqrt[3] * flicker,
                                    ],
                                    dist_power,
                                );
                            }
                        } else {
                            for p in particles {
                                let (p_frame, p_fade, center, right, up, _spin_z, sx, sy) =
                                    eval_sim_particle_quad(
                                        em,
                                        p,
                                        emit_world,
                                        cam_right,
                                        cam_up,
                                    );
                                let mut p_col = compute_particle_tint_rgba(
                                    &em.desc,
                                    em.tint_rgba,
                                    p_frame,
                                    p_fade,
                                    false,
                                );
                                if em.is_chandelier {
                                    p_col[3] *= level_scale;
                                }
                                if p_col[3] <= 0.005 {
                                    continue;
                                }
                                push_shape_quad(
                                    &mut self.shape_verts_scratch,
                                    &em.desc,
                                    p_frame,
                                    center,
                                    right,
                                    up,
                                    sx,
                                    sy,
                                    p_col,
                                    dist_power,
                                );
                            }
                        }
                    }
                }
                let vert_count = self.shape_verts_scratch.len() as u32 - start_vert;
                if vert_count > 0 {
                    self.shape_ranges_scratch.push(NativeQuadRange {
                        em_idx,
                        start_vert,
                        vert_count,
                        frame,
                        color_sqrt,
                        dist_power,
                    });
                }
            } else {
                let count = if em.pool.is_persistent {
                    usize::from(em.count)
                } else {
                    em.pool.particles.len()
                };
                let verts_per_inst = if em.desc.kind == AvfxParticleKind::Windmill {
                    24
                } else {
                    6
                };
                if self.powder_verts_scratch.len() + count * verts_per_inst > MAX_QUAD_VERTS {
                    continue;
                }
                let start_vert = self.powder_verts_scratch.len() as u32;
                if em.pool.is_persistent {
                    let quad_up = if em.desc.kind == AvfxParticleKind::Windmill {
                        cam_true_up
                    } else {
                        cam_up
                    };
                    for sub_i in 0..em.count {
                        let (center, _right, _up, spin_z, flicker, sx, sy) = eval_quad_motion(
                            em,
                            sub_i,
                            frame,
                            elapsed_sec,
                            base_sx,
                            base_sy,
                            cam_right,
                            quad_up,
                        );
                        push_powder_quad(
                            &mut self.powder_verts_scratch,
                            &em.desc,
                            frame,
                            center,
                            spin_z,
                            sx,
                            sy,
                            [
                                color_sqrt[0] * flicker,
                                color_sqrt[1] * flicker,
                                color_sqrt[2] * flicker,
                                color_sqrt[3] * flicker,
                            ],
                        );
                    }
                } else {
                    for p in &em.pool.particles {
                        let (p_frame, p_fade, center, _r, _u, spin_z, sx, sy) =
                            eval_sim_particle_quad(em, p, emit_world, cam_right, cam_up);
                        let mut p_col = compute_particle_tint_rgba(
                            &em.desc,
                            em.tint_rgba,
                            p_frame,
                            p_fade,
                            false,
                        );
                        if em.is_chandelier {
                            p_col[3] *= level_scale;
                        }
                        if p_col[3] <= 0.005 {
                            continue;
                        }
                        push_powder_quad(
                            &mut self.powder_verts_scratch,
                            &em.desc,
                            p_frame,
                            center,
                            spin_z,
                            sx,
                            sy,
                            p_col,
                        );
                    }
                }
                let vert_count = self.powder_verts_scratch.len() as u32 - start_vert;
                if vert_count > 0 {
                    self.powder_ranges_scratch.push(NativeQuadRange {
                        em_idx,
                        start_vert,
                        vert_count,
                        frame,
                        color_sqrt,
                        dist_power,
                    });
                }
            }
        }

        for (dd_idx, dd) in self.decal_draws.iter().enumerate() {
            if dd.gbuffer_decal || !dd.visible {
                continue;
            }
            let eff_hiz = if dd.parent_anim_idx.is_some() {
                None
            } else {
                hiz
            };
            if !is_vfx_visible(
                dd.world_origin,
                dd.bound_radius,
                dd.from_furniture,
                dd.is_chandelier,
                dd.render_bucket,
                bucket_filter,
                show_furniture,
                level_scale,
                camera_pos,
                frustum,
                eff_hiz,
            ) {
                continue;
            }
            let (frame, life_fade) = eval_life_frame(&dd.desc, elapsed_sec, dd.phase);
            let mut tint_rgba = compute_tint_rgba(&dd.desc, dd.tint_rgba, frame, life_fade, true);
            if dd.is_chandelier {
                tint_rgba[3] *= level_scale;
            }
            if tint_rgba[3] <= 0.005 {
                continue;
            }
            let emit_world = eval_emitter_world(dd.base_world, dd.inst_world, &dd.desc, &dd.pool);
            let world_mat = compute_decal_world(&dd.desc, emit_world, dd.scaling_scale, frame);
            let dist_power = eval_dist_power(&dd.desc, &dd.extra.td, frame);
            self.decal_cmd_scratch.push(NativeDecalCmd {
                dd_idx,
                frame,
                world_mat,
                color_sqrt: tint_rgba,
                dist_power,
            });
        }

        if model_evals.is_empty()
            && self.powder_ranges_scratch.is_empty()
            && self.shape_ranges_scratch.is_empty()
            && self.decal_cmd_scratch.is_empty()
        {
            return Ok(0);
        }

        upload_apricot_per_frame_cbs(
            ctx,
            &self.native_apricot,
            vp_mat,
            proj,
            hdr_scale,
            tm_blend,
            cam_near,
            cam_far,
            dof_lut_override.map(|(_, s, r)| (s, r)),
        )?;
        if !self.powder_verts_scratch.is_empty() {
            upload_slice(
                ctx,
                &self.native_apricot.powder_vb,
                &self.powder_verts_scratch,
                MAX_QUAD_VERTS,
            )?;
        }
        if !self.shape_verts_scratch.is_empty() {
            upload_slice(
                ctx,
                &self.native_apricot.shape_vb,
                &self.shape_verts_scratch,
                MAX_QUAD_VERTS,
            )?;
        }

        let alpha_bs = &self.bs_vfx_alpha_pre9;

        unsafe {
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.OMSetDepthStencilState(ds_read_only, 0);
        }
        let mut draws = 0usize;

        // 1. Native Apricot Models (`apricot_model.shpk` / `apricot_lightmodel.shpk`)
        if !model_evals.is_empty() {
            let ambient_sqrt = to_sqrt_rgb3(ambient_lin);
            let dir_col_sqrt_base = to_sqrt_rgb3(dir_col_lin);
            unsafe {
                ctx.IASetInputLayout(&self.native_apricot.model_layout);
            }
            for (md_idx, frame, world_mat, color_sqrt, dist_power) in model_evals {
                let md = &self.model_draws[md_idx];
                let rs = match md.desc.cull_mode {
                    1 => rs_cull_back,
                    2 => rs_cull_front,
                    _ => rs_cull_none,
                };
                let bs = self.select_native_blend_state(md.desc.blend_kind, alpha_bs);
                unsafe {
                    ctx.RSSetState(rs);
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                    let stride = 36u32;
                    let offset = 0u32;
                    ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(md.mesh.native_vb.clone())),
                        Some(&stride),
                        Some(&offset),
                    );
                    ctx.IASetIndexBuffer(&md.mesh.ib, DXGI_FORMAT_R16_UINT, 0);
                }

                update_apricot_common_instance_cbs(
                    ctx,
                    &self.native_apricot,
                    &md.desc,
                    world_mat,
                    frame,
                    color_sqrt,
                    dist_power,
                    width,
                    height,
                    cam_near,
                    cam_far,
                    false,
                )?;
                let world_origin = (world_mat * Vec4::W).truncate();
                let clip = vp_mat * Vec4::new(world_origin.x, world_origin.y, world_origin.z, 1.0);
                let viewport_uv = if clip.w > 1e-4 {
                    [
                        (0.5 + 0.5 * (clip.x / clip.w)).clamp(0.0, 1.0),
                        (0.5 - 0.5 * (clip.y / clip.w)).clamp(0.0, 1.0),
                    ]
                } else {
                    [0.5, 0.5]
                };
                // Retail `apricot_model.shpk PS[2924]`: `lerp(cb4[2], cb4[3], pow(|N.V|, exp))`
                // => `cb4[2]` (`edge_rgba`, |N.V|=0) = ColB (begin), `cb4[3]` (`center_rgba`, |N.V|=1) = ColE (end).
                let fresnel_on = md.desc.fresnel.fresnel_type != 0;
                let fresnel_exp = if fresnel_on {
                    md.desc.fresnel.exp_curve.eval(frame, 1.0).clamp(0.05, 16.0)
                } else {
                    1.0
                };
                let edge_rgba = if fresnel_on {
                    let rgb = md.desc.fresnel.col_begin_rgb.eval(frame, [1.0; 3]);
                    let a = md.desc.fresnel.col_begin_a.eval(frame, 1.0).clamp(0.0, 1.0);
                    [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0), a]
                } else {
                    [1.0; 4]
                };
                let center_rgba = if fresnel_on {
                    let rgb = md.desc.fresnel.col_end_rgb.eval(frame, [1.0; 3]);
                    let a = md.desc.fresnel.col_end_a.eval(frame, 1.0).clamp(0.0, 1.0);
                    [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0), a]
                } else {
                    [1.0; 4]
                };
                update_cb(
                    ctx,
                    &self.native_apricot.cb_ps_model_specific,
                    &pack_apricot_model_specific(
                        camera_pos,
                        fresnel_on,
                        fresnel_exp,
                        edge_rgba,
                        center_rgba,
                        world_origin,
                        viewport_uv,
                    ),
                )?;

                let kind = if md.is_light_model {
                    ApricotShpkKind::LightModel
                } else {
                    ApricotShpkKind::Model
                };
                let (pt0, pt1, pt_cnt) = if !md.is_light_model && md.desc.point_light_enabled {
                    pick_nearest_point_lights(scene_lights, world_origin)
                } else {
                    (None, None, 0)
                };
                if md.is_light_model {
                    let dcol = if md.desc.dir_light_enabled {
                        dir_col_lin
                    } else {
                        [0.0; 3]
                    };
                    update_cb(
                        ctx,
                        &self.native_apricot.cb_ps_shading,
                        &pack_apricot_shading_params(ambient_lin, dcol, dir_toward_surface),
                    )?;
                } else {
                    let dcol_sq = if md.desc.dir_light_enabled {
                        dir_col_sqrt_base
                    } else {
                        [0.0; 3]
                    };
                    update_cb(
                        ctx,
                        &self.native_apricot.cb_ps_model_light,
                        &pack_apricot_model_light_params(
                            ambient_sqrt,
                            dir_toward_surface,
                            dcol_sq,
                            pt0,
                            pt1,
                        ),
                    )?;
                }

                let req = build_apricot_request(
                    &md.desc,
                    &md.extra,
                    md.desc.dir_light_enabled,
                    pt_cnt,
                    false,
                );
                let (vs_idx, ps_idx) = self
                    .native_apricot
                    .package_mut(kind)
                    .resolve_and_compile(device, kind, req)?;
                let (vs, ps) = self.native_apricot.package(kind).compiled(vs_idx, ps_idx);
                bind_apricot_shader_and_resources(
                    ctx,
                    &self.native_apricot,
                    vs,
                    ps,
                    &md.desc,
                    &md.tc1_srv,
                    &md.extra,
                    &self.white_srv,
                    &self.flat_dist_srv,
                    &self.flat_normal_srv,
                    depth_copy_srv,
                    hdr_copy_srv,
                    reflection_cube_srv,
                    adapted_lum_srv,
                    dof_lut_override.map(|(srv, _, _)| srv),
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
                );
                unsafe {
                    ctx.DrawIndexed(md.mesh.index_count, 0, 0);
                }
                draws += 1;
            }
        }

        // 2. Native Apricot Powder (`apricot_powder.shpk`)
        if !self.powder_ranges_scratch.is_empty() {
            let cam_fwd = cam_right.cross(cam_true_up).normalize_or(Vec3::Z);
            let billboard_world = Mat4::from_cols(
                cam_right.extend(0.0),
                cam_true_up.extend(0.0),
                cam_fwd.extend(0.0),
                Vec4::W,
            );
            unsafe {
                let stride = size_of::<ApricotPowderVertex>() as u32;
                let offset = 0u32;
                ctx.IASetInputLayout(&self.native_apricot.powder_layout);
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.native_apricot.powder_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
                ctx.RSSetState(rs_cull_none);
            }
            for i in 0..self.powder_ranges_scratch.len() {
                let range = self.powder_ranges_scratch[i];
                let em = &self.quad_emitters[range.em_idx];
                let bs = self.select_native_blend_state(em.desc.blend_kind, alpha_bs);
                unsafe {
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                }
                update_apricot_common_instance_cbs(
                    ctx,
                    &self.native_apricot,
                    &em.desc,
                    billboard_world,
                    range.frame,
                    [1.0; 4],
                    range.dist_power,
                    width,
                    height,
                    cam_near,
                    cam_far,
                    false,
                )?;
                let req = build_apricot_request(&em.desc, &em.extra, false, 0, false);
                let (vs_idx, ps_idx) = self
                    .native_apricot
                    .package_mut(ApricotShpkKind::Powder)
                    .resolve_and_compile(device, ApricotShpkKind::Powder, req)?;
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Powder)
                    .compiled(vs_idx, ps_idx);
                bind_apricot_shader_and_resources(
                    ctx,
                    &self.native_apricot,
                    vs,
                    ps,
                    &em.desc,
                    &em.tc1_srv,
                    &em.extra,
                    &self.white_srv,
                    &self.flat_dist_srv,
                    &self.flat_normal_srv,
                    depth_copy_srv,
                    hdr_copy_srv,
                    reflection_cube_srv,
                    adapted_lum_srv,
                    dof_lut_override.map(|(srv, _, _)| srv),
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
                );
                unsafe {
                    ctx.Draw(range.vert_count, range.start_vert);
                }
                draws += 1;
            }
        }

        // 3. Native Apricot Shape (`apricot_shape.shpk`)
        if !self.shape_ranges_scratch.is_empty() {
            unsafe {
                let stride = size_of::<ApricotShapeVertex>() as u32;
                let offset = 0u32;
                ctx.IASetInputLayout(&self.native_apricot.shape_layout);
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.native_apricot.shape_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
                ctx.RSSetState(rs_cull_none);
            }
            for i in 0..self.shape_ranges_scratch.len() {
                let range = self.shape_ranges_scratch[i];
                let em = &self.quad_emitters[range.em_idx];
                let bs = self.select_native_blend_state(em.desc.blend_kind, alpha_bs);
                unsafe {
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                }
                update_apricot_common_instance_cbs(
                    ctx,
                    &self.native_apricot,
                    &em.desc,
                    Mat4::IDENTITY,
                    range.frame,
                    [1.0; 4],
                    range.dist_power,
                    width,
                    height,
                    cam_near,
                    cam_far,
                    false,
                )?;
                let req = build_apricot_request(&em.desc, &em.extra, false, 0, true);
                let (vs_idx, ps_idx) = self
                    .native_apricot
                    .package_mut(ApricotShpkKind::Shape)
                    .resolve_and_compile(device, ApricotShpkKind::Shape, req)?;
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Shape)
                    .compiled(vs_idx, ps_idx);
                bind_apricot_shader_and_resources(
                    ctx,
                    &self.native_apricot,
                    vs,
                    ps,
                    &em.desc,
                    &em.tc1_srv,
                    &em.extra,
                    &self.white_srv,
                    &self.flat_dist_srv,
                    &self.flat_normal_srv,
                    depth_copy_srv,
                    hdr_copy_srv,
                    reflection_cube_srv,
                    adapted_lum_srv,
                    dof_lut_override.map(|(srv, _, _)| srv),
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
                );
                unsafe {
                    ctx.Draw(range.vert_count, range.start_vert);
                }
                draws += 1;
            }
        }

        // 4. Native Apricot HDR Decals (`apricot_decal.shpk`)
        if !self.decal_cmd_scratch.is_empty() {
            unsafe {
                let stride = size_of::<[f32; 4]>() as u32;
                let offset = 0u32;
                ctx.IASetInputLayout(&self.native_apricot.decal_layout);
                ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(self.native_apricot.decal_vb.clone())),
                    Some(&stride),
                    Some(&offset),
                );
                ctx.IASetIndexBuffer(&self.native_apricot.decal_ib, DXGI_FORMAT_R16_UINT, 0);
                ctx.RSSetState(rs_cull_front);
                ctx.OMSetDepthStencilState(ds_disabled, 0);
            }
            for i in 0..self.decal_cmd_scratch.len() {
                let cmd = self.decal_cmd_scratch[i];
                let dd = &self.decal_draws[cmd.dd_idx];
                let bs = self.select_native_blend_state(dd.desc.blend_kind, alpha_bs);
                unsafe {
                    ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
                }
                let decal_mvp = vp_mat * cmd.world_mat;
                update_cb(
                    ctx,
                    &self.native_apricot.cb_vs_view_proj,
                    &pack_apricot_mat4(decal_mvp),
                )?;
                update_cb(
                    ctx,
                    &self.native_apricot.cb_ps_view_proj_inv,
                    &pack_apricot_mat4(decal_mvp.inverse()),
                )?;
                update_apricot_common_instance_cbs(
                    ctx,
                    &self.native_apricot,
                    &dd.desc,
                    cmd.world_mat,
                    cmd.frame,
                    cmd.color_sqrt,
                    cmd.dist_power,
                    width,
                    height,
                    cam_near,
                    cam_far,
                    true,
                )?;
                update_cb(
                    ctx,
                    &self.native_apricot.cb_ps_decal_specific,
                    &pack_apricot_decal_specific([1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0]),
                )?;
                let req = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
                let (vs_idx, ps_idx) = self
                    .native_apricot
                    .package_mut(ApricotShpkKind::Decal)
                    .resolve_and_compile(device, ApricotShpkKind::Decal, req)?;
                let (vs, ps) = self
                    .native_apricot
                    .package(ApricotShpkKind::Decal)
                    .compiled(vs_idx, ps_idx);
                bind_apricot_shader_and_resources(
                    ctx,
                    &self.native_apricot,
                    vs,
                    ps,
                    &dd.desc,
                    &dd.tc1_srv,
                    &dd.extra,
                    &self.white_srv,
                    &self.flat_dist_srv,
                    &self.flat_normal_srv,
                    depth_copy_srv,
                    hdr_copy_srv,
                    reflection_cube_srv,
                    adapted_lum_srv,
                    dof_lut_override.map(|(srv, _, _)| srv),
                    &self.samplers,
                    point_clamp,
                    linear_clamp,
                );
                unsafe {
                    ctx.DrawIndexed(36, 0, 0);
                }
                draws += 1;
            }
            unsafe {
                ctx.OMSetDepthStencilState(ds_read_only, 0);
                ctx.RSSetState(rs_cull_none);
            }
        }

        unsafe {
            let empty_ps: [Option<ID3D11ShaderResourceView>; 12] = Default::default();
            ctx.PSSetShaderResources(0, Some(&empty_ps));
        }
        Ok(draws)
    }

    fn select_native_blend_state<'a>(
        &'a self,
        kind: AvfxBlendMode,
        alpha_bs: &'a ID3D11BlendState,
    ) -> &'a ID3D11BlendState {
        match kind {
            AvfxBlendMode::Alpha => alpha_bs,
            AvfxBlendMode::Additive => &self.bs_native_additive,
            AvfxBlendMode::Subtract => &self.bs_native_subtract,
            AvfxBlendMode::Screen => &self.bs_vfx_screen,
            AvfxBlendMode::Multiply => &self.bs_vfx_multiply,
        }
    }

    #[expect(clippy::too_many_arguments, clippy::too_many_lines, clippy::cognitive_complexity, clippy::undocumented_unsafe_blocks, reason = "remediation: isolate legacy HLSL submission and audit its D3D11 bindings")]
    fn render_legacy_hlsl(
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
        let cam_right = inv_view.x_axis.truncate().normalize_or(Vec3::X);
        let cam_true_up = inv_view.y_axis.truncate().normalize_or(Vec3::Y);
        for (md_idx, md) in self.model_draws.iter().enumerate() {
            if self.draw_data_scratch.len() >= MAX_VFX_DRAWS {
                break;
            }
            if let Some(target_bucket) = bucket_filter
                && md.render_bucket != target_bucket
            {
                continue;
            }
            if !md.visible
                || (md.from_furniture && !show_furniture)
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
            if md.parent_anim_idx.is_none()
                && let Some(hz) = hiz
            {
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

            let world_mat = eval_model_world(
                &md.desc,
                md.inst_world,
                frame,
                camera_pos,
                cam_right,
                cam_true_up,
            );

            let mut world_rows = [[0.0f32; 4]; 3];
            write_mat4_rows(&mut world_rows, 0, world_mat, 3);
            let fx = eval_fx_params(&md.desc, &md.extra.tc2, &md.extra.td, frame, true);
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

        let cam_up = cam_true_up.lerp(Vec3::Y, 0.35).normalize_or(Vec3::Y);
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
            if !em.visible
                || (em.from_furniture && !show_furniture)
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
            if em.parent_anim_idx.is_none()
                && let Some(hz) = hiz
            {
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

            let fx = eval_fx_params(&em.desc, &em.extra.tc2, &em.extra.td, frame, false);
            let (fresnel_edge, fresnel_center, fresnel_ctrl) =
                eval_fresnel_params(&em.desc, frame, false);

            let base_sx = (em.desc.scl_curves[0].eval(frame, em.desc.scale[0]).abs()
                * em.inst_scale_x)
                .clamp(0.04, 10.0);
            let base_sy = (em.desc.scl_curves[1].eval(frame, em.desc.scale[1]).abs()
                * em.inst_scale_y)
                .clamp(0.04, 10.0);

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

        let alpha_bs = &self.bs_vfx_alpha_pre9;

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
            let t2_srv = md.extra.tc2.as_ref().unwrap_or(&self.white_srv);
            let td_srv = md.extra.td.as_ref().unwrap_or(&self.flat_dist_srv);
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
                let t2_srv = em.extra.tc2.as_ref().unwrap_or(&self.white_srv);
                let td_srv = em.extra.td.as_ref().unwrap_or(&self.flat_dist_srv);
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

fn compute_tint_rgba_core(
    desc: &AvfxParticleDesc,
    inst_tint: [f32; 4],
    frame: f32,
    life_fade: f32,
    extra_rgb: [f32; 3],
    extra_a: f32,
) -> [f32; 4] {
    let c = desc.col_rgb.eval(frame, desc.color);
    let a_curve = desc.col_a.eval(frame, 1.0).clamp(0.0, 1.0);
    let scla = desc.col_scla.eval(frame, 1.0).clamp(0.0, 8.0);
    let bri = desc.bri_curve.eval(frame, desc.brightness).clamp(0.05, 12.0);
    let (bri_scale, rgb_max) = if desc.additive {
        (bri.clamp(0.05, 6.0), 6.0)
    } else {
        (bri.clamp(0.05, 3.0), 3.0)
    };
    let alpha = (inst_tint[3] * a_curve * extra_a * scla * life_fade).clamp(0.0, 1.0);
    [
        (c[0].max(0.0) * inst_tint[0] * extra_rgb[0].max(0.0) * bri_scale).min(rgb_max),
        (c[1].max(0.0) * inst_tint[1] * extra_rgb[1].max(0.0) * bri_scale).min(rgb_max),
        (c[2].max(0.0) * inst_tint[2] * extra_rgb[2].max(0.0) * bri_scale).min(rgb_max),
        alpha,
    ]
}

fn compute_tint_rgba(
    desc: &AvfxParticleDesc,
    inst_tint: [f32; 4],
    frame: f32,
    life_fade: f32,
    _is_model: bool,
) -> [f32; 4] {
    compute_tint_rgba_core(desc, inst_tint, frame, life_fade, [1.0, 1.0, 1.0], 1.0)
}

pub(crate) fn compute_particle_tint_rgba(
    desc: &AvfxParticleDesc,
    inst_tint: [f32; 4],
    frame: f32,
    life_fade: f32,
    _is_model: bool,
) -> [f32; 4] {
    if let Some(smpl) = &desc.simple {
        let sc = smpl.eval_color(frame);
        compute_tint_rgba_core(desc, inst_tint, frame, 1.0, [sc[0], sc[1], sc[2]], sc[3])
    } else {
        compute_tint_rgba_core(desc, inst_tint, frame, life_fade, [1.0, 1.0, 1.0], 1.0)
    }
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

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn eval_fresnel_params(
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
        // Retail `lerp(edge, center, pow(|N.V|, exp))`: ColB at |N.V|=0 (edge), ColE at |N.V|=1 (center).
        (
            [c_b[0].max(0.0), c_b[1].max(0.0), c_b[2].max(0.0), a_b],
            [c_e[0].max(0.0), c_e[1].max(0.0), c_e[2].max(0.0), a_e],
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
    // SAFETY: The sampler objects and their three binding slots live through the context call.
    unsafe {
        ctx.PSSetSamplers(0, Some(&[Some(s0.clone()), Some(s1.clone()), Some(s2.clone())]));
    }
    *cache = Some(key);
}

#[expect(clippy::too_many_arguments, reason = "remediation: carry typed frame inputs through the existing VFX draw path")]
fn is_vfx_visible(
    origin: Vec3,
    bound_radius: f32,
    from_furniture: bool,
    is_chandelier: bool,
    item_bucket: ApricotRenderBucket,
    bucket_filter: Option<ApricotRenderBucket>,
    show_furniture: bool,
    level_scale: f32,
    camera_pos: Vec3,
    frustum: &Frustum,
    hiz: Option<&HiZOcclusion>,
) -> bool {
    if let Some(target_bucket) = bucket_filter
        && item_bucket != target_bucket
    {
        return false;
    }
    if (from_furniture && !show_furniture) || (is_chandelier && level_scale <= 0.001) {
        return false;
    }
    if (origin - camera_pos).length_squared() > 68.0 * 68.0 {
        return false;
    }
    if !frustum.intersects_sphere(origin, bound_radius) {
        return false;
    }
    if let Some(hz) = hiz {
        let r = Vec3::splat(bound_radius);
        if hz.is_aabb_occluded(origin - r, origin + r, camera_pos) {
            return false;
        }
    }
    true
}

fn eval_emitter_world(
    base_world: Mat4,
    inst_world: Mat4,
    desc: &AvfxParticleDesc,
    pool: &EmitterPoolState,
) -> Mat4 {
    if desc.emit.sub_emitter_depth == 0 {
        base_world
            * eval_emit_transform(
                &desc.emit,
                desc.emit_offset,
                desc.emit_rot,
                desc.emit_scale,
                pool.emitter_age_frames,
            )
    } else {
        inst_world
    }
}

fn eval_pool_frame_and_fade(
    desc: &AvfxParticleDesc,
    pool: &EmitterPoolState,
    p: Option<&SimulatedParticle>,
    elapsed_sec: f32,
    phase: f32,
) -> (f32, f32) {
    if pool.is_persistent {
        return eval_life_frame(desc, elapsed_sec, phase);
    }
    let Some(part) = p else {
        return eval_life_frame(desc, elapsed_sec, phase);
    };
    let frac = (part.age_sec / part.life_sec.max(0.05)).clamp(0.0, 1.0);
    let life_frames = desc.emit_override_life.unwrap_or(desc.life_frames).max(4.0);
    let local = frac * life_frames;
    let fade = (frac * std::f32::consts::PI).sin().max(0.20);
    (local, fade)
}

fn eval_sim_particle_quad(
    em: &VfxQuadEmitter,
    p: &SimulatedParticle,
    emit_world: Mat4,
    cam_right: Vec3,
    cam_up: Vec3,
) -> (f32, f32, Vec3, Vec3, Vec3, f32, f32, f32) {
    let frac = (p.age_sec / p.life_sec.max(0.05)).clamp(0.0, 1.0);
    let (p_frame, p_fade, base_sx, base_sy) = if let Some(smpl) = &em.desc.simple {
        let lf = smpl.life_frames.max(2.0);
        let bs = smpl.eval_scale(frac);
        (frac * lf, 1.0, bs[0] * 2.0, bs[1] * 2.0)
    } else {
        let lf = em
            .desc
            .emit_override_life
            .unwrap_or(em.desc.life_frames)
            .max(4.0);
        let pf = frac * lf;
        (
            pf,
            (frac * std::f32::consts::PI).sin().max(0.20),
            em.desc.scl_curves[0].eval(pf, em.desc.scale[0]).abs(),
            em.desc.scl_curves[1].eval(pf, em.desc.scale[1]).abs(),
        )
    };
    let ptcl_off = eval_ptcl_pos_offset(&em.desc, p_frame);
    let local = p.pos_local + ptcl_off;
    let center = (emit_world * Vec4::new(local.x, local.y, local.z, 1.0)).truncate();
    let sx = (base_sx * em.inst_scale_x * p.scale_mul).clamp(0.02, 10.0);
    let sy = (base_sy * em.inst_scale_y * p.scale_mul).clamp(0.02, 10.0);
    let mut spin_z = 0.0f32;
    let (right, up) = match em.desc.kind {
        AvfxParticleKind::Quad => {
            let rx_e = em.desc.rot_curves[0].eval(p_frame, 0.0) + p.rot.x;
            let ry_e = em.desc.rot_curves[1].eval(p_frame, 0.0) + p.rot.y;
            let rz_e = em.desc.rot_curves[2].eval(p_frame, 0.0) + p.rot.z;
            let q_mat = emit_world * Mat4::from_euler(EulerRot::YXZ, ry_e, rx_e, rz_e);
            (
                q_mat.x_axis.truncate().normalize_or(Vec3::X),
                q_mat.y_axis.truncate().normalize_or(Vec3::Y),
            )
        }
        AvfxParticleKind::Windmill => {
            spin_z = p.rot.z
                + em.desc.rot_curves[2].eval(p_frame, 0.0)
                + em
                    .desc
                    .uv_sets
                    .first()
                    .map(|u| u.rot.eval(p_frame, 0.0))
                    .unwrap_or(0.0);
            let (s, c) = spin_z.sin_cos();
            (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
        }
        _ => {
            if em.desc.simple.is_some() {
                spin_z = p.rot.z;
            }
            (cam_right, cam_up)
        }
    };
    (p_frame, p_fade, center, right, up, spin_z, sx, sy)
}

fn eval_desc_uv_point(
    desc: &AvfxParticleDesc,
    idx: usize,
    frame: f32,
    du: f32,
    dv: f32,
) -> [f32; 2] {
    let mut uv = eval_uv_point(&desc.uv_sets, idx, frame, du, dv);
    if idx == desc.tc1.uv_set
        && let Some(smpl) = &desc.simple
        && (smpl.uv_cell_u > 1 || smpl.uv_cell_v > 1)
    {
        let cu = u32::from(smpl.uv_cell_u.max(1));
        let cv = u32::from(smpl.uv_cell_v.max(1));
        let total = (cu * cv).max(1);
        let cell = ((frame / smpl.uv_interval.max(1.0)).floor().max(0.0) as u32) % total;
        let cx = cell % cu;
        let cy = cell / cu;
        uv[0] = (uv[0] + cx as f32) / cu as f32;
        uv[1] = (uv[1] + cy as f32) / cv as f32;
    }
    uv
}

fn make_shape_vert(
    desc: &AvfxParticleDesc,
    frame: f32,
    p: Vec3,
    col_sqrt: [f32; 4],
    du: f32,
    dv: f32,
    dist_power: f32,
) -> ApricotShapeVertex {
    let u0 = eval_desc_uv_point(desc, 0, frame, du, dv);
    let u1 = eval_desc_uv_point(desc, 1, frame, du, dv);
    let u2 = eval_desc_uv_point(desc, 2, frame, du, dv);
    let u3 = eval_desc_uv_point(desc, 3, frame, du, dv);
    ApricotShapeVertex {
        pos_depth: [p.x, p.y, p.z, desc.depth_offset],
        color_int4: to_int4_scaled(col_sqrt),
        uv0_uv1_int4: to_int4_scaled([u0[0], u0[1], u1[0], u1[1]]),
        uv2_uv3_int4: to_int4_scaled([u2[0], u2[1], u3[0], u3[1]]),
        dist_param: [dist_power, dist_power, 1.0, 0.0],
    }
}

pub(crate) type WindmillQuadrant = ([(f32, f32); 4], [(f32, f32); 4]);

pub(crate) fn windmill_quadrants(mirror: bool) -> [WindmillQuadrant; 4] {
    [
        (
            [(-1.0, 0.0), (0.0, 0.0), (0.0, 1.0), (-1.0, 1.0)],
            [(-0.5, 0.5), (0.5, 0.5), (0.5, -0.5), (-0.5, -0.5)],
        ),
        (
            [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            if mirror {
                [(0.5, 0.5), (-0.5, 0.5), (-0.5, -0.5), (0.5, -0.5)]
            } else {
                [(0.5, 0.5), (0.5, -0.5), (-0.5, -0.5), (-0.5, 0.5)]
            },
        ),
        (
            [(0.0, -1.0), (1.0, -1.0), (1.0, 0.0), (0.0, 0.0)],
            [(0.5, -0.5), (-0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)],
        ),
        (
            [(-1.0, -1.0), (0.0, -1.0), (0.0, 0.0), (-1.0, 0.0)],
            if mirror {
                [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
            } else {
                [(-0.5, -0.5), (-0.5, 0.5), (0.5, 0.5), (0.5, -0.5)]
            },
        ),
    ]
}

#[expect(clippy::too_many_arguments, reason = "remediation: group the existing per-shape geometry inputs")]
fn push_shape_quad(
    out: &mut Vec<ApricotShapeVertex>,
    desc: &AvfxParticleDesc,
    frame: f32,
    center: Vec3,
    right: Vec3,
    up: Vec3,
    sx: f32,
    sy: f32,
    col_sqrt: [f32; 4],
    dist_power: f32,
) {
    let hx = right * (sx * 0.5);
    let hy = up * (sy * 0.5);
    if desc.kind == AvfxParticleKind::Windmill {
        for (p_fracs, uvs) in windmill_quadrants(desc.windmill_uv_type == 1) {
            let mk_v = |k: usize| {
                let (fx, fy) = p_fracs[k];
                let (du, dv) = uvs[k];
                make_shape_vert(
                    desc,
                    frame,
                    center + hx * fx + hy * fy,
                    col_sqrt,
                    du,
                    dv,
                    dist_power,
                )
            };
            let v0 = mk_v(0);
            let v1 = mk_v(1);
            let v2 = mk_v(2);
            let v3 = mk_v(3);
            out.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
        }
        return;
    }
    let a = make_shape_vert(desc, frame, center - hx - hy, col_sqrt, -0.5, 0.5, dist_power);
    let b = make_shape_vert(desc, frame, center + hx - hy, col_sqrt, 0.5, 0.5, dist_power);
    let c = make_shape_vert(desc, frame, center + hx + hy, col_sqrt, 0.5, -0.5, dist_power);
    let d = make_shape_vert(desc, frame, center - hx + hy, col_sqrt, -0.5, -0.5, dist_power);
    out.extend_from_slice(&[a, b, c, a, c, d]);
}

#[expect(clippy::too_many_arguments, reason = "remediation: group the existing per-shape geometry inputs")]
fn push_powder_quad(
    out: &mut Vec<ApricotPowderVertex>,
    desc: &AvfxParticleDesc,
    frame: f32,
    center: Vec3,
    spin_z: f32,
    sx: f32,
    sy: f32,
    col_sqrt: [f32; 4],
) {
    let hx = sx * 0.5;
    let hy = sy * 0.5;
    let vcol = to_int4_scaled(col_sqrt);
    let wc = center.to_array();
    let rot_xyz = [0.0, 0.0, spin_z];
    let mk_v = |lx: f32, ly: f32, du: f32, dv: f32| ApricotPowderVertex {
        local_pos: [lx, ly, desc.depth_offset],
        rot_xyz,
        world_center: wc,
        uv: eval_desc_uv_point(desc, desc.tc1.uv_set, frame, du, dv),
        color_int4: vcol,
    };
    if desc.kind == AvfxParticleKind::Windmill {
        for (p_fracs, uvs) in windmill_quadrants(desc.windmill_uv_type == 1) {
            let v0 = mk_v(p_fracs[0].0 * hx, p_fracs[0].1 * hy, uvs[0].0, uvs[0].1);
            let v1 = mk_v(p_fracs[1].0 * hx, p_fracs[1].1 * hy, uvs[1].0, uvs[1].1);
            let v2 = mk_v(p_fracs[2].0 * hx, p_fracs[2].1 * hy, uvs[2].0, uvs[2].1);
            let v3 = mk_v(p_fracs[3].0 * hx, p_fracs[3].1 * hy, uvs[3].0, uvs[3].1);
            out.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
        }
        return;
    }
    let v0 = mk_v(-hx, -hy, -0.5, 0.5);
    let v1 = mk_v(hx, -hy, 0.5, 0.5);
    let v2 = mk_v(hx, hy, 0.5, -0.5);
    let v3 = mk_v(-hx, hy, -0.5, -0.5);
    out.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
}

fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn eval_ribbon_endpoints(desc: &AvfxParticleDesc, frame: f32, base_col: [f32; 4]) -> ([f32; 4], [f32; 4]) {
    let cb = desc.geom.col_begin_rgb.eval(frame, [1.0; 3]);
    let ab = desc.geom.col_begin_a.eval(frame, 1.0).clamp(0.0, 1.0);
    let ce = desc.geom.col_end_rgb.eval(frame, [1.0; 3]);
    let ae = desc.geom.col_end_a.eval(frame, 1.0).clamp(0.0, 1.0);
    (
        [
            base_col[0] * cb[0].max(0.0),
            base_col[1] * cb[1].max(0.0),
            base_col[2] * cb[2].max(0.0),
            base_col[3] * ab,
        ],
        [
            base_col[0] * ce[0].max(0.0),
            base_col[1] * ce[1].max(0.0),
            base_col[2] * ce[2].max(0.0),
            base_col[3] * ae,
        ],
    )
}

#[expect(clippy::too_many_arguments, reason = "remediation: group the existing per-shape geometry inputs")]
fn emit_polyline_shape_verts(
    out: &mut Vec<ApricotShapeVertex>,
    em: &VfxQuadEmitter,
    p: &SimulatedParticle,
    emit_world: Mat4,
    frame: f32,
    base_col: [f32; 4],
    dist_power: f32,
    camera_pos: Vec3,
    cam_right: Vec3,
) {
    let g = &em.desc.geom;
    let axis_scale = em.inst_scale_x.max(em.inst_scale_y).clamp(0.05, 4.0);
    let base_w = (g.width.eval(frame, 0.14).abs() * axis_scale).clamp(0.015, 2.0);
    let wb = g.width_begin.eval(frame, 1.0).abs().clamp(0.0, 4.0);
    let wc = g.width_center.eval(frame, 1.0).abs().clamp(0.0, 4.0);
    let we = g.width_end.eval(frame, 0.2).abs().clamp(0.0, 4.0);
    let (col_b, col_e) = eval_ribbon_endpoints(&em.desc, frame, base_col);

    let trail_world = if em.desc.emit.sub_emitter_depth == 0 {
        em.base_world
    } else {
        em.inst_world
    };
    let mut pts: Vec<Vec3> = Vec::with_capacity(p.trail.len().max(4));
    for &lp in &p.trail {
        pts.push((trail_world * Vec4::new(lp.x, lp.y, lp.z, 1.0)).truncate());
    }
    let arc_len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if pts.len() < 2 || arc_len < 1e-3 {
        let len = (g.length.eval(frame, 0.75).abs() * axis_scale).clamp(0.1, 4.0);
        let head = (emit_world * Vec4::new(p.pos_local.x, p.pos_local.y, p.pos_local.z, 1.0))
            .truncate();
        let dir_l = if p.vel_local.length_squared() > 1e-4 {
            p.vel_local.normalize()
        } else {
            Vec3::Y
        };
        let dir_w = (emit_world * dir_l.extend(0.0))
            .truncate()
            .normalize_or(Vec3::Y);
        pts.clear();
        for k in 0..4 {
            let t = k as f32 / 3.0;
            pts.push(head - dir_w * (len * (1.0 - t)));
        }
    }
    let segs = pts.len() - 1;
    if out.len() + segs * 6 > MAX_QUAD_VERTS {
        return;
    }

    let sample_node = |idx: usize| -> (Vec3, Vec3, f32, [f32; 4]) {
        let pos = pts[idx];
        let prev = pts[idx.saturating_sub(1)];
        let next = pts[(idx + 1).min(pts.len() - 1)];
        let tangent = (next - prev).normalize_or(Vec3::Y);
        let to_cam = (camera_pos - pos).normalize_or(Vec3::Z);
        let side = tangent.cross(to_cam).normalize_or(cam_right);
        let t = idx as f32 / (pts.len() - 1) as f32;
        let taper = if t < 0.5 {
            wb + (wc - wb) * (t * 2.0)
        } else {
            wc + (we - wc) * ((t - 0.5) * 2.0)
        };
        let half_w = (base_w * taper * 0.5).max(0.005);
        (pos - side * half_w, pos + side * half_w, t, lerp_rgba(col_b, col_e, t))
    };

    let (mut l0, mut r0, mut t0, mut c0) = sample_node(0);
    for idx in 1..pts.len() {
        let (l1, r1, t1, c1) = sample_node(idx);
        let a = make_shape_vert(&em.desc, frame, l0, c0, t0 - 0.5, -0.5, dist_power);
        let b = make_shape_vert(&em.desc, frame, r0, c0, t0 - 0.5, 0.5, dist_power);
        let c = make_shape_vert(&em.desc, frame, r1, c1, t1 - 0.5, 0.5, dist_power);
        let d = make_shape_vert(&em.desc, frame, l1, c1, t1 - 0.5, -0.5, dist_power);
        out.extend_from_slice(&[a, b, c, a, c, d]);
        l0 = l1;
        r0 = r1;
        t0 = t1;
        c0 = c1;
    }
}

#[expect(clippy::too_many_arguments, reason = "remediation: group the existing per-shape geometry inputs")]
fn emit_line_shape_verts(
    out: &mut Vec<ApricotShapeVertex>,
    em: &VfxQuadEmitter,
    p: &SimulatedParticle,
    emit_world: Mat4,
    frame: f32,
    base_sx: f32,
    base_col: [f32; 4],
    dist_power: f32,
    camera_pos: Vec3,
    cam_right: Vec3,
) {
    if out.len() + 6 > MAX_QUAD_VERTS {
        return;
    }
    let ptcl_off = eval_ptcl_pos_offset(&em.desc, frame);
    let lp0 = p.pos_local + ptcl_off;
    let p0 = (emit_world * Vec4::new(lp0.x, lp0.y, lp0.z, 1.0)).truncate();
    let dir_l = if p.vel_local.length_squared() > 1e-4 {
        p.vel_local.normalize()
    } else {
        Vec3::Y
    };
    let dir_w = (emit_world * dir_l.extend(0.0))
        .truncate()
        .normalize_or(Vec3::Y);
    let len = (em.desc.geom.length.eval(frame, 0.55).abs() * em.inst_scale_y).clamp(0.05, 6.0);
    let p1 = p0 + dir_w * len;
    let side = dir_w
        .cross((camera_pos - p0).normalize_or(Vec3::Z))
        .normalize_or(cam_right)
        * (base_sx * 0.35).max(0.01);
    let (col_b, col_e) = eval_ribbon_endpoints(&em.desc, frame, base_col);
    let a = make_shape_vert(&em.desc, frame, p0 - side, col_b, -0.5, -0.5, dist_power);
    let b = make_shape_vert(&em.desc, frame, p0 + side, col_b, -0.5, 0.5, dist_power);
    let c = make_shape_vert(&em.desc, frame, p1 + side, col_e, 0.5, 0.5, dist_power);
    let d = make_shape_vert(&em.desc, frame, p1 - side, col_e, 0.5, -0.5, dist_power);
    out.extend_from_slice(&[a, b, c, a, c, d]);
}

#[expect(clippy::too_many_arguments, reason = "remediation: group the existing per-shape geometry inputs")]
fn emit_laser_shape_verts(
    out: &mut Vec<ApricotShapeVertex>,
    em: &VfxQuadEmitter,
    p: &SimulatedParticle,
    emit_world: Mat4,
    frame: f32,
    base_sx: f32,
    base_col: [f32; 4],
    dist_power: f32,
    camera_pos: Vec3,
    cam_right: Vec3,
) {
    if out.len() + 6 > MAX_QUAD_VERTS {
        return;
    }
    let ptcl_off = eval_ptcl_pos_offset(&em.desc, frame);
    let lp0 = p.pos_local + ptcl_off;
    let p0 = (emit_world * Vec4::new(lp0.x, lp0.y, lp0.z, 1.0)).truncate();
    let beam_dir = emit_world.y_axis.truncate().normalize_or(Vec3::Y);
    let len = (em.desc.geom.length.eval(frame, 1.0).abs() * em.inst_scale_y).clamp(0.08, 8.0);
    let hw = (em.desc.geom.width.eval(frame, base_sx).abs() * em.inst_scale_x * 0.5).clamp(0.01, 1.5);
    let p1 = p0 + beam_dir * len;
    let side = beam_dir
        .cross((camera_pos - p0).normalize_or(Vec3::Z))
        .normalize_or(cam_right)
        * hw;
    let a = make_shape_vert(&em.desc, frame, p0 - side, base_col, -0.5, 0.5, dist_power);
    let b = make_shape_vert(&em.desc, frame, p0 + side, base_col, 0.5, 0.5, dist_power);
    let c = make_shape_vert(&em.desc, frame, p1 + side, base_col, 0.5, -0.5, dist_power);
    let d = make_shape_vert(&em.desc, frame, p1 - side, base_col, -0.5, -0.5, dist_power);
    out.extend_from_slice(&[a, b, c, a, c, d]);
}

fn emit_disc_shape_verts(
    out: &mut Vec<ApricotShapeVertex>,
    em: &VfxQuadEmitter,
    emit_world: Mat4,
    frame: f32,
    base_col: [f32; 4],
    dist_power: f32,
) {
    let g = &em.desc.geom;
    let segs = usize::from(g.disc_parts_v.clamp(6, 32));
    if out.len() + segs * 6 > MAX_QUAD_VERTS {
        return;
    }
    let sweep = g.disc_angle.eval(frame, std::f32::consts::TAU).clamp(0.1, std::f32::consts::TAU);
    let axis_scale = em.inst_scale_x.max(em.inst_scale_y).clamp(0.05, 4.0);
    let r_in = (g.disc_radius_begin.eval(frame, 0.12).abs() * axis_scale).clamp(0.02, 4.0);
    let wb = g.width_begin.eval(frame, 0.25).abs() * axis_scale;
    let r_out = (g.disc_radius_end.eval(frame, r_in + wb).abs() * axis_scale)
        .max(r_in + 0.03)
        .clamp(0.05, 6.0);
    let h_in = (g.disc_hbi.eval(frame, 0.0) + g.disc_hei.eval(frame, 0.0)) * 0.5;
    let h_out = g.disc_hbo.eval(frame, 0.0);
    let (col_in, col_out) = eval_ribbon_endpoints(&em.desc, frame, base_col);
    let center_local = eval_ptcl_pos_offset(&em.desc, frame);

    let pt = |u: f32, rad: f32, h: f32| -> Vec3 {
        let ang = (u - 0.5) * sweep;
        let (s, c) = ang.sin_cos();
        let lp = center_local + Vec3::new(c * rad, h, s * rad);
        (emit_world * Vec4::new(lp.x, lp.y, lp.z, 1.0)).truncate()
    };

    for s in 0..segs {
        let u0 = s as f32 / segs as f32;
        let u1 = (s + 1) as f32 / segs as f32;
        let i0 = make_shape_vert(&em.desc, frame, pt(u0, r_in, h_in), col_in, u0 - 0.5, 0.5, dist_power);
        let o0 = make_shape_vert(&em.desc, frame, pt(u0, r_out, h_out), col_out, u0 - 0.5, -0.5, dist_power);
        let o1 = make_shape_vert(&em.desc, frame, pt(u1, r_out, h_out), col_out, u1 - 0.5, -0.5, dist_power);
        let i1 = make_shape_vert(&em.desc, frame, pt(u1, r_in, h_in), col_in, u1 - 0.5, 0.5, dist_power);
        out.extend_from_slice(&[i0, o0, o1, i0, o1, i1]);
    }
}

fn eval_model_world(
    desc: &AvfxParticleDesc,
    inst_world: Mat4,
    frame: f32,
    camera_pos: Vec3,
    cam_right: Vec3,
    cam_true_up: Vec3,
) -> Mat4 {
    let px = desc.pos_curves[0].eval(frame, 0.0);
    let py = desc.pos_curves[1].eval(frame, 0.0);
    let pz = desc.pos_curves[2].eval(frame, 0.0);
    let rx = desc.rot_curves[0].eval(frame, 0.0);
    let ry = desc.rot_curves[1].eval(frame, 0.0);
    let rz = desc.rot_curves[2].eval(frame, 0.0);
    let sx = desc.scl_curves[0].eval(frame, 1.0).abs().clamp(0.02, 8.0);
    let sy = desc.scl_curves[1].eval(frame, 1.0).abs().clamp(0.02, 8.0);
    let sz = desc.scl_curves[2].eval(frame, 1.0).abs().clamp(0.02, 8.0);
    match desc.rot_base_dir {
        4 | 6 | 10 => {
            let origin = (inst_world * Vec4::new(px, py, pz, 1.0)).truncate();
            let psx = inst_world.x_axis.truncate().length().max(1e-4);
            let psy = inst_world.y_axis.truncate().length().max(1e-4);
            let psz = inst_world.z_axis.truncate().length().max(1e-4);
            let (x_axis, y_axis, z_axis) = if desc.rot_base_dir == 4 {
                let to_cam = camera_pos - origin;
                let z = Vec3::new(to_cam.x, 0.0, to_cam.z).normalize_or(Vec3::Z);
                let y = Vec3::Y;
                let x = y.cross(z).normalize_or(Vec3::X);
                (x, y, z)
            } else {
                let z = (camera_pos - origin)
                    .normalize_or(cam_right.cross(cam_true_up).normalize_or(Vec3::Z));
                let x = cam_true_up.cross(z).normalize_or(cam_right);
                let y = z.cross(x).normalize_or(cam_true_up);
                (x, y, z)
            };
            let bb_rot = Mat4::from_cols(
                x_axis.extend(0.0),
                y_axis.extend(0.0),
                z_axis.extend(0.0),
                Vec4::W,
            );
            Mat4::from_translation(origin)
                * bb_rot
                * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
                * Mat4::from_scale(Vec3::new(psx * sx, psy * sy, psz * sz))
        }
        _ => {
            let local_mat = Mat4::from_translation(Vec3::new(px, py, pz))
                * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
                * Mat4::from_scale(Vec3::new(sx, sy, sz));
            inst_world * local_mat
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "remediation: group the existing per-shape geometry inputs")]
fn eval_quad_motion(
    em: &VfxQuadEmitter,
    sub_i: u8,
    frame: f32,
    elapsed_sec: f32,
    base_sx: f32,
    base_sy: f32,
    cam_right: Vec3,
    cam_up: Vec3,
) -> (Vec3, Vec3, Vec3, f32, f32, f32, f32) {
    let p = em.phase + f32::from(sub_i) * 1.91;
    let steady_windmill = em.count == 1 && em.desc.kind == AvfxParticleKind::Windmill;
    let flicker = if steady_windmill {
        1.0
    } else if em.count == 1 {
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
    } else if steady_windmill {
        Vec3::ZERO
    } else {
        Vec3::new(0.0, (elapsed_sec * 4.2 + p).sin() * base_sy * 0.03, 0.0)
    };
    let center = em.world_pos + drift;
    let mut spin_z = 0.0f32;
    let (right, up) = match em.desc.kind {
        AvfxParticleKind::Quad => {
            let rx_e = em.desc.rot_curves[0].eval(frame, 0.0);
            let ry_e = em.desc.rot_curves[1].eval(frame, 0.0);
            let rz_e = em.desc.rot_curves[2].eval(frame, 0.0);
            let q_mat = em.inst_world * Mat4::from_euler(EulerRot::YXZ, ry_e, rx_e, rz_e);
            (
                q_mat.x_axis.truncate().normalize_or(Vec3::X),
                q_mat.y_axis.truncate().normalize_or(Vec3::Y),
            )
        }
        AvfxParticleKind::Windmill => {
            spin_z = em.desc.rot_curves[2].eval(frame, 0.0)
                + em
                    .desc
                    .uv_sets
                    .first()
                    .map(|u| u.rot.eval(frame, 0.0))
                    .unwrap_or(0.0);
            let (s, c) = spin_z.sin_cos();
            (cam_right * c + cam_up * s, cam_up * c - cam_right * s)
        }
        _ => (cam_right, cam_up),
    };
    let sx = base_sx * (0.95 + 0.05 * flicker);
    let sy = base_sy * flicker;
    (center, right, up, spin_z, flicker, sx, sy)
}

fn eval_uv_point(uv_sets: &[AvfxUvSet], idx: usize, frame: f32, du: f32, dv: f32) -> [f32; 2] {
    let Some(uv) = uv_sets.get(idx) else {
        return [du + 0.5, dv + 0.5];
    };
    let sx = uv.scale_x.eval(frame, 1.0);
    let sy = uv.scale_y.eval(frame, 1.0);
    let ox = uv.scroll_x.eval(frame, 0.0);
    let oy = uv.scroll_y.eval(frame, 0.0);
    let rot = uv.rot.eval(frame, 0.0);
    let (sin_r, cos_r) = rot.sin_cos();
    let x = du * sx;
    let y = dv * sy;
    [
        cos_r * x - sin_r * y + 0.5 + ox,
        sin_r * x + cos_r * y + 0.5 + oy,
    ]
}

fn is_shape_emitter(em: &VfxQuadEmitter) -> bool {
    matches!(
        em.desc.kind,
        AvfxParticleKind::Quad
            | AvfxParticleKind::Line
            | AvfxParticleKind::Laser
            | AvfxParticleKind::Polyline
            | AvfxParticleKind::Disc
    ) || (em.desc.tc2.enabled && em.extra.tc2.is_some())
        || (em.desc.tc3.enabled && em.extra.tc3.is_some())
        || (em.desc.tc4.enabled && em.extra.tc4.is_some())
        || (em.desc.td.enabled && em.extra.td.is_some())
        || (em.desc.tp.enabled && em.extra.tp.is_some())
        || em.desc.tc1.use_screen_copy
}

fn eval_dist_power(
    desc: &AvfxParticleDesc,
    td_srv: &Option<ID3D11ShaderResourceView>,
    frame: f32,
) -> f32 {
    if desc.td.enabled && td_srv.is_some() {
        (desc.td.power.eval(frame, 0.08).abs() * 0.18).clamp(0.0, 0.35)
    } else {
        0.0
    }
}

fn to_sqrt_rgb3(rgb: [f32; 3]) -> [f32; 3] {
    [
        rgb[0].max(0.0).sqrt(),
        rgb[1].max(0.0).sqrt(),
        rgb[2].max(0.0).sqrt(),
    ]
}

fn to_int4_scaled(c: [f32; 4]) -> [i32; 4] {
    [
        (c[0] * 1000.0).round() as i32,
        (c[1] * 1000.0).round() as i32,
        (c[2] * 1000.0).round() as i32,
        (c[3] * 1000.0).round() as i32,
    ]
}

fn compute_decal_world(
    desc: &AvfxParticleDesc,
    emit_world: Mat4,
    scaling_scale: f32,
    frame: f32,
) -> Mat4 {
    let px = desc.pos_curves[0].eval(frame, 0.0);
    let py = desc.pos_curves[1].eval(frame, 0.0);
    let pz = desc.pos_curves[2].eval(frame, 0.0);
    let rx = desc.rot_curves[0].eval(frame, 0.0);
    let ry = desc.rot_curves[1].eval(frame, 0.0);
    let rz = desc.rot_curves[2].eval(frame, 0.0);
    let sx = desc.scl_curves[0].eval(frame, desc.scale[0]).abs().clamp(0.05, 16.0)
        * scaling_scale;
    let sy = desc.scl_curves[1].eval(frame, desc.scale[1]).abs().clamp(0.05, 16.0)
        * scaling_scale;
    let sz = desc
        .scl_curves[2]
        .eval(frame, desc.scale[0].max(desc.scale[1]))
        .abs()
        .clamp(0.05, 16.0)
        * scaling_scale;
    let local_mat = Mat4::from_translation(Vec3::new(px, py, pz))
        * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
        * Mat4::from_scale(Vec3::new(sx, sy, sz));
    emit_world * local_mat
}

fn update_cb<T: bytemuck::Pod>(
    ctx: &ID3D11DeviceContext,
    cb: &ID3D11Buffer,
    val: &T,
) -> Result<()> {
    update_dynamic_buffer(ctx, cb, bytemuck::bytes_of(val))
}

#[expect(clippy::too_many_arguments, reason = "remediation: carry typed frame inputs through the existing VFX draw path")]
fn upload_apricot_per_frame_cbs(
    ctx: &ID3D11DeviceContext,
    native: &NativeApricotShaders,
    vp_mat: Mat4,
    proj: Mat4,
    hdr_scale: f32,
    tm_blend: f32,
    cam_near: f32,
    cam_far: f32,
    dof_lut_range: Option<(f32, f32)>,
) -> Result<()> {
    update_cb(ctx, &native.cb_vs_view_proj, &pack_apricot_mat4(vp_mat))?;
    update_cb(
        ctx,
        &native.cb_vs_proj_inv,
        &pack_apricot_mat4(proj.inverse()),
    )?;
    update_cb(
        ctx,
        &native.cb_ps_view_proj_inv,
        &pack_apricot_mat4(vp_mat.inverse()),
    )?;
    update_cb(
        ctx,
        &native.cb_ps_tonemap,
        &pack_apricot_tonemap_param(tm_blend, 1.0, hdr_scale),
    )?;
    let (lut_start_z, inv_range) =
        dof_lut_range.unwrap_or((cam_near, 1.0 / (cam_far - cam_near).max(1.0)));
    update_cb(
        ctx,
        &native.cb_ps_dof_coc,
        &pack_apricot_dof_coc_param(lut_start_z, inv_range),
    )?;
    Ok(())
}

#[expect(clippy::too_many_arguments, reason = "remediation: carry typed frame inputs through the existing VFX draw path")]
fn update_apricot_common_instance_cbs(
    ctx: &ID3D11DeviceContext,
    native: &NativeApricotShaders,
    desc: &AvfxParticleDesc,
    world: Mat4,
    frame: f32,
    color_sqrt: [f32; 4],
    dist_power: f32,
    width: f32,
    height: f32,
    cam_near: f32,
    cam_far: f32,
    decal_centered: bool,
) -> Result<()> {
    update_cb(
        ctx,
        &native.cb_vs_per_instance,
        &pack_apricot_per_instance(world, desc.depth_offset, color_sqrt),
    )?;
    let calc_color = if desc.tc1.color_op != 0 || desc.tc1.use_screen_copy {
        1.0
    } else {
        0.0
    };
    let calc_alpha = if desc.tc1.use_screen_copy {
        0.0
    } else if desc.tc1.alpha_op != 0 || desc.tc1.color_to_alpha {
        1.0
    } else {
        0.0
    };
    let apply_tm = if desc.apply_tonemap { 1.0 } else { 0.0 };
    let blend_state_type = match desc.blend_kind {
        AvfxBlendMode::Alpha => 0.0,
        AvfxBlendMode::Subtract => -1.0,
        AvfxBlendMode::Additive | AvfxBlendMode::Screen | AvfxBlendMode::Multiply => 1.0,
    };
    let fresnel_axis_mod = if desc.fresnel.fresnel_type != 0 {
        1.0
    } else {
        0.0
    };
    update_cb(
        ctx,
        &native.cb_ps_instance_extra,
        &pack_apricot_instance_extra(
            fresnel_axis_mod,
            calc_color,
            calc_alpha,
            apply_tm,
            blend_state_type,
        ),
    )?;
    let modulate_rgba = if decal_centered {
        color_sqrt
    } else {
        [1.0, 1.0, 1.0, 1.0]
    };
    update_cb(
        ctx,
        &native.cb_ps_document,
        &pack_apricot_document_params(
            width,
            height,
            0.25,
            modulate_rgba,
            [0.0, 0.0, 0.0, 0.0],
            [cam_near, cam_far, 0.0, 1.0],
        ),
    )?;
    let palette_offset = if desc.tp.enabled {
        desc.tp.offset.eval(frame, 0.0)
    } else {
        0.0
    };
    let reflection_rate = if desc.tr.enabled {
        desc.tr.rate.eval(frame, 0.5).clamp(0.0, 4.0)
    } else {
        0.0
    };
    let normal_power = if desc.tn.enabled {
        desc.tn.power.eval(frame, 1.0).clamp(0.0, 4.0)
    } else {
        1.0
    };
    update_cb(
        ctx,
        &native.cb_ps_parameters,
        &pack_apricot_ps_parameters(dist_power, palette_offset, reflection_rate, normal_power),
    )?;
    update_cb(
        ctx,
        &native.cb_ps_uv_transform,
        &pack_apricot_uv_transform(
            &desc.uv_sets,
            frame,
            desc.tc1.use_screen_copy,
            decal_centered,
        ),
    )?;
    Ok(())
}

type ApricotPointLight = (Vec3, [f32; 3], f32);

fn pick_nearest_point_lights(
    scene_lights: &[SceneLight],
    origin: Vec3,
) -> (Option<ApricotPointLight>, Option<ApricotPointLight>, u8) {
    let mut best0: Option<(f32, Vec3, [f32; 3], f32)> = None;
    let mut best1: Option<(f32, Vec3, [f32; 3], f32)> = None;
    for l in scene_lights {
        if !l.visible || !matches!(l.shape, SceneLightShape::Point | SceneLightShape::Spot) {
            continue;
        }
        let max_d = l.effective_range + 4.0;
        let d2 = (l.position - origin).length_squared();
        if d2 > max_d * max_d {
            continue;
        }
        let col_sq = [
            (l.color_linear[0] * l.intensity).max(0.0).sqrt(),
            (l.color_linear[1] * l.intensity).max(0.0).sqrt(),
            (l.color_linear[2] * l.intensity).max(0.0).sqrt(),
        ];
        let cand = (d2, l.position, col_sq, l.effective_range);
        if best0.is_none_or(|b| d2 < b.0) {
            best1 = best0;
            best0 = Some(cand);
        } else if best1.is_none_or(|b| d2 < b.0) {
            best1 = Some(cand);
        }
    }
    let cnt = u8::from(best0.is_some()) + u8::from(best1.is_some());
    (
        best0.map(|x| (x.1, x.2, x.3)),
        best1.map(|x| (x.1, x.2, x.3)),
        cnt,
    )
}

fn build_apricot_request(
    desc: &AvfxParticleDesc,
    extra: &VfxExtraTexSrvs,
    dir_light: bool,
    point_light_count: u8,
    uv_scale_1000: bool,
) -> ApricotSceneRequest {
    let blend_enc = match desc.blend_kind {
        AvfxBlendMode::Screen => 1,
        AvfxBlendMode::Multiply => 2,
        AvfxBlendMode::Alpha | AvfxBlendMode::Additive | AvfxBlendMode::Subtract => 0,
    };
    let tc2_on = desc.tc2.enabled && extra.tc2.is_some();
    let tc3_on = desc.tc3.enabled && extra.tc3.is_some();
    let tc4_on = desc.tc4.enabled && extra.tc4.is_some();
    let dist_on = desc.td.enabled
        && extra.td.is_some()
        && (desc.td.affect_t1 || desc.td.affect_t2 || desc.td.affect_t3 || desc.td.affect_t4);
    ApricotSceneRequest {
        blend_enc,
        soft_particle: desc.soft_particle,
        color1_en: !desc.texture_path.is_empty(),
        color1_uv: desc.tc1.uv_set.min(3) as u8,
        color1_c2a: desc.tc1.color_to_alpha,
        screen_refract: desc.tc1.use_screen_copy,
        color2_en: tc2_on,
        color2_uv: desc.tc2.uv_set.min(3) as u8,
        color2_c2a: desc.tc2.color_to_alpha,
        color2_cop: desc.tc2.color_op,
        color2_aop: desc.tc2.alpha_op,
        color3_en: tc3_on,
        color3_uv: desc.tc3.uv_set.min(3) as u8,
        color3_c2a: desc.tc3.color_to_alpha,
        color3_cop: desc.tc3.color_op,
        color3_aop: desc.tc3.alpha_op,
        color4_en: tc4_on,
        color4_uv: desc.tc4.uv_set.min(3) as u8,
        color4_c2a: desc.tc4.color_to_alpha,
        color4_cop: desc.tc4.color_op,
        color4_aop: desc.tc4.alpha_op,
        dist_en: dist_on,
        dist_uv: desc.td.uv_set.min(3) as u8,
        dist_t1: desc.td.affect_t1,
        dist_t2: desc.td.affect_t2,
        dist_t3: desc.td.affect_t3,
        dist_t4: desc.td.affect_t4,
        normal_en: desc.tn.enabled && extra.tn.is_some(),
        normal_uv: desc.tn.uv_set.min(3) as u8,
        refl_en: desc.tr.enabled,
        refl_cop: desc.tr.color_op,
        palette_en: desc.tp.enabled && extra.tp.is_some(),
        dir_light,
        point_light_count,
        uv_scale_1000,
    }
}

#[expect(clippy::too_many_arguments, reason = "remediation: carry typed frame inputs through the existing VFX draw path")]
fn bind_apricot_shader_and_resources(
    ctx: &ID3D11DeviceContext,
    native: &NativeApricotShaders,
    vs: &CompiledApricotVs,
    ps: &CompiledApricotPs,
    desc: &AvfxParticleDesc,
    tc1_srv: &ID3D11ShaderResourceView,
    extra: &VfxExtraTexSrvs,
    white_srv: &ID3D11ShaderResourceView,
    flat_dist_srv: &ID3D11ShaderResourceView,
    flat_normal_srv: &ID3D11ShaderResourceView,
    depth_copy_srv: &ID3D11ShaderResourceView,
    hdr_copy_srv: &ID3D11ShaderResourceView,
    reflection_cube_srv: &ID3D11ShaderResourceView,
    adapted_lum_srv: &ID3D11ShaderResourceView,
    dof_lut_override: Option<&ID3D11ShaderResourceView>,
    samplers: &[[ID3D11SamplerState; 3]; 3],
    point_clamp: &ID3D11SamplerState,
    linear_clamp: &ID3D11SamplerState,
) {
    // SAFETY: The shader package supplies the binding slots and all referenced COM resources live through binding.
    unsafe {
        ctx.VSSetShader(&vs.shader, None);
        ctx.PSSetShader(&ps.shader, None);
        for &(slot, cb_slot) in &vs.cbs {
            let buf = native.cb_for_slot(cb_slot);
            ctx.VSSetConstantBuffers(slot, Some(&[Some(buf.clone())]));
        }
        for &(slot, cb_slot) in &ps.cbs {
            let buf = native.cb_for_slot(cb_slot);
            ctx.PSSetConstantBuffers(slot, Some(&[Some(buf.clone())]));
        }
        for &(slot, tex_slot) in &ps.texs {
            let srv = match tex_slot {
                ApricotTexSlot::Color1 => {
                    if desc.tc1.use_screen_copy {
                        hdr_copy_srv
                    } else {
                        tc1_srv
                    }
                }
                ApricotTexSlot::Color2 => extra.tc2.as_ref().unwrap_or(white_srv),
                ApricotTexSlot::Color3 => extra.tc3.as_ref().unwrap_or(white_srv),
                ApricotTexSlot::Color4 => extra.tc4.as_ref().unwrap_or(white_srv),
                ApricotTexSlot::Distortion => extra.td.as_ref().unwrap_or(flat_dist_srv),
                ApricotTexSlot::Normal => extra.tn.as_ref().unwrap_or(flat_normal_srv),
                ApricotTexSlot::Reflection => extra.tr.as_ref().unwrap_or(reflection_cube_srv),
                ApricotTexSlot::Palette => extra.tp.as_ref().unwrap_or(white_srv),
                ApricotTexSlot::Depth => depth_copy_srv,
                ApricotTexSlot::ToneMap => adapted_lum_srv,
                ApricotTexSlot::DofLut => dof_lut_override.unwrap_or(&native.dof_lut_srv),
                ApricotTexSlot::WhiteFallback => white_srv,
            };
            ctx.PSSetShaderResources(slot, Some(&[Some(srv.clone())]));
        }
        for &(slot, sam_slot) in &ps.sams {
            let samp = match sam_slot {
                ApricotTexSlot::Color1 => {
                    &samplers[usize::from(desc.tc1.wrap_u.min(2))][usize::from(desc.tc1.wrap_v.min(2))]
                }
                ApricotTexSlot::Color2 => {
                    &samplers[usize::from(desc.tc2.wrap_u.min(2))][usize::from(desc.tc2.wrap_v.min(2))]
                }
                ApricotTexSlot::Color3 => {
                    &samplers[usize::from(desc.tc3.wrap_u.min(2))][usize::from(desc.tc3.wrap_v.min(2))]
                }
                ApricotTexSlot::Color4 => {
                    &samplers[usize::from(desc.tc4.wrap_u.min(2))][usize::from(desc.tc4.wrap_v.min(2))]
                }
                ApricotTexSlot::Distortion => {
                    &samplers[usize::from(desc.td.wrap_u.min(2))][usize::from(desc.td.wrap_v.min(2))]
                }
                ApricotTexSlot::Normal => {
                    &samplers[usize::from(desc.tn.wrap_u.min(2))][usize::from(desc.tn.wrap_v.min(2))]
                }
                ApricotTexSlot::Palette => {
                    let b = usize::from(desc.tp.border_type.min(2));
                    &samplers[b][b]
                }
                ApricotTexSlot::Depth | ApricotTexSlot::ToneMap => point_clamp,
                ApricotTexSlot::DofLut
                | ApricotTexSlot::Reflection
                | ApricotTexSlot::WhiteFallback => linear_clamp,
            };
            ctx.PSSetSamplers(slot, Some(&[Some(samp.clone())]));
        }
    }
}
