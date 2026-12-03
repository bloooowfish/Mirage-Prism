use super::*;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, ID3D11ComputeShader,
};

pub(super) struct RenderPipelineStates {
    pub(super) raster: RasterizerStates,
    pub(super) spm_srv: ID3D11ShaderResourceView,
    pub(super) srv_joint_identity: ID3D11ShaderResourceView,
    pub(super) dummy_occlusion_srv: ID3D11ShaderResourceView,
    pub(super) sss_zero_srv: ID3D11ShaderResourceView,
    pub(super) sys_tex: SystemTextures,
    pub(super) attenuation_lut_srv: ID3D11ShaderResourceView,
    pub(super) white_1x1_srv: ID3D11ShaderResourceView,
    pub(super) dummy_vb_white: ID3D11Buffer,
    pub(super) dummy_vb_zero: ID3D11Buffer,
    pub(super) shadow_cmp_sampler: ID3D11SamplerState,
    pub(super) point_clamp: ID3D11SamplerState,
    pub(super) point_wrap: ID3D11SamplerState,
    pub(super) linear_clamp: ID3D11SamplerState,
    pub(super) linear_wrap: ID3D11SamplerState,
    pub(super) projected_light_sampler: ID3D11SamplerState,
    pub(super) bs_opaque: ID3D11BlendState,
    pub(super) bs_additive: ID3D11BlendState,
    pub(super) bs_additive_hdr: ID3D11BlendState,
    pub(super) bs_alpha: ID3D11BlendState,
    pub(super) bs_alpha_hdr: ID3D11BlendState,
    pub(super) bs_ssr_merge: ID3D11BlendState,
    pub(super) ds_gbuffer: ID3D11DepthStencilState,
    pub(super) ds_gbuffer_equal: ID3D11DepthStencilState,
    pub(super) ds_disabled: ID3D11DepthStencilState,
    pub(super) ds_shadow_depth: ID3D11DepthStencilState,
    pub(super) ds_dir_light: ID3D11DepthStencilState,
    pub(super) ds_local_light: ID3D11DepthStencilState,
    pub(super) ds_local_light_front: ID3D11DepthStencilState,
    pub(super) ds_local_light_back: ID3D11DepthStencilState,
    pub(super) ds_composite_bg: ID3D11DepthStencilState,
    pub(super) ds_depth_read_only: ID3D11DepthStencilState,
    pub(super) ds_water_surface: ID3D11DepthStencilState,
    pub(super) cb_pbr_zero: ID3D11Buffer,
    pub(super) cb_dir_draw_zero: ID3D11Buffer,
    pub(super) cb_light_draw_semi: ID3D11Buffer,
    pub(super) cb_cloud_zero: ID3D11Buffer,
    pub(super) cb_shadow_bias: ID3D11Buffer,
    pub(super) cb_bg_ambient: ID3D11Buffer,
    pub(super) copy_env_location_cs: Option<ID3D11ComputeShader>,
    active_anisotropy: TextureAnisotropy,
    aniso_sampler_tables: [Option<[ID3D11SamplerState; 16]>; 3],
}

