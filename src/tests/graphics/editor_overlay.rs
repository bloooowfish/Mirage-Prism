use glam::{Mat4, Vec3};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_INDEX_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA,
    D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_CLEAR_DEPTH, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_GREATER_EQUAL, D3D11_CPU_ACCESS_READ,
    D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CULL_NONE,
    D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_STENCIL_VIEW_DESC, D3D11_DEPTH_STENCILOP_DESC,
    D3D11_DEPTH_WRITE_MASK_ZERO, D3D11_DSV_DIMENSION_TEXTURE2D, D3D11_FILL_SOLID, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SDK_VERSION, D3D11_STENCIL_OP_KEEP, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING,
    D3D11_VIEWPORT, D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState,
    ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};

use crate::assets::mdl::RawVertexElement;
use crate::editor::gizmo::GizmoBasis;
use crate::renderer::camera::Camera;
use crate::renderer::editor_overlay::ghost::GhostMeshDraw;
use crate::renderer::editor_overlay::gizmo::{GizmoDrawInput, emit_gizmo};
use crate::renderer::editor_overlay::light_helpers::emit_light_helpers;
use crate::renderer::editor_overlay::outline::{
    OutlineBatchDraw, OutlineDrawCtx, OutlinePass, emit_hover_brackets,
};
use crate::renderer::editor_overlay::primitives::PrimitiveBatcher;
use crate::renderer::editor_overlay::{
    EditorOverlayFrame, EditorOverlayRenderer, GhostVisualStatus, emit_marquee_ndc,
};
use crate::renderer::shaders::ShaderCache;
use crate::scene::ids::{ObjectId, SceneOwner};
use crate::scene::{LightFalloffType, SceneLight, SceneLightShape};
use crate::window::arbitration::{EditTool, GizmoHandle};

struct TestGpuHarness {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    width: u32,
    height: u32,
    color_tex: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    staging_tex: ID3D11Texture2D,
    dsv: ID3D11DepthStencilView,
    bs_opaque: ID3D11BlendState,
    bs_alpha: ID3D11BlendState,
    ds_depth_ro: ID3D11DepthStencilState,
    ds_disabled: ID3D11DepthStencilState,
    rs_cull_none: ID3D11RasterizerState,
    cb_shadow_proj: ID3D11Buffer,
    cb_instancing: ID3D11Buffer,
}

fn create_test_device() -> (ID3D11Device, ID3D11DeviceContext) {
    let levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device = None;
    let mut ctx = None;
    // SAFETY: Feature levels and COM output pointers live through D3D11CreateDevice.
    let hw = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )
    };
    if hw.is_err() {
        // SAFETY: Same live local output pointers for the WARP software fallback device.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .expect("create WARP D3D11 device");
        }
    }
    (device.expect("device"), ctx.expect("ctx"))
}

fn make_blend(device: &ID3D11Device, alpha: bool) -> ID3D11BlendState {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: alpha.into(),
        SrcBlend: if alpha {
            D3D11_BLEND_SRC_ALPHA
        } else {
            D3D11_BLEND_ONE
        },
        DestBlend: if alpha {
            D3D11_BLEND_INV_SRC_ALPHA
        } else {
            D3D11_BLEND_ZERO
        },
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: if alpha {
            D3D11_BLEND_INV_SRC_ALPHA
        } else {
            D3D11_BLEND_ZERO
        },
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut out = None;
    // SAFETY: Local blend descriptor and output slot remain live for device creation.
    unsafe {
        device
            .CreateBlendState(&desc, Some(&mut out))
            .expect("CreateBlendState");
    }
    out.expect("blend state")
}

