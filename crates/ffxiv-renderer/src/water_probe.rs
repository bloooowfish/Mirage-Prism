use super::*;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_COMPARISON_ALWAYS, D3D11_COMPARISON_NEVER, D3D11_DEPTH_STENCIL_DESC, D3D11_VIEWPORT,
};

impl Renderer {
    pub fn stage3_queue_water_probe(&mut self, camera: &Camera) -> Result<()> {
        self.scratch.water_occ.invalidate();
        self.stage3_read_water_probe(camera, true);
        self.submit_depth_probe(camera, false)?;
        Ok(())
    }

    fn submit_depth_probe(&mut self, camera: &Camera, visible: bool) -> Result<usize> {
        // Reuse the native full-screen geometry and its view-position shader.
        self.render_viewpos_and_gtao(
            camera,
            RenderOptions {
                postfx: PostFxOptions {
                    enable_gtao: false,
                    enable_taa: false,
                    ..Default::default()
                },
                ..Default::default()
            },
            false,
        )?;
        let ctx = &self.gpu.ctx;
        let mut desc = D3D11_DEPTH_STENCIL_DESC::default();
        let mut depth_test = None;
        // SAFETY: The immediate context, depth surface and pipeline states belong to the
        // same offscreen renderer. The descriptor and viewport remain live through their calls.
        unsafe {
            self.states.ds_disabled.GetDesc(&mut desc);
            desc.DepthEnable = true.into();
            desc.DepthFunc = if visible {
                D3D11_COMPARISON_ALWAYS
            } else {
                D3D11_COMPARISON_NEVER
            };
            self.gpu
                .device
                .CreateDepthStencilState(&desc, Some(&mut depth_test))?;
            ctx.OMSetRenderTargets(None, &self.gpu.targets.depth_dsv);
            ctx.OMSetDepthStencilState(depth_test.as_ref(), 0);
            ctx.RSSetState(&self.states.raster.cull_none);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: 160.0,
                Height: 96.0,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            ctx.PSSetShader(None, None);
        }
        let tracker = &mut self.scratch.water_occ;
        let slot = tracker
            .begin_probe(ctx)
            .context("missing D3D11 water query")?;
        // SAFETY: The retained native quad has six u16 indices starting at zero.
        unsafe {
            ctx.DrawIndexed(6, 0, 0);
        }
        tracker.end_probe(ctx, slot, self.scene_gpu.anim_motion_epoch, true);
        Ok(slot)
    }

    pub fn stage3_check_pending_water_query(&mut self, camera: &Camera) -> Result<()> {
        self.scratch.water_occ.invalidate();
        self.stage3_read_water_probe(camera, true);
        let first = self.submit_depth_probe(camera, false)?;
        let second = self.submit_depth_probe(camera, true)?;
        assert_ne!(first, second);
        self.finish_gpu()?;
        let tracker = &mut self.scratch.water_occ;
        let (_, frustum, _) = tracker.active_view.unwrap();
        tracker.poll_slot(&self.gpu.ctx, first);
        assert!(tracker.cached.is_some_and(|old| !old.visible));
        assert!(tracker.slots[second].pending);
        assert!(!tracker.is_occluded_for(camera.pos, &frustum, true));
        tracker.poll_slot(&self.gpu.ctx, second);
        assert!(tracker.cached.is_some_and(|new| new.visible));
        assert!(!tracker.is_occluded_for(camera.pos, &frustum, true));
        Ok(())
    }

    pub fn stage3_read_water_probe(&mut self, camera: &Camera, use_hiz: bool) -> bool {
        let vp = camera.projection_matrix(160.0 / 96.0) * camera.view_matrix();
        let frustum = Frustum::from_view_proj(vp);
        self.collect_visible_opaque_batches(&frustum, camera.pos, use_hiz, true);
        self.scratch
            .water_occ
            .is_occluded_for(camera.pos, &frustum, true)
    }

    pub fn stage3_water_draw_wanted(&self, camera: &Camera, use_hiz: bool) -> bool {
        let vp = camera.projection_matrix(160.0 / 96.0) * camera.view_matrix();
        self.has_visible_forward_batches(
            &Frustum::from_view_proj(vp),
            camera.pos,
            use_hiz,
            true,
            "water",
        )
    }
}
