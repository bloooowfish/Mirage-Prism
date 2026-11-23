use super::*;

pub(in crate::renderer) struct ShadowDepthPass<'a> {
    pub device: &'a ID3D11Device,
    pub ctx: &'a ID3D11DeviceContext,
    pub shaders: &'a ShaderCache,
    pub depth_state: &'a ID3D11DepthStencilState,
    pub back: &'a ID3D11RasterizerState,
    pub two_sided: &'a ID3D11RasterizerState,
    pub projection: &'a ID3D11Buffer,
    pub instances: &'a ID3D11Buffer,
    pub scratch: &'a mut [f32],
    pub batches: &'a [PreparedBatch],
    pub show_furniture: bool,
}

pub(in crate::renderer) trait ShadowWriter {
    fn create_target(&self, size: u32) -> Result<ShadowTexture>;
    fn bake(&mut self, entry: &BakedLocalShadow, indices: &mut Vec<usize>) -> Result<()>;
}

impl ShadowWriter for ShadowDepthPass<'_> {
    fn create_target(&self, size: u32) -> Result<ShadowTexture> {
        create_depth_target(self.device, size)
    }

    /// Submit every face before exposing the entry to the lighting pass.
    fn bake(&mut self, entry: &BakedLocalShadow, indices: &mut Vec<usize>) -> Result<()> {
        // SAFETY: The depth view and pipeline objects share this immediate context's device.
        // Subsequent draws bind their own vertex layout and buffers before submission.
        unsafe {
            self.ctx.OMSetDepthStencilState(self.depth_state, 0);
            self.ctx.VSSetShader(&self.shaders.shadow_depth_vs, None);
            self.ctx.PSSetShader(None, None);
            self.ctx.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
            self.ctx
                .ClearDepthStencilView(&entry.dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
            self.ctx.OMSetRenderTargets(None, Some(&entry.dsv));
        }
        let proj = match entry.kind {
            BakedShadowKind::Omni | BakedShadowKind::Spot => {
                perspective_rh_d3d11(entry.spot_fov_rad, 1.0, entry.near, entry.far)
            }
            BakedShadowKind::Plane => {
                let [hx, hy] = entry.plane_half_extents;
                ortho_rh_d3d11(-hx, hx, -hy, hy, entry.near, entry.far)
            }
        };
        let directions: &[Vec3] = if entry.kind == BakedShadowKind::Omni {
            &TETRA_FACES
        } else {
            std::slice::from_ref(&entry.light_dir)
        };
        let result = directions
            .iter()
            .enumerate()
            .try_for_each(|(face, &direction)| {
                let viewport = shadow_tile_viewport(entry.kind, face, entry.tile_size);
                let view = shadow_look_at_rh_dir(entry.light_pos, direction, entry.light_up);
                render_depth_batches(
                    self.ctx,
                    viewport,
                    view,
                    proj,
                    self.shaders,
                    self.back,
                    self.two_sided,
                    self.projection,
                    self.instances,
                    self.scratch,
                    indices,
                    self.batches,
                    self.show_furniture,
                    entry,
                )
            });
        // SAFETY: A null depth view and zero color views release the current output bindings.
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
        }
        result
    }
}

fn shadow_tile_viewport(kind: BakedShadowKind, face: usize, tile_size: u32) -> D3D11_VIEWPORT {
    // Retail CommandSetViewport 0x14022BB93/0x14022BBA8 adds half a pixel to the
    // integer viewport origin. Projected lights keep unshifted atlas sampling UVs.
    let origin = if kind == BakedShadowKind::Plane {
        0.5
    } else {
        0.0
    };
    let size = tile_size as f32;
    D3D11_VIEWPORT {
        TopLeftX: (face % 2) as f32 * size + origin,
        TopLeftY: (face / 2) as f32 * size + origin,
        Width: size,
        Height: size,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_shadow_viewport_offsets_only_its_origin() {
        let flat = shadow_tile_viewport(BakedShadowKind::Plane, 0, 512);
        assert_eq!((flat.TopLeftX, flat.TopLeftY), (0.5, 0.5));
        assert_eq!((flat.Width, flat.Height), (512.0, 512.0));
        assert_eq!((flat.MinDepth, flat.MaxDepth), (0.0, 1.0));
        let omni = shadow_tile_viewport(BakedShadowKind::Omni, 3, 512);
        assert_eq!((omni.TopLeftX, omni.TopLeftY), (512.0, 512.0));
    }
}