fn make_depth_state(device: &ID3D11Device, enabled: bool) -> ID3D11DepthStencilState {
    let op = D3D11_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D11_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D11_STENCIL_OP_KEEP,
        StencilPassOp: D3D11_STENCIL_OP_KEEP,
        StencilFunc: D3D11_COMPARISON_ALWAYS,
    };
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: enabled.into(),
        DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: if enabled {
            D3D11_COMPARISON_GREATER_EQUAL
        } else {
            D3D11_COMPARISON_ALWAYS
        },
        StencilEnable: false.into(),
        StencilReadMask: 0,
        StencilWriteMask: 0,
        FrontFace: op,
        BackFace: op,
    };
    let mut out = None;
    // SAFETY: Local depth-stencil descriptor and output slot remain live for device creation.
    unsafe {
        device
            .CreateDepthStencilState(&desc, Some(&mut out))
            .expect("CreateDepthStencilState");
    }
    out.expect("depth state")
}

fn make_raster_cull_none(device: &ID3D11Device) -> ID3D11RasterizerState {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        FrontCounterClockwise: true.into(),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: true.into(),
        ScissorEnable: false.into(),
        MultisampleEnable: false.into(),
        AntialiasedLineEnable: false.into(),
    };
    let mut out = None;
    // SAFETY: Local rasterizer descriptor and output slot remain live for device creation.
    unsafe {
        device
            .CreateRasterizerState(&desc, Some(&mut out))
            .expect("CreateRasterizerState");
    }
    out.expect("raster state")
}

fn make_dyn_cb(device: &ID3D11Device, byte_width: u32) -> ID3D11Buffer {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut out = None;
    // SAFETY: Local buffer descriptor and output slot remain live for device creation.
    unsafe {
        device
            .CreateBuffer(&desc, None, Some(&mut out))
            .expect("CreateBuffer CB");
    }
    out.expect("cb")
}

impl TestGpuHarness {
    fn new(width: u32, height: u32) -> Self {
        let (device, ctx) = create_test_device();
        let color_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..color_desc
        };
        let depth_desc = D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
            BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
            ..color_desc
        };
        let mut color_tex = None;
        let mut staging_tex = None;
        let mut depth_tex = None;
        let mut rtv = None;
        let mut dsv = None;
        // SAFETY: All local texture/view descriptors and COM output slots remain live for creation.
        unsafe {
            device
                .CreateTexture2D(&color_desc, None, Some(&mut color_tex))
                .expect("color tex");
            device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging_tex))
                .expect("staging tex");
            device
                .CreateTexture2D(&depth_desc, None, Some(&mut depth_tex))
                .expect("depth tex");
            let ct = color_tex.as_ref().expect("color tex");
            let dt = depth_tex.as_ref().expect("depth tex");
            device
                .CreateRenderTargetView(ct, None, Some(&mut rtv))
                .expect("rtv");
            let mut dsv_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
                Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
                ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            dsv_desc.Anonymous.Texture2D.MipSlice = 0;
            device
                .CreateDepthStencilView(dt, Some(&dsv_desc), Some(&mut dsv))
                .expect("dsv");
        }

        Self {
            bs_opaque: make_blend(&device, false),
            bs_alpha: make_blend(&device, true),
            ds_depth_ro: make_depth_state(&device, true),
            ds_disabled: make_depth_state(&device, false),
            rs_cull_none: make_raster_cull_none(&device),
            cb_shadow_proj: make_dyn_cb(&device, 64),
            cb_instancing: make_dyn_cb(&device, 3168),
            device,
            ctx,
            width,
            height,
            color_tex: color_tex.expect("color_tex"),
            rtv: rtv.expect("rtv"),
            staging_tex: staging_tex.expect("staging_tex"),
            dsv: dsv.expect("dsv"),
        }
    }

    fn viewport(&self) -> D3D11_VIEWPORT {
        D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.width as f32,
            Height: self.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }
    }

    fn clear(&self, depth_val: f32) {
        let zero = [0.0f32; 4];
        let vp = self.viewport();
        // SAFETY: Retained RTV/DSV share this context's device.
        unsafe {
            self.ctx.ClearRenderTargetView(&self.rtv, &zero);
            self.ctx
                .ClearDepthStencilView(&self.dsv, D3D11_CLEAR_DEPTH.0, depth_val, 0);
            self.ctx.RSSetViewports(Some(&[vp]));
        }
    }

    fn bind_present(&self, depth_ro: bool) {
        // SAFETY: Retained targets and states belong to this context's device.
        unsafe {
            if depth_ro {
                self.ctx
                    .OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), Some(&self.dsv));
                self.ctx.OMSetDepthStencilState(&self.ds_depth_ro, 0);
            } else {
                self.ctx
                    .OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), None);
                self.ctx.OMSetDepthStencilState(&self.ds_disabled, 0);
            }
            self.ctx.OMSetBlendState(&self.bs_alpha, None, 0xFFFF_FFFF);
            self.ctx.RSSetState(&self.rs_cull_none);
        }
    }

    fn readback_rgba(&self) -> Vec<[u8; 4]> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let mut pixels = Vec::with_capacity((self.width * self.height) as usize);
        // SAFETY: color_tex and staging_tex have identical dimensions/format; staging_tex is CPU-readable.
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.CopyResource(&self.staging_tex, &self.color_tex);
            self.ctx
                .Map(&self.staging_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("Map staging");
            let pitch = mapped.RowPitch as usize;
            let base = mapped.pData.cast::<u8>();
            for y in 0..self.height as usize {
                let row = std::slice::from_raw_parts(base.add(y * pitch), self.width as usize * 4);
                for px in row.chunks_exact(4) {
                    pixels.push([px[0], px[1], px[2], px[3]]);
                }
            }
            self.ctx.Unmap(&self.staging_tex, 0);
        }
        pixels
    }
}

