use super::*;

pub(crate) struct ShadowDepthPass<'a> {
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
    pub characters: Option<&'a mut crate::renderer::character::CharacterGpuRuntime>,
    pub show_furniture: bool,
}

pub trait ShadowWriter {
    fn create_target(&self, size: u32) -> Result<ShadowTexture>;
    fn bake(&mut self, entry: &BakedLocalShadow, indices: &mut Vec<usize>) -> Result<()>;

    fn supports_static_base(&self) -> bool {
        false
    }

    fn bake_static_and_dynamic(
        &mut self,
        entry: &BakedLocalShadow,
        static_target: &ShadowTexture,
        indices: &mut Vec<usize>,
    ) -> Result<()> {
        let _ = static_target;
        self.bake(entry, indices)
    }

    fn bake_from_static_base(
        &mut self,
        entry: &BakedLocalShadow,
        static_target: &ShadowTexture,
        indices: &mut Vec<usize>,
    ) -> Result<()> {
        let _ = static_target;
        self.bake(entry, indices)
    }
}

impl ShadowDepthPass<'_> {
    fn bake_faces(
        &mut self,
        entry: &BakedLocalShadow,
        target_dsv: &ID3D11DepthStencilView,
        clear_depth: bool,
        filter: CasterFilter,
        indices: &mut Vec<usize>,
    ) -> Result<()> {
        collect_light_candidate_batches(self.batches, entry, self.show_furniture, filter, indices);
        let cand_len = indices.len();
        let has_chara_casters = filter != CasterFilter::StaticOnly
            && entry.include_furniture_casters
            && self
                .characters
                .as_deref()
                .is_some_and(|c| c.has_shadow_casters());
        if clear_depth {
            // SAFETY: target_dsv is a writable depth view belonging to this context's device.
            unsafe {
                self.ctx
                    .ClearDepthStencilView(target_dsv, D3D11_CLEAR_DEPTH.0, 1.0, 0);
            }
        }
        if cand_len == 0 && !has_chara_casters {
            return Ok(());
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
        let proj_t = proj.transpose();
        crate::renderer::d3d_helpers::update_dynamic_buffer(
            self.ctx,
            self.projection,
            cast_slice(&proj_t.to_cols_array()),
        )?;

        // SAFETY: The depth view and pipeline objects share this immediate context's device.
        // Subsequent draws bind their own vertex layout and buffers via ShadowBindCache.
        unsafe {
            self.ctx.OMSetDepthStencilState(self.depth_state, 0);
            self.ctx.VSSetShader(&self.shaders.shadow_depth_vs, None);
            self.ctx.PSSetShader(None, None);
            self.ctx.VSSetConstantBuffers(
                0,
                Some(&[Some(self.projection.clone()), Some(self.instances.clone())]),
            );
            self.ctx.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
            self.ctx.OMSetRenderTargets(None, Some(target_dsv));
        }

        let directions: &[Vec3] = if entry.kind == BakedShadowKind::Omni {
            &TETRA_FACES
        } else {
            std::slice::from_ref(&entry.light_dir)
        };
        let mut result = if cand_len > 0 {
            let mut cache = ShadowBindCache::default();
            let mut state = ShadowFaceState {
                ctx: self.ctx,
                shaders: self.shaders,
                rs_shadow_back: self.back,
                rs_shadow_none: self.two_sided,
                cb_instancing: self.instances,
                instance_scratch: self.scratch,
                batches: self.batches,
                show_furniture: self.show_furniture,
                entry,
                filter,
                cand_len,
            };
            let bg_res = directions
                .iter()
                .enumerate()
                .try_for_each(|(face, &direction)| {
                    let viewport = shadow_tile_viewport(entry.kind, face, entry.tile_size);
                    let view = shadow_look_at_rh_dir(entry.light_pos, direction, entry.light_up);
                    render_depth_face(
                        &mut state,
                        &mut cache,
                        viewport,
                        view,
                        &entry.face_frustums[face],
                        indices,
                    )
                });
            cache.finish(self.ctx, self.shaders);
            bg_res
        } else {
            Ok(())
        };
        if result.is_ok()
            && has_chara_casters
            && let Some(chara) = self.characters.as_deref_mut()
        {
            result = directions
                .iter()
                .enumerate()
                .try_for_each(|(face, &direction)| {
                    let viewport = shadow_tile_viewport(entry.kind, face, entry.tile_size);
                    let view = shadow_look_at_rh_dir(entry.light_pos, direction, entry.light_up);
                    chara
                        .draw_shadow_face(&crate::renderer::character::CharaShadowFaceParams {
                            device: self.device,
                            ctx: self.ctx,
                            cb_shadow_proj: self.projection,
                            rs_cull_back: self.back,
                            rs_cull_none: self.two_sided,
                            viewport,
                            light_view: view,
                            frustum: &entry.face_frustums[face],
                            is_local_shadow: true,
                        })
                        .map(|_| ())
                });
        }
        // SAFETY: A null depth view and zero color views release the current output bindings.
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
        }
        result
    }
}

fn copy_dsv_depth(
    ctx: &ID3D11DeviceContext,
    dst_dsv: &ID3D11DepthStencilView,
    src_dsv: &ID3D11DepthStencilView,
) -> Result<()> {
    // SAFETY: Both DSVs belong to this device, are unbound from OM targets, and wrap
    // identically formatted and sized R16_TYPELESS depth textures.
    unsafe {
        let dst = dst_dsv.GetResource()?;
        let src = src_dsv.GetResource()?;
        ctx.CopyResource(&dst, &src);
    }
    Ok(())
}

impl ShadowWriter for ShadowDepthPass<'_> {
    fn create_target(&self, size: u32) -> Result<ShadowTexture> {
        create_depth_target(self.device, size)
    }

    /// Submit every face before exposing the entry to the lighting pass.
    fn bake(&mut self, entry: &BakedLocalShadow, indices: &mut Vec<usize>) -> Result<()> {
        self.bake_faces(entry, &entry.dsv, true, CasterFilter::All, indices)
    }

    fn supports_static_base(&self) -> bool {
        true
    }

    fn bake_static_and_dynamic(
        &mut self,
        entry: &BakedLocalShadow,
        static_target: &ShadowTexture,
        indices: &mut Vec<usize>,
    ) -> Result<()> {
        self.bake_faces(
            entry,
            &static_target.0,
            true,
            CasterFilter::StaticOnly,
            indices,
        )?;
        copy_dsv_depth(self.ctx, &entry.dsv, &static_target.0)?;
        self.bake_faces(entry, &entry.dsv, false, CasterFilter::DynamicOnly, indices)
    }

    fn bake_from_static_base(
        &mut self,
        entry: &BakedLocalShadow,
        static_target: &ShadowTexture,
        indices: &mut Vec<usize>,
    ) -> Result<()> {
        copy_dsv_depth(self.ctx, &entry.dsv, &static_target.0)?;
        self.bake_faces(entry, &entry.dsv, false, CasterFilter::DynamicOnly, indices)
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
