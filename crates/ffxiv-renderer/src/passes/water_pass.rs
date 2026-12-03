use anyhow::Result;

use super::Renderer;
use crate::renderer::batches::{WaterSsrDrawArgs, draw_water_ssr_geometry};
use crate::renderer::d3d_helpers::{unbind_ps_srvs, update_dynamic_buffer};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::params::{pack_ambient_extra_water, pack_water_parameter_dynamic};
use crate::renderer::ssr::WaterSsrFrame;

impl Renderer {
    pub(super) fn render_water_ssr_pass(&mut self, frame: &FrameInputs<'_>) -> Result<()> {
        let FrameInputs {
            camera,
            frustum,
            view,
            w,
            h,
            use_hiz,
            options,
            ..
        } = *frame;

        // SAFETY: Water SSR samples a distinct, descriptor-matched copy of the full-resolution HDR
        // scene captured after general SSR completes and render targets are detached.
        unsafe {
            self.gpu
                .ctx
                .CopyResource(&self.gpu.targets.hdr_copy_tex, &self.gpu.targets.hdr_tex);
        }
        self.bind_dummy_vbs();
        let batches = &self.scene_gpu.batches;
        let hiz_occ = &self.scene_gpu.hiz;
        let active_indices = &mut self.scratch.active_indices_scratch;
        let rs_back = &self.states.raster.cull_back;
        let rs_none = &self.states.raster.cull_none;
        let water_frame = WaterSsrFrame {
            ctx: &self.gpu.ctx,
            quality: options.postfx.ssr_quality,
            full_w: w,
            full_h: h,
            comp_layout: &self.native.comp.layout,
            cb_camera: &self.scratch.cb_camera,
            view_pos_srv: &self.gpu.targets.view_pos_srv,
            hdr_copy_srv: &self.gpu.targets.hdr_copy_srv,
            point_clamp: &self.states.point_clamp,
            linear_clamp: &self.states.linear_clamp,
            rs_cull_back: &self.states.raster.cull_back,
            bs_opaque: &self.states.bs_opaque,
        };
        self.ssr.render_water_ssr(&water_frame, |ctx, cb_inst| {
            draw_water_ssr_geometry(&mut WaterSsrDrawArgs {
                ctx,
                cb_water_inst: cb_inst,
                batches,
                hiz: hiz_occ,
                active_indices,
                rs_cull_back: rs_back,
                rs_cull_none: rs_none,
                frustum,
                cam_pos: camera.pos,
                use_hiz,
                view,
                show_furniture: options.scene.show_furniture,
            })
        })
    }

    pub(super) fn update_water_frame_cbs(
        &self,
        frame: &FrameInputs<'_>,
        ssr_active: bool,
    ) -> Result<()> {
        unbind_ps_srvs(&self.gpu.ctx);
        let mut eval_env = frame.eval_env.clone();
        if !frame.options.atmosphere.enable_wet_surfaces {
            eval_env.wetness_0 = 0.0;
            eval_env.wetness_1 = 0.0;
        }
        let water_bytes = pack_water_parameter_dynamic(
            frame.w,
            frame.h,
            frame.elapsed_sec,
            ssr_active,
            &eval_env,
            frame.level_scale,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_water, &water_bytes)?;
        let ambient_extra_bytes = pack_ambient_extra_water(frame.view, &eval_env);
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_ambient_extra_water,
            &ambient_extra_bytes,
        )
    }
}