fn create_unit_cube_buffers(
    device: &ID3D11Device,
    shaders: &mut ShaderCache,
) -> (ID3D11Buffer, ID3D11Buffer, ID3D11InputLayout, u32) {
    let verts: [[f32; 3]; 8] = [
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let indices: [u16; 36] = [
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    let vb_desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(&verts) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let ib_desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of_val(&indices) as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let vb_init = D3D11_SUBRESOURCE_DATA {
        pSysMem: verts.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let ib_init = D3D11_SUBRESOURCE_DATA {
        pSysMem: indices.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    };
    let mut vb = None;
    let mut ib = None;
    // SAFETY: Immutable subresource slices and descriptors remain live during CreateBuffer.
    unsafe {
        device
            .CreateBuffer(&vb_desc, Some(&vb_init), Some(&mut vb))
            .expect("cube vb");
        device
            .CreateBuffer(&ib_desc, Some(&ib_init), Some(&mut ib))
            .expect("cube ib");
    }
    let elements = [RawVertexElement {
        stream: 0,
        offset: 0,
        vertex_type: 2,  // R32G32B32_FLOAT
        vertex_usage: 0, // POSITION
        usage_index: 0,
    }];
    let layout = shaders
        .get_or_create_shadow_input_layout(device, &elements)
        .expect("shadow input layout");
    (
        vb.expect("vb"),
        ib.expect("ib"),
        layout,
        indices.len() as u32,
    )
}

fn sample_scene_light(shape: SceneLightShape, pos: Vec3, owner: SceneOwner) -> SceneLight {
    let world = Mat4::from_translation(pos);
    SceneLight {
        shape,
        position: pos,
        direction: Vec3::NEG_Y,
        world,
        root_world: world,
        world_scale: 1.0,
        base_color_linear: [1.0, 0.72, 0.35],
        color_linear: [1.0, 0.72, 0.35],
        intensity: 1.0,
        falloff_type: LightFalloffType::Quadratic,
        range_rate: 1.0,
        effective_range: 2.5,
        attenuation_scale: 1.0,
        spot_angle_deg: 55.0,
        spot_cone_falloff_deg: 10.0,
        flat_skew_rad: [0.0; 2],
        specular_enabled: true,
        bg_shadow_enabled: false,
        from_furniture: true,
        owner,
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
        plane_extents: [1.4, 0.9],
        clip_bounds: Default::default(),
    }
}

fn count_lit_pixels(pixels: &[[u8; 4]]) -> usize {
    pixels
        .iter()
        .filter(|px| px[0] > 4 || px[1] > 4 || px[2] > 4)
        .count()
}

struct OutlineTestFrame {
    view: Mat4,
    proj_unjittered: Mat4,
    proj_jittered: Mat4,
    clear_depth: f32,
}

fn render_outline_frame(
    harness: &TestGpuHarness,
    shaders: &ShaderCache,
    outline: &OutlinePass,
    draws: &[OutlineBatchDraw<'_>],
    inst_scratch: &mut [f32],
    frame: &OutlineTestFrame,
) -> Vec<[u8; 4]> {
    harness.clear(frame.clear_depth);
    let mut ctx = OutlineDrawCtx {
        ctx: &harness.ctx,
        shaders,
        present_rtv: &harness.rtv,
        depth_dsv: &harness.dsv,
        ds_depth_read_only: &harness.ds_depth_ro,
        ds_disabled: &harness.ds_disabled,
        bs_opaque: &harness.bs_opaque,
        bs_alpha: &harness.bs_alpha,
        rs_cull_none: &harness.rs_cull_none,
        cb_shadow_proj: &harness.cb_shadow_proj,
        cb_instancing: &harness.cb_instancing,
        instance_scratch: inst_scratch,
        view: frame.view,
        proj_unjittered: frame.proj_unjittered,
        proj_jittered: frame.proj_jittered,
        viewport: harness.viewport(),
    };
    outline
        .render_draws(&mut ctx, draws)
        .expect("outline render pass");
    harness.readback_rgba()
}

fn verify_outline_aa_and_stability(
    harness: &TestGpuHarness,
    shaders: &ShaderCache,
    outline: &OutlinePass,
    camera: &Camera,
    outline_draws: &[OutlineBatchDraw<'_>],
    mats: (Mat4, Mat4, Mat4),
    vis_pixels: &[[u8; 4]],
) {
    let (view, proj, cube_world) = mats;
    let mut inst_scratch = vec![0.0f32; 33 * 24];
    let center_idx = ((harness.height / 2) * harness.width + harness.width / 2) as usize;

    // Zero TAA jitter shimmer: two distinct Halton sub-pixel jitters in proj_jittered
    // with the same proj_unjittered must produce 100% identical RGBA frames.
    let w = harness.width as f32;
    let h = harness.height as f32;
    let aspect = w / h;
    let proj_jit_a = camera.projection_matrix_jittered(aspect, [0.35 * 2.0 / w, -0.25 * 2.0 / h]);
    let proj_jit_b = camera.projection_matrix_jittered(aspect, [-0.40 * 2.0 / w, 0.30 * 2.0 / h]);
    let jit_a_pixels = render_outline_frame(
        harness,
        shaders,
        outline,
        outline_draws,
        &mut inst_scratch,
        &OutlineTestFrame {
            view,
            proj_unjittered: proj,
            proj_jittered: proj_jit_a,
            clear_depth: 0.0,
        },
    );
    let jit_b_pixels = render_outline_frame(
        harness,
        shaders,
        outline,
        outline_draws,
        &mut inst_scratch,
        &OutlineTestFrame {
            view,
            proj_unjittered: proj,
            proj_jittered: proj_jit_b,
            clear_depth: 0.0,
        },
    );
    let diff_ab = jit_a_pixels
        .iter()
        .zip(jit_b_pixels.iter())
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        diff_ab, 0,
        "unjittered MSAA outline must have zero TAA jitter shimmer, got {diff_ab} differing pixels"
    );
    assert_eq!(
        jit_a_pixels, vis_pixels,
        "jittered visibility pass must match unjittered reference with zero pixel diffs"
    );

    // Smooth anti-aliased diagonal coverage: cube rotated 28° around Y produces smooth
    // intermediate amber gradient levels while keeping the interior untouched.
    let rotated_worlds = [cube_world * Mat4::from_rotation_y(28.0_f32.to_radians())];
    let rotated_draws = [OutlineBatchDraw {
        worlds: &rotated_worlds,
        ..outline_draws[0]
    }];
    let diag_pixels = render_outline_frame(
        harness,
        shaders,
        outline,
        &rotated_draws,
        &mut inst_scratch,
        &OutlineTestFrame {
            view,
            proj_unjittered: proj,
            proj_jittered: proj,
            clear_depth: 0.0,
        },
    );
    assert_eq!(
        diag_pixels[center_idx][0], 0,
        "rotated cube interior must remain untouched"
    );
    assert!(
        diag_pixels.iter().all(|px| px[2] <= px[0]),
        "fully visible diagonal outline must stay pure amber with zero cyan fringing"
    );
    let mut mid_levels = [false; 256];
    let mut mid_count = 0usize;
    for px in &diag_pixels {
        if px[0] > 15 && px[0] < 210 {
            mid_count += 1;
            mid_levels[px[0] as usize] = true;
        }
    }
    let distinct_mid_levels = mid_levels.into_iter().filter(|&seen| seen).count();
    assert!(
        mid_count > 40 && distinct_mid_levels >= 4,
        "expected smooth anti-aliased diagonal coverage (4x MSAA + radial feathering), got {mid_count} mid pixels across {distinct_mid_levels} levels"
    );
}

fn verify_outline_passes(
    harness: &TestGpuHarness,
    shaders: &ShaderCache,
    overlay: &EditorOverlayRenderer,
    camera: &Camera,
    cube: (&ID3D11Buffer, &ID3D11Buffer, &ID3D11InputLayout, u32),
    mats: (Mat4, Mat4, Mat4),
) {
    let (cube_vb, cube_ib, shadow_layout, cube_indices) = cube;
    let (view, proj, cube_world) = mats;
    let cube_worlds = [cube_world];
    let outline_draws = [OutlineBatchDraw {
        vb: cube_vb,
        ib: cube_ib,
        shadow_layout,
        vb_strides: [12, 0, 0],
        vb_offsets: [0, 0, 0],
        mesh_start_index: 0,
        mesh_index_count: cube_indices,
        two_sided: false,
        worlds: &cube_worlds,
    }];
    let mut inst_scratch = vec![0.0f32; 33 * 24];
    assert_eq!(
        overlay.outline.msaa_sample_count(),
        4,
        "D3D11 FL11.0 hardware/WARP must support 4x MSAA R8_UNORM outline coverage"
    );

    // Pass A: DSV = 0.0 (cube is visible -> smooth amber outline, untouched interior).
    let vis_pixels = render_outline_frame(
        harness,
        shaders,
        &overlay.outline,
        &outline_draws,
        &mut inst_scratch,
        &OutlineTestFrame {
            view,
            proj_unjittered: proj,
            proj_jittered: proj,
            clear_depth: 0.0,
        },
    );
    let amber_count = vis_pixels
        .iter()
        .filter(|px| px[0] > 140 && px[1] > 80 && px[0] > px[2].saturating_add(60))
        .count();
    assert!(
        amber_count > 60,
        "expected crisp amber outline pixels for visible cube, got {amber_count}"
    );
    let center_idx = ((harness.height / 2) * harness.width + harness.width / 2) as usize;
    assert_eq!(
        vis_pixels[center_idx][0], 0,
        "outline interior must stay untouched to preserve dye colors"
    );

    // Pass B: DSV = 0.999 (wall in front of cube -> dim cyan x-ray border).
    let occ_pixels = render_outline_frame(
        harness,
        shaders,
        &overlay.outline,
        &outline_draws,
        &mut inst_scratch,
        &OutlineTestFrame {
            view,
            proj_unjittered: proj,
            proj_jittered: proj,
            clear_depth: 0.999,
        },
    );
    let cyan_count = occ_pixels
        .iter()
        .filter(|px| px[2] > 40 && px[2] > px[0].saturating_add(20))
        .count();
    assert!(
        cyan_count > 60,
        "expected dim cyan x-ray outline pixels for occluded cube, got {cyan_count}"
    );

    verify_outline_aa_and_stability(
        harness,
        shaders,
        &overlay.outline,
        camera,
        &outline_draws,
        mats,
        &vis_pixels,
    );
}

fn verify_ghost_and_light_passes(
    harness: &TestGpuHarness,
    overlay: &mut EditorOverlayRenderer,
    camera: &Camera,
    vp: Mat4,
    light_dir: Vec3,
    ghost_draw: &[GhostMeshDraw<'_>],
) {
    for status in [
        GhostVisualStatus::Valid,
        GhostVisualStatus::OverLimit,
        GhostVisualStatus::Invalid,
    ] {
        harness.clear(0.0);
        harness.bind_present(true);
        overlay
            .ghost
            .draw_meshes(&harness.ctx, vp, camera.pos, status, ghost_draw)
            .expect("ghost draw");
        assert!(
            count_lit_pixels(&harness.readback_rgba()) > 200,
            "expected translucent Fresnel ghost pixels for {status:?}"
        );
    }

    let sel_owner = SceneOwner::Placed(ObjectId::new(1).expect("non-zero"));
    let lights = [
        sample_scene_light(SceneLightShape::Point, Vec3::new(-1.0, 0.8, 0.0), sel_owner),
        sample_scene_light(
            SceneLightShape::Spot,
            Vec3::new(1.0, 1.2, 0.0),
            SceneOwner::Shell,
        ),
        sample_scene_light(SceneLightShape::Line, Vec3::new(0.0, 1.4, -0.8), sel_owner),
        sample_scene_light(
            SceneLightShape::Flat,
            Vec3::new(0.0, 0.6, 0.8),
            SceneOwner::Shell,
        ),
    ];
    let mut depth_batch = PrimitiveBatcher::default();
    let mut top_batch = PrimitiveBatcher::default();
    emit_hover_brackets(
        &mut depth_batch,
        Vec3::new(-0.5, 0.0, -0.5),
        Vec3::new(0.5, 1.0, 0.5),
    );
    emit_light_helpers(
        &lights,
        &[true, true, true, true],
        &[sel_owner],
        camera.pos,
        &mut depth_batch,
        &mut top_batch,
    );
    harness.clear(0.0);
    harness.bind_present(true);
    overlay
        .primitives
        .draw(&harness.device, &harness.ctx, vp, light_dir, &depth_batch)
        .expect("light helpers depth pass");
    harness.bind_present(false);
    overlay
        .primitives
        .draw(&harness.device, &harness.ctx, vp, light_dir, &top_batch)
        .expect("light helpers top pass");
    assert!(
        count_lit_pixels(&harness.readback_rgba()) > 100,
        "expected visible light helpers and hover brackets"
    );
}

fn verify_gizmo_and_marquee_passes(
    harness: &TestGpuHarness,
    overlay: &mut EditorOverlayRenderer,
    camera: &Camera,
    vp: Mat4,
    light_dir: Vec3,
) {
    let basis = GizmoBasis::new(
        Vec3::new(0.0, 0.5, 0.0),
        Some(0.35),
        camera.pos,
        camera.fov_y_rad,
    );
    for (tool, hovered, active, delta) in [
        (
            EditTool::Move,
            Some(GizmoHandle::AxisX),
            Some(GizmoHandle::PlaneXZ),
            None,
        ),
        (
            EditTool::Rotate,
            Some(GizmoHandle::RotateYaw),
            Some(GizmoHandle::RotateYaw),
            Some(1.15),
        ),
    ] {
        let mut gizmo_batch = PrimitiveBatcher::default();
        emit_gizmo(
            &mut gizmo_batch,
            &GizmoDrawInput {
                basis: &basis,
                tool,
                camera_pos: camera.pos,
                hovered,
                active,
                rotate_delta_rad: delta,
            },
        );
        harness.clear(0.0);
        harness.bind_present(false);
        overlay
            .primitives
            .draw(&harness.device, &harness.ctx, vp, light_dir, &gizmo_batch)
            .expect("gizmo draw");
        assert!(
            count_lit_pixels(&harness.readback_rgba()) > 150,
            "expected visible gizmo pixels for {tool:?}"
        );
    }

    let mut marquee_batch = PrimitiveBatcher::default();
    emit_marquee_ndc(
        &mut marquee_batch,
        [32.0, 24.0],
        [200.0, 150.0],
        harness.width as f32,
        harness.height as f32,
    );
    harness.clear(0.0);
    harness.bind_present(false);
    overlay
        .primitives
        .draw(
            &harness.device,
            &harness.ctx,
            Mat4::IDENTITY,
            Vec3::Y,
            &marquee_batch,
        )
        .expect("marquee draw");
    assert!(
        count_lit_pixels(&harness.readback_rgba()) > 1000,
        "expected visible 2D marquee box fill and border"
    );
}

#[test]
fn editor_overlay_lazy_contract_and_d3d11_passes() {
    let default_frame = EditorOverlayFrame::default();
    assert!(!default_frame.active);
    assert!((default_frame.grid_step - 0.25).abs() < 1e-6);
    assert!(default_frame.selected_owners.is_empty());
    assert_eq!(GhostVisualStatus::default(), GhostVisualStatus::Valid);

    let harness = TestGpuHarness::new(256, 192);
    let mut shaders = ShaderCache::new(&harness.device).expect("ShaderCache::new");

    let mut lazy_overlay: Option<EditorOverlayRenderer> = None;
    if default_frame.active {
        lazy_overlay =
            Some(EditorOverlayRenderer::new(&harness.device, 128, 96).expect("overlay init"));
    }
    assert!(lazy_overlay.is_none());

    let mut overlay =
        EditorOverlayRenderer::new(&harness.device, 128, 96).expect("compile overlay shaders");
    assert_eq!(overlay.outline.dimensions(), (128, 96));
    overlay
        .resize(&harness.device, harness.width, harness.height)
        .expect("resize overlay");
    assert_eq!(
        overlay.outline.dimensions(),
        (harness.width, harness.height)
    );
    overlay
        .resize(&harness.device, harness.width, harness.height)
        .expect("idempotent resize");

    let camera = Camera::look_at(Vec3::new(0.0, 2.2, 4.5), Vec3::new(0.0, 0.5, 0.0));
    let aspect = harness.width as f32 / harness.height as f32;
    let view = camera.view_matrix();
    let proj = camera.projection_matrix(aspect);
    let vp = proj * view;
    let light_dir = (-camera.forward() + Vec3::new(0.35, 0.80, 0.25)).normalize();

    harness.clear(0.0);
    harness.bind_present(true);
    overlay
        .grid
        .render(&harness.ctx, vp, camera.pos, 0.0, 0.25)
        .expect("grid render");
    assert!(
        count_lit_pixels(&harness.readback_rgba()) > 200,
        "expected visible snap grid lines on floor"
    );

    let (cube_vb, cube_ib, shadow_layout, cube_indices) =
        create_unit_cube_buffers(&harness.device, &mut shaders);
    let cube_world = Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
    verify_outline_passes(
        &harness,
        &shaders,
        &overlay,
        &camera,
        (&cube_vb, &cube_ib, &shadow_layout, cube_indices),
        (view, proj, cube_world),
    );

    let ghost_draw = [GhostMeshDraw {
        vb: &cube_vb,
        ib: &cube_ib,
        layout: &shadow_layout,
        vb_strides: [12, 0, 0],
        vb_offsets: [0, 0, 0],
        start_index: 0,
        index_count: cube_indices,
        world: cube_world,
    }];
    verify_ghost_and_light_passes(&harness, &mut overlay, &camera, vp, light_dir, &ghost_draw);
    verify_gizmo_and_marquee_passes(&harness, &mut overlay, &camera, vp, light_dir);
}
