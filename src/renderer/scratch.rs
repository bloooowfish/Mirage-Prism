use super::*;

pub(super) struct PassFrameScratch {
    pub(super) cb_common: ID3D11Buffer,
    pub(super) cb_camera: ID3D11Buffer,
    pub(super) cb_instancing: ID3D11Buffer,
    pub(super) cb_prev_instancing: ID3D11Buffer,
    pub(super) cb_pbr_common: ID3D11Buffer,
    pub(super) cb_pbr_zero: ID3D11Buffer,
    pub(super) cb_wetness: ID3D11Buffer,
    pub(super) cb_waving: ID3D11Buffer,
    pub(super) cb_prev_waving: ID3D11Buffer,
    pub(super) cb_decal: ID3D11Buffer,
    pub(super) cb_dir_light: ID3D11Buffer,
    pub(super) cb_dir_draw_zero: ID3D11Buffer,
    pub(super) cb_light_draw_semi: ID3D11Buffer,
    pub(super) cb_fake_specular: ID3D11Buffer,
    pub(super) cb_dir_shadow: ID3D11Buffer,
    pub(super) cb_cloud_zero: ID3D11Buffer,
    pub(super) cb_shadow_proj: ID3D11Buffer,
    pub(super) cb_shadow_bias: ID3D11Buffer,
    pub(super) cb_omni_shadow: ID3D11Buffer,
    pub(super) cb_ambient_array: ID3D11Buffer,
    pub(super) cb_ambient_single: ID3D11Buffer,
    pub(super) cb_ambient_extra_water: ID3D11Buffer,
    pub(super) cb_bg_ambient: ID3D11Buffer,
    pub(super) cb_water: ID3D11Buffer,
    pub(super) cb_lightshaft_param: ID3D11Buffer,
    pub(super) cb_lightshaft_inst: ID3D11Buffer,
    pub(super) cb_present: ID3D11Buffer,
    pub(super) instance_scratch: Vec<f32>,
    pub(super) prev_instance_scratch: Vec<f32>,
    pub(super) active_indices_scratch: Vec<usize>,
    pub(super) visible_inst_pool: Vec<usize>,
    pub(super) visible_prepass_spans: Vec<VisibleBatchSpan>,
    pub(super) visible_discard_spans: Vec<VisibleBatchSpan>,
    pub(super) last_draw_calls: usize,
    pub(super) transparent_draws: usize,
}

impl PassFrameScratch {
    pub(super) fn update_pbr_time(
        &self,
        ctx: &ID3D11DeviceContext,
        elapsed_sec: f32,
        previous_sec: f32,
    ) -> Result<()> {
        let mut pbr_floats = [0.0f32; 20];
        pbr_floats[0] = elapsed_sec;
        pbr_floats[1] = previous_sec;
        update_dynamic_buffer(ctx, &self.cb_pbr_common, cast_slice(&pbr_floats))
    }

    pub(super) fn update_environment_buffers(
        &self,
        ctx: &ID3D11DeviceContext,
        eval_env: &crate::assets::env::EvaluatedEnv,
        is_indoor: bool,
        view: Mat4,
        elapsed_sec: f32,
        previous: Option<[u8; 48]>,
    ) -> Result<[u8; 48]> {
        let waving_bytes = params::pack_waving_param(
            eval_env.wind_dir_world,
            eval_env.wind_strength,
            is_indoor,
            view,
            elapsed_sec,
        );
        update_dynamic_buffer(ctx, &self.cb_waving, &waving_bytes)?;
        let prev_waving = previous.unwrap_or(waving_bytes);
        update_dynamic_buffer(ctx, &self.cb_prev_waving, &prev_waving)?;
        let wetness_bytes = params::pack_wetness_param(eval_env.wetness_0, eval_env.wetness_1);
        update_dynamic_buffer(ctx, &self.cb_wetness, &wetness_bytes)?;
        Ok(waving_bytes)
    }

    pub(super) fn new(device: &ID3D11Device, draw_calls: usize) -> Result<Self> {
        let cb_common = create_dynamic_cb(device, 64)?;
        let cb_camera = create_dynamic_cb(device, 944)?;
        let cb_instancing = create_dynamic_cb(device, 3168)?;
        let cb_prev_instancing = create_dynamic_cb(device, 2112)?;
        let cb_pbr_common = create_dynamic_cb(device, 80)?;
        let cb_pbr_zero = create_immutable_buffer(
            device,
            &vec![0u8; 12352],
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_wetness = create_dynamic_cb(device, 32)?;
        let cb_waving = create_dynamic_cb(device, 48)?;
        let cb_prev_waving = create_dynamic_cb(device, 48)?;
        let cb_decal = create_dynamic_cb(device, 272)?;
        let cb_dir_light = create_dynamic_cb(device, 400)?;
        let cb_dir_draw_zero = create_immutable_buffer(
            device,
            &[0u8; 16],
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_light_draw_semi = create_immutable_buffer(
            device,
            cast_slice(&[1.0f32, 0.0, 0.0, 0.0]),
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_fake_specular = create_dynamic_cb(device, 96)?;
        let cb_dir_shadow = create_dynamic_cb(device, 128)?;
        let cb_cloud_zero = create_immutable_buffer(
            device,
            &[0u8; 64],
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_shadow_proj = create_dynamic_cb(device, 64)?;
        let cb_shadow_bias = create_immutable_buffer(
            device,
            cast_slice(&types::RETAIL_SHADOW_BIAS_PARAM),
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_omni_shadow = create_dynamic_cb(device, 672)?;
        let cb_ambient_array = create_dynamic_cb(device, 12352)?;
        let cb_ambient_single = create_dynamic_cb(device, 160)?;
        let cb_ambient_extra_water = create_immutable_buffer(
            device,
            &[0u8; 64],
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_bg_ambient = create_immutable_buffer(
            device,
            cast_slice(&[0.005f32, 0.005, 0.005, 10.0]),
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;
        let cb_water = create_dynamic_cb(device, 304)?;
        let cb_lightshaft_param = create_dynamic_cb(device, 32)?;
        let cb_lightshaft_inst = create_dynamic_cb(device, 160)?;
        let cb_present = create_dynamic_cb(device, 16)?;

        Ok(Self {
            cb_common,
            cb_camera,
            cb_instancing,
            cb_prev_instancing,
            cb_pbr_common,
            cb_pbr_zero,
            cb_wetness,
            cb_waving,
            cb_prev_waving,
            cb_decal,
            cb_dir_light,
            cb_dir_draw_zero,
            cb_light_draw_semi,
            cb_fake_specular,
            cb_dir_shadow,
            cb_cloud_zero,
            cb_shadow_proj,
            cb_shadow_bias,
            cb_omni_shadow,
            cb_ambient_array,
            cb_ambient_single,
            cb_ambient_extra_water,
            cb_bg_ambient,
            cb_water,
            cb_lightshaft_param,
            cb_lightshaft_inst,
            cb_present,
            instance_scratch: vec![0.0f32; 33 * 24],
            prev_instance_scratch: vec![0.0f32; 33 * 16],
            active_indices_scratch: Vec::with_capacity(128),
            visible_inst_pool: Vec::with_capacity(2048),
            visible_prepass_spans: Vec::with_capacity(256),
            visible_discard_spans: Vec::with_capacity(128),
            last_draw_calls: draw_calls,
            transparent_draws: 0,
        })
    }
}