pub(crate) struct RasterizerStates {
    pub(crate) cull_back: ID3D11RasterizerState,
    pub(crate) cull_front: ID3D11RasterizerState,
    pub(super) cull_back_scissor: ID3D11RasterizerState,
    pub(super) cull_front_scissor: ID3D11RasterizerState,
    pub(super) cull_none: ID3D11RasterizerState,
    pub(super) wireframe: ID3D11RasterizerState,
    pub(super) shadow_back: ID3D11RasterizerState,
    pub(super) shadow_none: ID3D11RasterizerState,
    pub(super) omni_shadow_back: ID3D11RasterizerState,
    pub(super) omni_shadow_none: ID3D11RasterizerState,
}
impl RasterizerStates {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let rs_spec =
            |fill, cull, scissor, depth_bias, depth_bias_clamp, slope_bias| RasterizerDescSpec {
                fill,
                cull,
                front_ccw: true,
                scissor,
                depth_bias,
                depth_bias_clamp,
                slope_bias,
            };
        let rs_cull_back = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_SOLID, D3D11_CULL_BACK, false, 0, 0.0, 0.0),
        )?;
        let rs_cull_front = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_SOLID, D3D11_CULL_FRONT, false, 0, 0.0, 0.0),
        )?;
        let rs_cull_back_scissor = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_SOLID, D3D11_CULL_BACK, true, 0, 0.0, 0.0),
        )?;
        let rs_cull_front_scissor = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_SOLID, D3D11_CULL_FRONT, true, 0, 0.0, 0.0),
        )?;
        let rs_cull_none = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_SOLID, D3D11_CULL_NONE, false, 0, 0.0, 0.0),
        )?;
        let rs_wireframe = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_WIREFRAME, D3D11_CULL_NONE, false, 0, 0.0, 0.0),
        )?;
        let rs_shadow_back = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_SOLID, D3D11_CULL_BACK, false, 1200, 0.02, 2.0),
        )?;
        let rs_shadow_none = create_rasterizer_state(
            device,
            rs_spec(D3D11_FILL_SOLID, D3D11_CULL_NONE, false, 1200, 0.02, 2.0),
        )?;
        // Retail `ShadowManager` (`0x14028C960:21,29`, `0x1402BC870:1976-2016`, `0x140238500`):
        // local shadow maps use `D16_UNORM` with `CULL_NONE` when bias is active,
        // `DepthBias = 6` (`lerp(0.0001, 0.002, ...)` FP16 * 65536 for `dist <= 40m`),
        // `DepthBiasClamp = 100.0`, and `SlopeScaledDepthBias = 4.0`.
        let rs_omni_shadow_back = create_rasterizer_state(
            device,
            rs_spec(
                D3D11_FILL_SOLID,
                D3D11_CULL_NONE,
                false,
                super::omni_shadow::LOCAL_SHADOW_DEPTH_BIAS_NEAR_D16,
                100.0,
                4.0,
            ),
        )?;
        let rs_omni_shadow_none = create_rasterizer_state(
            device,
            rs_spec(
                D3D11_FILL_SOLID,
                D3D11_CULL_NONE,
                false,
                super::omni_shadow::LOCAL_SHADOW_DEPTH_BIAS_NEAR_D16,
                100.0,
                4.0,
            ),
        )?;
        Ok(Self {
            cull_back: rs_cull_back,
            cull_front: rs_cull_front,
            cull_back_scissor: rs_cull_back_scissor,
            cull_front_scissor: rs_cull_front_scissor,
            cull_none: rs_cull_none,
            wireframe: rs_wireframe,
            shadow_back: rs_shadow_back,
            shadow_none: rs_shadow_none,
            omni_shadow_back: rs_omni_shadow_back,
            omni_shadow_none: rs_omni_shadow_none,
        })
    }
}
fn create_1x1_rgba8_srv(device: &ID3D11Device, rgba: [u8; 4]) -> Result<ID3D11ShaderResourceView> {
    create_2d_srv(
        device,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        1,
        1,
        &[D3D11_SUBRESOURCE_DATA {
            pSysMem: rgba.as_ptr().cast(),
            SysMemPitch: 4,
            SysMemSlicePitch: 0,
        }],
    )
}

