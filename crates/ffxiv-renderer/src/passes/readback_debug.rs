use anyhow::{Result, anyhow};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, ID3D11ShaderResourceView, ID3D11Texture2D,
};

use super::Renderer;
use crate::renderer::d3d_helpers::{create_staging_readback, update_dynamic_buffer};
use crate::renderer::frame_state::FrameInputs;
use crate::renderer::types::{PresentParam, RenderOptions};

impl Renderer {
    pub(super) fn render_debug_present(
        &self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let present_param = PresentParam {
            mode: frame.options.scene.debug_mode,
            exposure: frame.options.postfx.exposure,
            width: frame.w,
            height: frame.h,
        };
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_present,
            bytemuck::bytes_of(&present_param),
        )?;

        // SAFETY: The debug shader writes the present target while reading separate frame textures.
        // Its procedural triangle uses three vertex IDs and no vertex buffers.
        unsafe {
            self.gpu.ctx.RSSetViewports(Some(&[*frame.vp]));
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&[Some(self.gpu.targets.present_rtv.clone())]), None);
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_disabled, 0);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_none);
            self.gpu.ctx.IASetInputLayout(None);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.VSSetShader(&self.shaders.present_vs, None);
            self.gpu.ctx.PSSetShader(&self.shaders.present_ps, None);
            self.gpu
                .ctx
                .PSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_present.clone())]));
            self.gpu.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.gpu.targets.hdr_srv.clone()),
                    Some(self.gpu.targets.gbuf_srv[0].clone()),
                    Some(self.gpu.targets.gbuf_srv[1].clone()),
                    Some(self.gpu.targets.gbuf_srv[2].clone()),
                    Some(self.gpu.targets.light_diff_srv.clone()),
                    Some(self.gpu.targets.depth_copy_srv.clone()),
                    Some(active_occlusion_srv.clone()),
                    Some(self.gpu.targets.shadow_mask_srv.clone()),
                ]),
            );
            self.gpu.ctx.Draw(3, 0);
        }
        Ok(())
    }

    pub fn captured_adapt_lum(&self, options: &RenderOptions) -> Option<f32> {
        if options.scene.debug_mode != 1 || !options.postfx.enable_auto_exposure {
            return None;
        }
        self.post.captured_adapt_lum(&self.gpu.ctx)
    }

    pub fn readback_rgba8(&self) -> Result<(u32, u32, Vec<u8>)> {
        let src_tex: ID3D11Texture2D = if let Some(t) = &self.gpu.targets.present_tex {
            t.clone()
        } else if let Some(sc) = &self.gpu.swap_chain {
            // SAFETY: Index zero is the backbuffer of this retained swap chain; GetBuffer returns an
            // owned 2D texture reference.
            unsafe { sc.GetBuffer(0)? }
        } else {
            return Err(anyhow!("No present texture available for readback"));
        };

        let width = self.gpu.targets.width;
        let height = self.gpu.targets.height;
        let w = width as usize;
        let h = height as usize;
        let mut rgba = vec![0u8; w * h * 4];
        let staging = match self.gpu.targets.staging_readback.get() {
            Some(staging) => staging,
            None => {
                let created = create_staging_readback(&self.gpu.device, width, height)?;
                self.gpu.targets.staging_readback.get_or_init(|| created)
            }
        };

        // SAFETY: The staging and present textures have matching RGBA8 dimensions. A read mapping
        // provides at least width * 4 bytes per row, stepped by RowPitch and copied before Unmap.
        unsafe {
            self.gpu.ctx.CopyResource(staging, &src_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu
                .ctx
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let src_ptr = mapped.pData.cast::<u8>();
            let pitch = mapped.RowPitch as usize;
            for y in 0..h {
                let row = std::slice::from_raw_parts(src_ptr.add(y * pitch), w * 4);
                let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
                dst.copy_from_slice(row);
                for x in 0..w {
                    dst[x * 4 + 3] = 255;
                }
            }
            self.gpu.ctx.Unmap(staging, 0);
        }

        Ok((width, height, rgba))
    }
}
