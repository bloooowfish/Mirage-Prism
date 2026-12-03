use super::*;
use crate::renderer::{PostFxOptions, RenderOptions, Renderer};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_USAGE_DEFAULT,
};

impl Renderer {
    pub fn stage3_reset_ao(&mut self) {
        self.gtao.reset_history();
    }

    pub fn stage3_idle_ao(&mut self, camera: &Camera, frame: u32) -> Result<()> {
        self.history.frame_index = frame;
        let previous = self.gtao.ao_srv().clone();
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
        assert_eq!(self.gtao.ao_srv(), &previous);
        Ok(())
    }

    pub fn stage3_bound_depth_is_wet(&self) -> Option<bool> {
        let prev_idx = 1 - self.gtao.curr_idx;
        let (expected_hw, expected_hh) =
            gtao_half_extent(self.gtao.targets.width, self.gtao.targets.height);
        assert_eq!(
            (self.gtao.targets.half_width, self.gtao.targets.half_height),
            (expected_hw, expected_hh)
        );
        self.gtao
            .bound_temporal_depth
            .as_ref()
            .map(|(srv, is_wet)| {
                assert_eq!(srv, &self.gtao.targets.half_depth_srv[prev_idx]);
                *is_wet
            })
    }

    pub fn stage3_ao(
        &mut self,
        camera: &Camera,
        frame: u32,
        enabled: bool,
        wet: bool,
    ) -> Result<&'static str> {
        self.history.frame_index = frame;
        self.render_viewpos_and_gtao(
            camera,
            RenderOptions {
                postfx: PostFxOptions {
                    enable_gtao: enabled,
                    enable_taa: true,
                    gtao_quality: GtaoQuality::High,
                    ..Default::default()
                },
                ..Default::default()
            },
            wet,
        )?;
        let mut shader = None;
        // SAFETY: The immediate context writes its retained CS reference to this initialized local.
        unsafe {
            self.gpu.ctx.CSGetShader(&mut shader, None, None);
        }
        let shader = shader.expect("AO or velocity shader bound");
        Ok(if shader == self.gtao.cs_pack {
            "pack"
        } else if shader == self.gtao.cs_taa {
            "temporal"
        } else if shader == self.gtao.cs_velocity {
            "velocity"
        } else {
            "unexpected shader"
        })
    }

    pub fn stage3_fail_ao(&mut self, camera: &Camera, frame: u32) -> Result<()> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 256,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut cb = None;
        // SAFETY: The initialized descriptor and output pointer live through device creation.
        unsafe {
            self.gpu.device.CreateBuffer(&desc, None, Some(&mut cb))?;
        }
        let good = std::mem::replace(&mut self.gtao.cb_const, cb.unwrap());
        let previous = self.gtao.ao_srv().clone();
        let failure = self.stage3_ao(camera, frame, true, false);
        self.gtao.cb_const = good;
        assert!(
            failure.is_err(),
            "WRITE_DISCARD must reject a default-usage buffer"
        );
        assert_eq!(
            self.gtao.ao_srv(),
            &previous,
            "failed dispatch published a new AO target"
        );
        Ok(())
    }
}