impl RenderPipelineStates {
    pub(super) fn new(
        device: &ID3D11Device,
        assets: &mut GameAssets,
        gpu: &mut GpuCache,
    ) -> Result<Self> {
        let spm_srv = load_spm_table(device, assets)?;
        let srv_joint_identity = identity_joints(device)?;
        let occlusion_bytes = [0xFFu8, 0xFF, 0xFF, 0x00].repeat(16);
        let dummy_occlusion_srv = create_2d_srv(
            device,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            4,
            4,
            &[D3D11_SUBRESOURCE_DATA {
                pSysMem: occlusion_bytes.as_ptr().cast(),
                SysMemPitch: 16,
                SysMemSlicePitch: 0,
            }],
        )?;

        let sss_zero = [0.0f32; 4];
        let sss_zero_srv = create_2d_srv(
            device,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            1,
            1,
            &[D3D11_SUBRESOURCE_DATA {
                pSysMem: sss_zero.as_ptr().cast(),
                SysMemPitch: 16,
                SysMemSlicePitch: 0,
            }],
        )?;

        let white_1x1_srv = create_1x1_rgba8_srv(device, [255, 255, 255, 255])?;

        let point_clamp = create_simple_sampler(
            device,
            D3D11_FILTER_MIN_MAG_MIP_POINT,
            D3D11_TEXTURE_ADDRESS_CLAMP,
            f32::MAX,
        )?;
        let point_wrap = create_simple_sampler(
            device,
            D3D11_FILTER_MIN_MAG_MIP_POINT,
            D3D11_TEXTURE_ADDRESS_WRAP,
            f32::MAX,
        )?;
        let linear_clamp = create_simple_sampler(
            device,
            D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            D3D11_TEXTURE_ADDRESS_CLAMP,
            f32::MAX,
        )?;
        let linear_wrap = create_simple_sampler(
            device,
            D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            D3D11_TEXTURE_ADDRESS_WRAP,
            f32::MAX,
        )?;

        // Retail Flat draw 0x1402D0DAC binds sampler key 0x26A (bilinear, mip 0).
        let projected_light_sampler = create_simple_sampler(
            device,
            D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
            D3D11_TEXTURE_ADDRESS_CLAMP,
            0.0,
        )?;
        let sys_tex = SystemTextures::load(device, assets, gpu)?;
        let attenuation_lut_srv =
            gpu.get_or_load_texture(device, assets, "common/graphics/texture/-attenuation.tex")?;

        let shadow_cmp_sampler = create_shadow_cmp_sampler(device)?;

        let dummy_vb_white = create_immutable_buffer(
            device,
            cast_slice(&[1.0f32, 1.0, 1.0, 1.0]),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;
        let dummy_vb_zero = create_immutable_buffer(
            device,
            cast_slice(&[0.0f32, 0.0, 0.0, 1.0]),
            D3D11_BIND_VERTEX_BUFFER.0 as u32,
            0,
            0,
        )?;

        let bs_opaque = create_blend_state(device, false)?;
        let bs_additive = create_blend_state(device, true)?;
        let bs_additive_hdr = create_additive_blend_state_hdr(device)?;
        let bs_alpha = create_alpha_blend_state(device)?;
        let bs_alpha_hdr = create_alpha_blend_state_hdr(device)?;
        let bs_ssr_merge = create_ssr_merge_blend_state(device)?;
        let ds_gbuffer = create_gbuffer_ds(device)?;
        let ds_gbuffer_equal = create_gbuffer_equal_ds(device)?;
        let ds_disabled = create_disabled_ds(device)?;
        let ds_shadow_depth = create_shadow_depth_ds(device)?;
        let ds_dir_light = create_dir_light_ds(device)?;
        let ds_local_light = create_local_light_ds(device)?;
        let ds_local_light_front =
            create_local_light_depth_ds(device, D3D11_COMPARISON_GREATER_EQUAL)?;
        let ds_local_light_back = create_local_light_depth_ds(device, D3D11_COMPARISON_LESS_EQUAL)?;
        let ds_composite_bg = create_composite_bg_ds(device)?;
        let ds_depth_read_only = create_depth_read_only_ds(device)?;
        let ds_water_surface = create_water_surface_ds(device)?;
        let copy_env_location_cs =
            d3d_helpers::load_shcd_cs(device, assets, "shader/sm5/compute/CopyEnvLocation.shcd")
                .ok();
        let (
            cb_pbr_zero,
            cb_dir_draw_zero,
            cb_light_draw_semi,
            cb_cloud_zero,
            cb_shadow_bias,
            cb_bg_ambient,
        ) = create_immutable_cbs(device)?;
        Ok(Self {
            raster: RasterizerStates::new(device)?,
            spm_srv,
            srv_joint_identity,
            dummy_occlusion_srv,
            sss_zero_srv,
            sys_tex,
            attenuation_lut_srv,
            white_1x1_srv,
            dummy_vb_white,
            dummy_vb_zero,
            shadow_cmp_sampler,
            point_clamp,
            point_wrap,
            linear_clamp,
            linear_wrap,
            projected_light_sampler,

            bs_opaque,
            bs_additive,
            bs_additive_hdr,
            bs_alpha,
            bs_alpha_hdr,
            bs_ssr_merge,
            ds_gbuffer,
            ds_gbuffer_equal,
            ds_disabled,
            ds_shadow_depth,
            ds_dir_light,
            ds_local_light,
            ds_local_light_front,
            ds_local_light_back,
            ds_composite_bg,
            ds_depth_read_only,
            ds_water_surface,
            cb_pbr_zero,
            cb_dir_draw_zero,
            cb_light_draw_semi,
            cb_cloud_zero,
            cb_shadow_bias,
            cb_bg_ambient,
            copy_env_location_cs,
            active_anisotropy: TextureAnisotropy::X16,
            aniso_sampler_tables: [None, None, None],
        })
    }

    pub(super) fn apply_texture_anisotropy(
        &mut self,
        device: &ID3D11Device,
        batches: &mut [PreparedBatch],
        dynamic_scene: Option<&mut dynamic_scene::DynamicSceneRuntime>,
        target: TextureAnisotropy,
    ) -> Result<()> {
        if target == self.active_anisotropy {
            return Ok(());
        }
        let tier_idx = target.index();
        if self.aniso_sampler_tables[tier_idx].is_none() {
            let max_aniso = target.max_anisotropy();
            let mut table: Vec<ID3D11SamplerState> = Vec::with_capacity(16);
            for key in 0u8..16 {
                table.push(crate::renderer::gpu_cache::create_aniso_sampler(
                    device,
                    key >> 2,
                    key & 0x3,
                    max_aniso,
                )?);
            }
            let arr: [ID3D11SamplerState; 16] = table
                .try_into()
                .map_err(|_| anyhow::anyhow!("aniso table size mismatch"))?;
            self.aniso_sampler_tables[tier_idx] = Some(arr);
        }
        let table = self.aniso_sampler_tables[tier_idx]
            .as_ref()
            .expect("aniso table populated");
        let apply_modes = |samplers: &mut [Option<ID3D11SamplerState>; 16],
                           modes: &[Option<(u8, u8)>; 16]| {
            for (dst, mode) in samplers.iter_mut().zip(modes.iter()) {
                if let Some((u, v)) = *mode {
                    let idx = usize::from(((u & 0x3) << 2) | (v & 0x3));
                    *dst = Some(table[idx].clone());
                }
            }
        };
        for batch in batches {
            apply_modes(&mut batch.ps_samplers, &batch.ps_sampler_uv_modes);
            if let Some((u, v)) = batch.cutout_sampler_uv_mode {
                let idx = usize::from(((u & 0x3) << 2) | (v & 0x3));
                batch.cutout_sampler = Some(table[idx].clone());
            }
            for sub in [
                batch.water_g_semi.as_mut(),
                batch.water_light_semi.as_mut(),
                batch.water_rlr.as_mut(),
            ]
            .into_iter()
            .flatten()
            {
                apply_modes(&mut sub.ps_samplers, &sub.ps_sampler_uv_modes);
            }
        }
        if let Some(rt) = dynamic_scene {
            rt.gpu.set_anisotropy(device, target.max_anisotropy())?;
        }
        self.active_anisotropy = target;
        Ok(())
    }
}
fn create_immutable_cbs(
    device: &ID3D11Device,
) -> Result<(
    ID3D11Buffer,
    ID3D11Buffer,
    ID3D11Buffer,
    ID3D11Buffer,
    ID3D11Buffer,
    ID3D11Buffer,
)> {
    let cb_bind = D3D11_BIND_CONSTANT_BUFFER.0 as u32;
    Ok((
        create_immutable_buffer(device, &vec![0u8; 12352], cb_bind, 0, 0)?,
        create_immutable_buffer(device, &[0u8; 16], cb_bind, 0, 0)?,
        create_immutable_buffer(device, cast_slice(&[1.0f32, 0.0, 0.0, 0.0]), cb_bind, 0, 0)?,
        create_immutable_buffer(device, &[0u8; 64], cb_bind, 0, 0)?,
        create_immutable_buffer(
            device,
            cast_slice(&types::RETAIL_SHADOW_BIAS_PARAM),
            cb_bind,
            0,
            0,
        )?,
        create_immutable_buffer(
            device,
            cast_slice(&[0.005f32, 0.005, 0.005, 10.0]),
            cb_bind,
            0,
            0,
        )?,
    ))
}

fn load_spm_table(
    device: &ID3D11Device,
    assets: &mut GameAssets,
) -> Result<ID3D11ShaderResourceView> {
    // Build 32 KiB retail SPM table
    let common_spm = assets.read_bytes("common/graphics/common_shader_param.spm")?;
    let chara_spm = assets.read_bytes("common/graphics/chara_shader_param.spm")?;
    let bg_spm = assets.read_bytes("common/graphics/bg_shader_param.spm")?;
    let spm_table = build_shader_type_table(&common_spm, &chara_spm, &bg_spm)?;
    let spm_buf = create_immutable_buffer(
        device,
        &spm_table,
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        128,
    )?;
    let mut spm_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
        ..Default::default()
    };
    spm_srv_desc.Anonymous.Buffer.Anonymous2.NumElements = 256;
    let mut spm_srv = None;
    // SAFETY: The buffer was created with structured SRV binding and its element count matches this descriptor.
    unsafe {
        device.CreateShaderResourceView(&spm_buf, Some(&spm_srv_desc), Some(&mut spm_srv))?;
    }
    let spm_srv = spm_srv.unwrap();

    Ok(spm_srv)
}
fn identity_joints(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    let joint_identity_data = pack_identity_joint_palette(MAX_SKIN_JOINTS);
    let joint_buf = create_immutable_buffer(
        device,
        cast_slice(&joint_identity_data),
        D3D11_BIND_SHADER_RESOURCE.0 as u32,
        D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        48,
    )?;
    let mut joint_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
        ..Default::default()
    };
    joint_srv_desc.Anonymous.Buffer.Anonymous2.NumElements = joint_identity_data.len() as u32;
    let mut srv_joint_identity = None;
    // SAFETY: The buffer was created with structured SRV binding and its element count matches this descriptor.
    unsafe {
        device.CreateShaderResourceView(
            &joint_buf,
            Some(&joint_srv_desc),
            Some(&mut srv_joint_identity),
        )?;
    }
    let srv_joint_identity = srv_joint_identity.unwrap();

    Ok(srv_joint_identity)
}
