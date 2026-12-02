mod bank1;
use crate::renderer::frame_state::FrameInputs;
use anyhow::Result;
use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CLEAR_DEPTH, D3D11_VIEWPORT, ID3D11DepthStencilView, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

use super::culling::Frustum;
use super::culling::light_volume::{
    CachedLightGeom, DepthSideMode, ScissorProjection, intersect_rects, project_aabb_scissor,
    project_obb_scissor,
};
use super::d3d_helpers::{create_shadow_depth_target, unbind_ps_srvs, update_dynamic_buffer};
use super::params::{
    DirShadowContext, compute_directional_shadow_plan, compute_light_scissor,
    compute_shadow_matrices_from_focus, pack_csm_resolve_param, pack_directional_light_param,
    pack_directional_shadow_param, pack_fake_specular_param, pack_local_light_param_with_slot,
};
use super::types::{DIR_SHADOW_CASCADE_COUNT, ShadowSoftness};
use super::{CachedDirShadow, CachedDirShadowCascade, Renderer};
use crate::renderer::camera::pack_common_parameter_scaled;
use crate::renderer::omni_shadow::{BakedLocalShadow, BakedShadowKind, pack_omni_shadow_param};
use crate::scene::{SceneLight, SceneLightShape};

struct LightBankTargets {
    light_diff_rtv: ID3D11RenderTargetView,
    light_spec_rtv: ID3D11RenderTargetView,
    depth_dsv: ID3D11DepthStencilView,
    depth_copy_srv: ID3D11ShaderResourceView,
    occlusion_srv: ID3D11ShaderResourceView,
    gbuf_0: ID3D11ShaderResourceView,
    gbuf_1: ID3D11ShaderResourceView,
    gbuf_2: ID3D11ShaderResourceView,
    gbuf_3: ID3D11ShaderResourceView,
    gbuf_4: ID3D11ShaderResourceView,
    light_draw_cb: windows::Win32::Graphics::Direct3D11::ID3D11Buffer,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum VolMeshKind {
    Quad,
    Sphere,
    Cone,
    Box,
}

#[derive(Clone, Copy)]
struct PreparedLocalLight {
    light_idx: usize,
    l_scale: f32,
    vol_mesh: VolMeshKind,
    depth_mode: DepthSideMode,
    vol_world: Mat4,
    scissor: RECT,
}

struct LocalLightPipeline<'a> {
    vs: &'a ID3D11VertexShader,
    ps: &'a ID3D11PixelShader,
    layout: &'a ID3D11InputLayout,
    use_shadow_cbs: bool,
    use_noao: bool,
    t9: Option<ID3D11ShaderResourceView>,
    t10: Option<ID3D11ShaderResourceView>,
    s8: &'a ID3D11SamplerState,
    s9: &'a ID3D11SamplerState,
}

struct LocalLightBindCache {
    cur_mesh: Option<VolMeshKind>,
    cur_depth_mode: Option<DepthSideMode>,
    cur_vs_ptr: usize,
    cur_ps_ptr: usize,
    cur_layout_ptr: usize,
    cur_vs_cb_vol: Option<bool>,
    cur_use_shadow_cbs: Option<bool>,
    cur_srv_layout_noao: Option<bool>,
    cur_s8_ptr: usize,
    cur_s9_ptr: usize,
    cur_t9_ptr: usize,
    cur_t10_ptr: usize,
    cur_scissor: Option<RECT>,
}

fn classify_light_volume_and_scissor(
    geom: &CachedLightGeom,
    l: &SceneLight,
    frame: &FrameInputs<'_>,
    sp: ScissorProjection,
    cam_margin: f32,
) -> Option<(VolMeshKind, DepthSideMode, Mat4, RECT)> {
    let cam_pos = frame.camera.pos;
    let cam_far = frame.camera.far;
    let pad = sp.near * 2.0 + 0.05;

    match *geom {
        CachedLightGeom::Point {
            pos,
            radius,
            aabb_min,
            aabb_max,
            world,
        } => {
            let pos_v = (frame.view * Vec4::from((pos, 1.0))).truncate();
            let scissor = if pos_v.z + l.effective_range < -(sp.near + 0.05) {
                compute_light_scissor(
                    pos_v,
                    l.effective_range,
                    sp.proj,
                    sp.near,
                    sp.width,
                    sp.height,
                )?
            } else {
                project_aabb_scissor(aabb_min, aabb_max, sp, cam_pos)?
            };
            let cam_dist = cam_pos.distance(pos);
            let (mesh, side, vol_world) = if cam_dist > radius + cam_margin {
                (VolMeshKind::Sphere, DepthSideMode::Front, world)
            } else if cam_dist + radius < cam_far * 0.92 && cam_dist < radius - cam_margin {
                (VolMeshKind::Sphere, DepthSideMode::Back, world)
            } else {
                (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
            };
            Some((mesh, side, vol_world, scissor))
        }
        CachedLightGeom::Spot {
            cone,
            fallback_radius,
            fallback_world,
            aabb_min,
            aabb_max,
            ..
        } => {
            if let Some(cone) = cone {
                let scissor =
                    project_obb_scissor(&cone.corners(), sp, cone.contains_bbox(cam_pos, pad))?;
                let side = cone.depth_side(cam_pos, cam_margin, cam_far);
                let (mesh, vol_world) = if side == DepthSideMode::Quad {
                    (VolMeshKind::Quad, Mat4::IDENTITY)
                } else {
                    (VolMeshKind::Cone, cone.world)
                };
                Some((mesh, side, vol_world, scissor))
            } else {
                let pos_v = (frame.view * Vec4::from((l.position, 1.0))).truncate();
                let scissor = if pos_v.z + l.effective_range < -(sp.near + 0.05) {
                    compute_light_scissor(
                        pos_v,
                        l.effective_range,
                        sp.proj,
                        sp.near,
                        sp.width,
                        sp.height,
                    )?
                } else {
                    project_aabb_scissor(aabb_min, aabb_max, sp, cam_pos)?
                };
                let cam_dist = cam_pos.distance(l.position);
                let (mesh, side, vol_world) = if cam_dist > fallback_radius + cam_margin {
                    (VolMeshKind::Sphere, DepthSideMode::Front, fallback_world)
                } else if cam_dist + fallback_radius < cam_far * 0.92
                    && cam_dist < fallback_radius - cam_margin
                {
                    (VolMeshKind::Sphere, DepthSideMode::Back, fallback_world)
                } else {
                    (VolMeshKind::Quad, DepthSideMode::Quad, Mat4::IDENTITY)
                };
                Some((mesh, side, vol_world, scissor))
            }
        }
        CachedLightGeom::Line { vol } => {
            let scissor =
                project_obb_scissor(&vol.corners(), sp, vol.contains_camera(cam_pos, pad))?;
            let side = vol.depth_side(cam_pos, cam_margin, cam_far);
            let (mesh, vol_world) = if side == DepthSideMode::Quad {
                (VolMeshKind::Quad, Mat4::IDENTITY)
            } else {
                (VolMeshKind::Box, vol.world)
            };
            Some((mesh, side, vol_world, scissor))
        }
        CachedLightGeom::Flat { vol, .. } => {
            let scissor =
                project_obb_scissor(&vol.corners(), sp, vol.contains_camera(cam_pos, pad))?;
            let side = vol.depth_side(cam_pos, cam_margin, cam_far);
            let (mesh, vol_world) = if side == DepthSideMode::Quad {
                (VolMeshKind::Quad, Mat4::IDENTITY)
            } else {
                (VolMeshKind::Box, vol.world)
            };
            Some((mesh, side, vol_world, scissor))
        }
    }
}

impl Renderer {
    fn render_directional_shadow_mask(
        &mut self,
        frame: &FrameInputs<'_>,
        key_dir: Vec3,
    ) -> Result<()> {
        let target_size = frame.options.shadow_resolution.dir_map_size();
        if self.scene_gpu.shadow_map_size != target_size {
            let (shadow_dsvs, shadow_srv) =
                create_shadow_depth_target(&self.gpu.device, target_size)?;
            self.scene_gpu.shadow_dsvs = shadow_dsvs;
            self.scene_gpu.shadow_srv = shadow_srv;
            self.scene_gpu.shadow_map_size = target_size;
            self.scene_gpu.cached_dir_shadow = None;
        }
        let (shadow_from_view, count, fade_start, fade_end) =
            self.update_dir_shadow_cascades(frame, key_dir)?;
        let resolve_bytes = pack_csm_resolve_param(
            &shadow_from_view,
            count,
            fade_start,
            fade_end,
            self.scene_gpu.shadow_map_size,
            frame.options.shadow_softness,
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_csm_resolve, &resolve_bytes)?;
        let dir_shadow_bytes = pack_directional_shadow_param(shadow_from_view[0]);
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_dir_shadow,
            &dir_shadow_bytes,
        )?;

        // SAFETY: All shadow cascade DSVs are detached before binding the shadow array SRV; the
        // fullscreen triangle matches the frame RTV and DSV dimensions.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu.ctx.RSSetViewports(Some(&[*frame.vp]));
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.shadow_mask_rtv, &[1.0, 1.0, 1.0, 1.0]);
            self.gpu.ctx.OMSetRenderTargets(
                Some(&[Some(self.gpu.targets.shadow_mask_rtv.clone())]),
                Some(&self.gpu.targets.depth_dsv),
            );
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_local_light, 0);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.IASetInputLayout(None);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu
                .ctx
                .VSSetShader(&self.shaders.dir_shadow_csm_vs, None);
            self.gpu
                .ctx
                .PSSetShader(&self.shaders.dir_shadow_csm_ps, None);
            self.gpu.ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_common.clone()),
                    Some(self.scratch.cb_camera.clone()),
                    Some(self.scratch.cb_csm_resolve.clone()),
                ]),
            );
            self.gpu.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(self.gpu.targets.depth_copy_srv.clone()),
                    Some(self.scene_gpu.shadow_srv.clone()),
                ]),
            );
            self.gpu
                .ctx
                .PSSetSamplers(0, Some(&[Some(self.states.shadow_cmp_sampler.clone())]));
            self.gpu.ctx.Draw(3, 0);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        Ok(())
    }

    fn update_dir_shadow_cascades(
        &mut self,
        frame: &FrameInputs<'_>,
        key_dir: Vec3,
    ) -> Result<([Mat4; DIR_SHADOW_CASCADE_COUNT], usize, f32, f32)> {
        let aspect = frame.w / frame.h.max(1.0);
        let plan = compute_directional_shadow_plan(&DirShadowContext {
            camera: frame.camera,
            aspect,
            key_dir,
            bounds_min: self.scene_gpu.bounds_min,
            bounds_max: self.scene_gpu.bounds_max,
            territory_id: self.scene_gpu.territory_id,
            is_indoor_housing: self.scene_gpu.env.is_indoor_housing,
            map_size: self.scene_gpu.shadow_map_size,
            max_cascades: frame.options.shadow_cascades.cascade_count(),
        });
        let show_furniture = frame.options.show_furniture;
        let anim_epoch = self.scene_gpu.anim_motion_epoch;
        let mut next_cascades = self
            .scene_gpu
            .cached_dir_shadow
            .as_ref()
            .map_or([None; DIR_SHADOW_CASCADE_COUNT], |c| c.cascades);
        for slot in &mut next_cascades[plan.count..] {
            *slot = None;
        }

        let inv_view = frame.view.inverse();
        let tex_bias = Mat4::from_cols(
            Vec4::new(0.5, 0.0, 0.0, 0.0),
            Vec4::new(0.0, -0.5, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.5, 0.5, 0.0, 1.0),
        );
        let mut shadow_from_view = [Mat4::IDENTITY; DIR_SHADOW_CASCADE_COUNT];

        for ci in 0..plan.count {
            let spec = plan.cascades[ci];
            let hit = next_cascades[ci].filter(|c| {
                c.show_furniture == show_furniture
                    && c.anim_epoch == anim_epoch
                    && c.key_dir.dot(key_dir) >= 0.99999
                    && c.focus.distance(spec.focus) <= spec.cache_tol_center
                    && (c.ext - spec.ext).abs() <= spec.cache_tol_ext
            });
            let (sv, sp) = if let Some(c) = hit {
                (c.shadow_view, c.shadow_proj)
            } else {
                let (sv, sp) = compute_shadow_matrices_from_focus(
                    spec.focus,
                    spec.ext,
                    spec.eye_dist,
                    spec.far_z,
                    key_dir,
                );
                self.render_dir_shadow_cascade(ci, sv, sp, show_furniture)?;
                next_cascades[ci] = Some(CachedDirShadowCascade {
                    shadow_view: sv,
                    shadow_proj: sp,
                    focus: spec.focus,
                    ext: spec.ext,
                    key_dir,
                    show_furniture,
                    anim_epoch,
                });
                (sv, sp)
            };
            shadow_from_view[ci] = tex_bias * sp * sv * inv_view;
        }
        self.scene_gpu.cached_dir_shadow = Some(CachedDirShadow {
            cascades: next_cascades,
        });
        Ok((shadow_from_view, plan.count, plan.fade_start, plan.fade_end))
    }

    fn render_dir_shadow_cascade(
        &mut self,
        cascade_idx: usize,
        shadow_view: Mat4,
        shadow_proj: Mat4,
        show_furniture: bool,
    ) -> Result<()> {
        let sp_t = shadow_proj.transpose();
        update_dynamic_buffer(
            &self.gpu.ctx,
            &self.scratch.cb_shadow_proj,
            cast_slice(&sp_t.to_cols_array()),
        )?;

        let shadow_frustum = Frustum::from_view_proj(shadow_proj * shadow_view);
        let map_size = self.scene_gpu.shadow_map_size as f32;
        let shadow_vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: map_size,
            Height: map_size,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // SAFETY: The cascade slice DSV is bound as a depth-only target at its own viewport size,
        // with no pixel shader or color output.
        unsafe {
            self.gpu.ctx.ClearDepthStencilView(
                &self.scene_gpu.shadow_dsvs[cascade_idx],
                D3D11_CLEAR_DEPTH.0,
                1.0,
                0,
            );
            self.gpu.ctx.RSSetViewports(Some(&[shadow_vp]));
            self.gpu
                .ctx
                .OMSetRenderTargets(None, Some(&self.scene_gpu.shadow_dsvs[cascade_idx]));
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_shadow_depth, 0);
            self.gpu
                .ctx
                .VSSetShader(&self.shaders.shadow_depth_vs, None);
            self.gpu.ctx.PSSetShader(None, None);
            self.gpu.ctx.VSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.scratch.cb_shadow_proj.clone()),
                    Some(self.scratch.cb_instancing.clone()),
                ]),
            );
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }

        let mut cur_cutout = false;
        for batch_idx in 0..self.scene_gpu.batches.len() {
            self.submit_dir_shadow_batch(
                batch_idx,
                shadow_view,
                &shadow_frustum,
                show_furniture,
                &mut cur_cutout,
            )?;
        }
        if cur_cutout {
            // SAFETY: Removing the cutout PS and its texture at slot zero ends the alpha-tested
            // shadow path before reuse.
            unsafe {
                self.gpu.ctx.PSSetShader(None, None);
                self.gpu.ctx.PSSetShaderResources(0, Some(&[None]));
            }
        }
        let _ = self.draw_character_dir_shadow(shadow_view, &shadow_frustum)?;
        Ok(())
    }

    fn submit_dir_shadow_batch(
        &mut self,
        batch_idx: usize,
        shadow_view: Mat4,
        shadow_frustum: &Frustum,
        show_furniture: bool,
        cur_cutout: &mut bool,
    ) -> Result<()> {
        self.scratch.active_indices_scratch.clear();
        {
            let batch = &self.scene_gpu.batches[batch_idx];
            if batch.mesh_index_count == 0 || batch.is_transparent {
                return Ok(());
            }
            if !batch.any_always_visible
                && !shadow_frustum.intersects_aabb(batch.batch_aabb_min, batch.batch_aabb_max)
            {
                return Ok(());
            }
            for (i, inst) in batch.instances.iter().enumerate() {
                if inst.visible
                    && inst.cast_dir_shadow
                    && (show_furniture || !inst.is_furniture)
                    && (inst.always_visible
                        || shadow_frustum.intersects_aabb(inst.aabb_min, inst.aabb_max))
                {
                    self.scratch.active_indices_scratch.push(i);
                }
            }
        }
        let active_len = self.scratch.active_indices_scratch.len();
        if active_len == 0 {
            return Ok(());
        }
        let (mesh_index_count, mesh_start_index) = {
            let batch = &self.scene_gpu.batches[batch_idx];
            let rs = if batch.two_sided {
                &self.states.raster.shadow_none
            } else {
                &self.states.raster.shadow_back
            };
            let cutout_setup = if batch.uses_discard {
                batch
                    .shadow_cutout_layout
                    .as_ref()
                    .zip(batch.cutout_srv.as_ref())
                    .zip(batch.cutout_sampler.as_ref())
            } else {
                None
            };
            // SAFETY: Cutout and depth-only shaders select their corresponding mesh layouts. All
            // three vertex streams have matching strides/offsets and the mesh owns its u16 indices.
            unsafe {
                self.gpu.ctx.RSSetState(rs);
                if let Some(((cutout_layout, srv), samp)) = cutout_setup {
                    if !*cur_cutout {
                        self.gpu
                            .ctx
                            .VSSetShader(&self.shaders.shadow_cutout_vs, None);
                        self.gpu
                            .ctx
                            .PSSetShader(&self.shaders.shadow_cutout_ps, None);
                        *cur_cutout = true;
                    }
                    self.gpu.ctx.IASetInputLayout(cutout_layout);
                    self.gpu
                        .ctx
                        .PSSetShaderResources(0, Some(&[Some(srv.clone())]));
                    self.gpu.ctx.PSSetSamplers(0, Some(&[Some(samp.clone())]));
                } else {
                    if *cur_cutout {
                        self.gpu
                            .ctx
                            .VSSetShader(&self.shaders.shadow_depth_vs, None);
                        self.gpu.ctx.PSSetShader(None, None);
                        self.gpu.ctx.PSSetShaderResources(0, Some(&[None]));
                        *cur_cutout = false;
                    }
                    self.gpu.ctx.IASetInputLayout(&batch.shadow_layout);
                }
                let vbs = [
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                    Some(batch.vb.clone()),
                ];
                self.gpu.ctx.IASetVertexBuffers(
                    0,
                    3,
                    Some(vbs.as_ptr()),
                    Some(batch.vb_strides.as_ptr()),
                    Some(batch.vb_offsets.as_ptr()),
                );
                self.gpu
                    .ctx
                    .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
            }
            (batch.mesh_index_count, batch.mesh_start_index)
        };

        let mut off = 0usize;
        while off < active_len {
            let count = (active_len - off).min(33);
            self.scratch.instance_scratch.fill(0.0);
            {
                let batch = &self.scene_gpu.batches[batch_idx];
                for (ci, &inst_idx) in self.scratch.active_indices_scratch[off..off + count]
                    .iter()
                    .enumerate()
                {
                    let inst = &batch.instances[inst_idx];
                    let mv_t = (shadow_view * inst.world).transpose();
                    let s_off = ci * 24;
                    self.scratch.instance_scratch[s_off..s_off + 4]
                        .copy_from_slice(&mv_t.x_axis.to_array());
                    self.scratch.instance_scratch[s_off + 4..s_off + 8]
                        .copy_from_slice(&mv_t.y_axis.to_array());
                    self.scratch.instance_scratch[s_off + 8..s_off + 12]
                        .copy_from_slice(&mv_t.z_axis.to_array());
                }
            }
            update_dynamic_buffer(
                &self.gpu.ctx,
                &self.scratch.cb_instancing,
                cast_slice(&self.scratch.instance_scratch),
            )?;
            // SAFETY: The shadow matrix buffer contains this chunk of up to 33 caster transforms
            // and the draw references the selected mesh's bound indices.
            unsafe {
                self.gpu.ctx.DrawIndexedInstanced(
                    mesh_index_count,
                    count as u32,
                    mesh_start_index,
                    0,
                    0,
                );
            }
            off += count;
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "remediation: split the legacy D3D11 pass and binding ownership"
    )]
    pub(super) fn render_directional_shadow_and_lighting(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let FrameInputs {
            view,
            eval_env,
            level_scale,
            vp,
            options,
            ..
        } = *frame;

        unbind_ps_srvs(&self.gpu.ctx);
        let key_dir = eval_env.sun_dir;
        if options.is_indoor {
            // SAFETY: The indoor clears target the frame's distinct shadow mask, diffuse light and
            // specular light RTVs with four-component clear colors.
            unsafe {
                self.gpu.ctx.ClearRenderTargetView(
                    &self.gpu.targets.shadow_mask_rtv,
                    &[1.0, 1.0, 1.0, 1.0],
                );
                self.gpu
                    .ctx
                    .ClearRenderTargetView(&self.gpu.targets.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
                self.gpu
                    .ctx
                    .ClearRenderTargetView(&self.gpu.targets.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
            }
            if eval_env.fake_specular_count > 0 {
                let lp_dummy = pack_directional_light_param(Vec3::Y, [0.0; 3], [0.0; 3]);
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_dummy)?;
                let fs_bytes = pack_fake_specular_param(
                    &eval_env.fake_specular_dirs_world,
                    &eval_env.fake_specular_colors,
                    view,
                );
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_fake_specular, &fs_bytes)?;
                let ps = &self.native.dir_fake_spec_ps[(eval_env.fake_specular_count - 1).min(2)];
                let light_rtvs = [
                    Some(self.gpu.targets.light_diff_rtv.clone()),
                    Some(self.gpu.targets.light_spec_rtv.clone()),
                ];
                // SAFETY: The indoor fake-specular quad has a single 12-byte stream and a six-index u16
                // buffer. Its color targets share the frame DSV extent.
                unsafe {
                    self.gpu
                        .ctx
                        .OMSetRenderTargets(Some(&light_rtvs), Some(&self.gpu.targets.depth_dsv));
                    self.gpu
                        .ctx
                        .OMSetDepthStencilState(&self.states.ds_dir_light, 1);
                    self.gpu.ctx.OMSetBlendState(
                        &self.states.bs_opaque,
                        Some(&[0.0; 4]),
                        0xFFFF_FFFF,
                    );
                    self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
                    self.gpu.ctx.RSSetViewports(Some(&[*vp]));
                    self.gpu.ctx.IASetInputLayout(&self.native.dir_layout);
                    let vb_stride = 12u32;
                    let vb_off = 0u32;
                    self.gpu.ctx.IASetVertexBuffers(
                        0,
                        1,
                        Some(&Some(self.native.quad_vb.clone())),
                        Some(&vb_stride),
                        Some(&vb_off),
                    );
                    self.gpu
                        .ctx
                        .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
                    self.gpu
                        .ctx
                        .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    self.gpu.ctx.VSSetShader(&self.native.dir_vs, None);
                    self.gpu
                        .ctx
                        .VSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_common.clone())]));
                    self.gpu.ctx.PSSetShader(ps, None);
                    self.gpu.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.scratch.cb_common.clone()),
                            Some(self.scratch.cb_camera.clone()),
                            Some(self.scratch.cb_dir_light.clone()),
                            Some(self.scratch.cb_dir_draw_zero.clone()),
                            Some(self.scratch.cb_fake_specular.clone()),
                        ]),
                    );
                    self.gpu.ctx.PSSetShaderResources(
                        0,
                        Some(&[
                            Some(self.gpu.targets.depth_copy_srv.clone()),
                            Some(self.states.spm_srv.clone()),
                            Some(self.gpu.targets.gbuf_srv[0].clone()),
                            Some(self.gpu.targets.gbuf_srv[1].clone()),
                            Some(self.gpu.targets.gbuf_srv[2].clone()),
                        ]),
                    );
                    self.gpu.ctx.PSSetSamplers(
                        0,
                        Some(&[
                            Some(self.states.point_clamp.clone()),
                            Some(self.states.point_clamp.clone()),
                            Some(self.states.point_clamp.clone()),
                            Some(self.states.point_clamp.clone()),
                        ]),
                    );
                    self.gpu.ctx.DrawIndexed(6, 0, 0);
                    self.gpu.ctx.OMSetRenderTargets(None, None);
                }
                unbind_ps_srvs(&self.gpu.ctx);
            }
            let _ = active_occlusion_srv;
            return Ok(());
        }
        if options.enable_shadows {
            self.render_directional_shadow_mask(frame, key_dir)?;
        } else {
            // SAFETY: With shadows disabled the frame retains the mask RTV being cleared to four white
            // components.
            unsafe {
                self.gpu.ctx.ClearRenderTargetView(
                    &self.gpu.targets.shadow_mask_rtv,
                    &[1.0, 1.0, 1.0, 1.0],
                );
            }
        }

        // 5. DIRECTIONAL LIGHTING PASSES (directionallighting.shpk)
        let light_rtvs = [
            Some(self.gpu.targets.light_diff_rtv.clone()),
            Some(self.gpu.targets.light_spec_rtv.clone()),
        ];
        // SAFETY: The two directional-light outputs and frame DSV have the same sample dimensions. One
        // retained quad VB has one stride/offset and six u16 indices.
        unsafe {
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.light_diff_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.gpu
                .ctx
                .ClearRenderTargetView(&self.gpu.targets.light_spec_rtv, &[0.0, 0.0, 0.0, 0.0]);
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&self.gpu.targets.depth_dsv));
            self.gpu
                .ctx
                .OMSetDepthStencilState(&self.states.ds_dir_light, 1);
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
            self.gpu.ctx.IASetInputLayout(&self.native.dir_layout);
            let vb_stride = 12u32;
            let vb_off = 0u32;
            self.gpu.ctx.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.native.quad_vb.clone())),
                Some(&vb_stride),
                Some(&vb_off),
            );
            self.gpu
                .ctx
                .IASetIndexBuffer(&self.native.quad_ib, DXGI_FORMAT_R16_UINT, 0);
            self.gpu.ctx.VSSetShader(&self.native.dir_vs, None);
            self.gpu
                .ctx
                .VSSetConstantBuffers(0, Some(&[Some(self.scratch.cb_common.clone())]));
        }

        let key_diff = if self.scene_gpu.territory_id == 0 {
            [0.95 * level_scale, 0.90 * level_scale, 0.82 * level_scale]
        } else {
            [
                eval_env.dir_light_color_sq[0] * level_scale,
                eval_env.dir_light_color_sq[1] * level_scale,
                eval_env.dir_light_color_sq[2] * level_scale,
            ]
        };
        let dir_spec_gain = if self.scene_gpu.territory_id == 0 {
            0.70
        } else {
            eval_env.local_specular_gain_sq.sqrt()
        };
        let key_spec = [
            key_diff[0] * dir_spec_gain,
            key_diff[1] * dir_spec_gain,
            key_diff[2] * dir_spec_gain,
        ];

        // 5a. Key overhead directional light
        let key_dir_view = (view * Vec4::from((key_dir, 0.0)))
            .truncate()
            .normalize_or_zero();
        let lp_key = pack_directional_light_param(key_dir_view, key_diff, key_spec);
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_key)?;
        // SAFETY: The key-light shader reads frame depth/G-buffer SRVs distinct from the bound light
        // outputs and draws exactly the six bound quad indices.
        unsafe {
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_opaque, Some(&[0.0; 4]), 0xFFFF_FFFF);
            if options.enable_shadows {
                self.gpu
                    .ctx
                    .PSSetShader(&self.native.dir_shadow_masked_ps, None);
                self.gpu.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.scratch.cb_common.clone()),
                        Some(self.scratch.cb_camera.clone()),
                        Some(self.scratch.cb_dir_light.clone()),
                        Some(self.scratch.cb_dir_draw_zero.clone()),
                        Some(self.scratch.cb_cloud_zero.clone()),
                        Some(self.scratch.cb_dir_shadow.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.gpu.targets.depth_copy_srv.clone()),
                        Some(self.states.sss_zero_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(self.gpu.targets.gbuf_srv[0].clone()),
                        Some(self.gpu.targets.gbuf_srv[1].clone()),
                        Some(self.gpu.targets.gbuf_srv[2].clone()),
                        Some(self.gpu.targets.gbuf_srv[4].clone()),
                        Some(self.states.white_1x1_srv.clone()),
                        Some(self.gpu.targets.shadow_mask_srv.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                    ]),
                );
            } else {
                self.gpu.ctx.PSSetShader(&self.native.dir_ps, None);
                self.gpu.ctx.PSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.scratch.cb_common.clone()),
                        Some(self.scratch.cb_camera.clone()),
                        Some(self.scratch.cb_dir_light.clone()),
                        Some(self.scratch.cb_dir_draw_zero.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(self.gpu.targets.depth_copy_srv.clone()),
                        Some(active_occlusion_srv.clone()),
                        Some(self.states.sss_zero_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(self.gpu.targets.gbuf_srv[0].clone()),
                        Some(self.gpu.targets.gbuf_srv[1].clone()),
                        Some(self.gpu.targets.gbuf_srv[2].clone()),
                        Some(self.gpu.targets.gbuf_srv[4].clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                    ]),
                );
            }
            self.gpu.ctx.DrawIndexed(6, 0, 0);
            self.gpu.ctx.OMSetRenderTargets(None, None);
        }
        unbind_ps_srvs(&self.gpu.ctx);
        Ok(())
    }

    pub(super) fn render_local_lights(
        &mut self,
        frame: &FrameInputs<'_>,
        active_occlusion_srv: &ID3D11ShaderResourceView,
    ) -> Result<()> {
        let bank = LightBankTargets {
            light_diff_rtv: self.gpu.targets.light_diff_rtv.clone(),
            light_spec_rtv: self.gpu.targets.light_spec_rtv.clone(),
            depth_dsv: self.gpu.targets.depth_dsv.clone(),
            depth_copy_srv: self.gpu.targets.depth_copy_srv.clone(),
            occlusion_srv: active_occlusion_srv.clone(),
            gbuf_0: self.gpu.targets.gbuf_srv[0].clone(),
            gbuf_1: self.gpu.targets.gbuf_srv[1].clone(),
            gbuf_2: self.gpu.targets.gbuf_srv[2].clone(),
            gbuf_3: self.gpu.targets.gbuf_srv[3].clone(),
            gbuf_4: self.gpu.targets.gbuf_srv[4].clone(),
            light_draw_cb: self.scratch.cb_dir_draw_zero.clone(),
        };
        self.render_local_lights_for_bank(frame, &bank, false)
    }

    fn resolve_shadowed_light_pipeline(
        &self,
        l: &SceneLight,
        is_volume: bool,
        softness: ShadowSoftness,
        entry: &BakedLocalShadow,
        gobo_srv: Option<ID3D11ShaderResourceView>,
    ) -> LocalLightPipeline<'_> {
        let falloff_idx = l.falloff_type as usize;
        let noao = !l.ssao_omnishadows;
        match entry.kind {
            BakedShadowKind::Omni => {
                let is_line = l.shape == SceneLightShape::Line;
                LocalLightPipeline {
                    vs: if !is_volume {
                        &self.native.point_vs
                    } else if is_line {
                        &self.native.line_vol_vs
                    } else {
                        &self.native.point_vol_vs
                    },
                    ps: match (is_line, noao) {
                        (true, true) => self.native.line_shadow_noao_ps.get(softness, falloff_idx),
                        (true, false) => self.native.line_shadow_ps.get(softness, falloff_idx),
                        (false, true) => {
                            self.native.point_shadow_noao_ps.get(softness, falloff_idx)
                        }
                        (false, false) => self.native.point_shadow_ps.get(softness, falloff_idx),
                    },
                    layout: if !is_volume {
                        &self.native.point_layout
                    } else if is_line {
                        &self.native.line_vol_layout
                    } else {
                        &self.native.point_vol_layout
                    },
                    use_shadow_cbs: true,
                    use_noao: noao,
                    t9: Some(entry.srv.clone()),
                    t10: Some(self.omni_shadows.index_cube_srv.clone()),
                    s8: &self.states.shadow_cmp_sampler,
                    s9: &self.states.point_clamp,
                }
            }
            BakedShadowKind::Spot => LocalLightPipeline {
                vs: if is_volume {
                    &self.native.spot_vol_vs
                } else {
                    &self.native.spot_vs
                },
                ps: match (noao, l.spot_cone_falloff_deg > 1.0) {
                    (true, true) => self.native.spot_shadow_noao_ps.get(softness, falloff_idx),
                    (true, false) => self
                        .native
                        .spot_hard_shadow_noao_ps
                        .get(softness, falloff_idx),
                    (false, true) => self.native.spot_shadow_ps.get(softness, falloff_idx),
                    (false, false) => self.native.spot_hard_shadow_ps.get(softness, falloff_idx),
                },
                layout: if is_volume {
                    &self.native.spot_vol_layout
                } else {
                    &self.native.spot_layout
                },
                use_shadow_cbs: true,
                use_noao: noao,
                t9: Some(entry.srv.clone()),
                t10: None,
                s8: &self.states.shadow_cmp_sampler,
                s9: &self.states.point_clamp,
            },
            BakedShadowKind::Plane => {
                let (vs, layout) = if is_volume {
                    (&self.native.point_vol_vs, &self.native.point_vol_layout)
                } else {
                    (&self.native.plane_vs, &self.native.plane_layout)
                };
                if let Some(gobo) = gobo_srv {
                    LocalLightPipeline {
                        vs,
                        ps: if noao {
                            self.native
                                .plane_shadow_gobo_noao_ps
                                .get(softness, falloff_idx)
                        } else {
                            self.native.plane_shadow_gobo_ps.get(softness, falloff_idx)
                        },
                        layout,
                        use_shadow_cbs: true,
                        use_noao: noao,
                        t9: Some(entry.srv.clone()),
                        t10: Some(gobo),
                        s8: &self.states.shadow_cmp_sampler,
                        s9: &self.states.projected_light_sampler,
                    }
                } else {
                    LocalLightPipeline {
                        vs,
                        ps: if noao {
                            self.native.plane_shadow_noao_ps.get(softness, falloff_idx)
                        } else {
                            self.native.plane_shadow_ps.get(softness, falloff_idx)
                        },
                        layout,
                        use_shadow_cbs: true,
                        use_noao: noao,
                        t9: Some(entry.srv.clone()),
                        t10: None,
                        s8: &self.states.shadow_cmp_sampler,
                        s9: &self.states.point_clamp,
                    }
                }
            }
        }
    }

    fn resolve_unshadowed_light_pipeline(
        &self,
        l: &SceneLight,
        is_volume: bool,
        gobo_srv: Option<ID3D11ShaderResourceView>,
    ) -> LocalLightPipeline<'_> {
        let falloff_idx = l.falloff_type as usize;
        match l.shape {
            SceneLightShape::Spot => LocalLightPipeline {
                vs: if is_volume {
                    &self.native.spot_vol_vs
                } else {
                    &self.native.spot_vs
                },
                ps: if l.spot_cone_falloff_deg > 1.0 {
                    &self.native.spot_ps[falloff_idx]
                } else {
                    &self.native.spot_hard_ps[falloff_idx]
                },
                layout: if is_volume {
                    &self.native.spot_vol_layout
                } else {
                    &self.native.spot_layout
                },
                use_shadow_cbs: false,
                use_noao: false,
                t9: None,
                t10: None,
                s8: &self.states.shadow_cmp_sampler,
                s9: &self.states.point_clamp,
            },
            SceneLightShape::Flat => {
                let (vs, layout) = if is_volume {
                    (&self.native.point_vol_vs, &self.native.point_vol_layout)
                } else {
                    (&self.native.plane_vs, &self.native.plane_layout)
                };
                if let Some(gobo) = gobo_srv {
                    LocalLightPipeline {
                        vs,
                        ps: &self.native.plane_gobo_ps[falloff_idx],
                        layout,
                        use_shadow_cbs: false,
                        use_noao: false,
                        t9: Some(gobo),
                        t10: None,
                        s8: &self.states.projected_light_sampler,
                        s9: &self.states.point_clamp,
                    }
                } else {
                    LocalLightPipeline {
                        vs,
                        ps: &self.native.plane_ps[falloff_idx],
                        layout,
                        use_shadow_cbs: false,
                        use_noao: false,
                        t9: None,
                        t10: None,
                        s8: &self.states.shadow_cmp_sampler,
                        s9: &self.states.point_clamp,
                    }
                }
            }
            SceneLightShape::Point => LocalLightPipeline {
                vs: if is_volume {
                    &self.native.point_vol_vs
                } else {
                    &self.native.point_vs
                },
                ps: &self.native.point_ps[falloff_idx],
                layout: if is_volume {
                    &self.native.point_vol_layout
                } else {
                    &self.native.point_layout
                },
                use_shadow_cbs: false,
                use_noao: false,
                t9: None,
                t10: None,
                s8: &self.states.shadow_cmp_sampler,
                s9: &self.states.point_clamp,
            },
            SceneLightShape::Line => LocalLightPipeline {
                vs: if is_volume {
                    &self.native.line_vol_vs
                } else {
                    &self.native.point_vs
                },
                ps: &self.native.line_ps[falloff_idx],
                layout: if is_volume {
                    &self.native.line_vol_layout
                } else {
                    &self.native.point_layout
                },
                use_shadow_cbs: false,
                use_noao: false,
                t9: None,
                t10: None,
                s8: &self.states.shadow_cmp_sampler,
                s9: &self.states.point_clamp,
            },
        }
    }

    fn resolve_local_light_pipeline(
        &self,
        l: &SceneLight,
        is_volume: bool,
        softness: ShadowSoftness,
        shadow_entry: Option<&BakedLocalShadow>,
        gobo_srv: Option<ID3D11ShaderResourceView>,
    ) -> LocalLightPipeline<'_> {
        if let Some(entry) = shadow_entry {
            self.resolve_shadowed_light_pipeline(l, is_volume, softness, entry, gobo_srv)
        } else {
            self.resolve_unshadowed_light_pipeline(l, is_volume, gobo_srv)
        }
    }

    fn collect_visible_local_lights(
        &mut self,
        frame: &FrameInputs<'_>,
        use_bank1_filter: bool,
    ) -> Vec<PreparedLocalLight> {
        let FrameInputs {
            camera,
            frustum,
            use_hiz,
            view,
            proj,
            eval_env,
            level_scale,
            elapsed_sec,
            w,
            h,
            options,
            ..
        } = *frame;

        self.omni_shadows.light_cache.sync(
            &self.scene_gpu.scene_lights,
            &self.scene_gpu.animated_lights,
            self.scene_gpu.anim_motion_epoch,
            eval_env,
        );

        let sp = ScissorProjection {
            view,
            proj,
            near: camera.near,
            width: w.max(1.0) as u32,
            height: h.max(1.0) as u32,
        };
        let cam_margin = camera.near * 3.0 + 0.15;
        let bank1_water = use_bank1_filter.then_some(&self.omni_shadows.light_cache.bank1_water);
        let bank1_scissor = bank1_water.and_then(|wb| wb.scissor);
        if use_bank1_filter && bank1_scissor.is_none() {
            return Vec::new();
        }

        let mut visible = Vec::with_capacity(self.scene_gpu.scene_lights.len().min(64));
        for (light_idx, l) in self.scene_gpu.scene_lights.iter().enumerate() {
            if !l.visible || (l.from_furniture && !options.show_furniture) {
                continue;
            }
            let geom = self.omni_shadows.light_cache.get(light_idx);
            let is_window_flat = l.shape == SceneLightShape::Flat && l.follows_directional_light;
            if is_window_flat
                && (!eval_env.is_day
                    || matches!(geom, CachedLightGeom::Flat { vol, .. } if vol.incidence_cos <= 0.001))
            {
                continue;
            }

            let base_scale = if is_window_flat || l.from_furniture {
                1.0
            } else if l.is_chandelier {
                level_scale
            } else {
                level_scale.clamp(0.01, 1.0)
            };
            let amp = self
                .scene_gpu
                .light_flicker_amp
                .get(light_idx)
                .copied()
                .unwrap_or(0.0);
            let flicker = if options.enable_vfx
                && options.enable_light_flicker
                && amp > 0.0
                && elapsed_sec > 0.0
            {
                let phase = light_idx as f32 * 2.17;
                let wave = (elapsed_sec * 5.3 + phase).sin() * 0.55
                    + (elapsed_sec * 11.7 + phase * 1.9).sin() * 0.30
                    + (elapsed_sec * 19.1 + phase * 0.7).sin() * 0.15;
                (1.0 + amp * wave).clamp(0.75, 1.25)
            } else {
                1.0
            };
            let l_scale = base_scale * flicker;
            if l_scale <= 0.01 {
                continue;
            }

            let (bound_min, bound_max, bs_center, bs_radius) = geom.bounds();
            if let Some(wb) = bank1_water
                && !wb.overlaps_aabb(bound_min, bound_max)
            {
                continue;
            }
            if !frustum.intersects_sphere(bs_center, bs_radius)
                || !frustum.intersects_aabb(bound_min, bound_max)
            {
                continue;
            }
            if use_hiz
                && camera.pos.distance(bs_center) > bs_radius + 0.5
                && self
                    .scene_gpu
                    .hiz
                    .is_aabb_occluded(bound_min, bound_max, camera.pos)
            {
                continue;
            }

            let Some((vol_mesh, depth_mode, vol_world, mut scissor)) =
                classify_light_volume_and_scissor(geom, l, frame, sp, cam_margin)
            else {
                continue;
            };
            if let Some(w_sc) = bank1_scissor {
                let Some(clipped) = intersect_rects(scissor, w_sc) else {
                    continue;
                };
                scissor = clipped;
            }

            visible.push(PreparedLocalLight {
                light_idx,
                l_scale,
                vol_mesh,
                depth_mode,
                vol_world,
                scissor,
            });
        }

        visible
    }

    fn bind_local_light_srv_layout(
        &self,
        bank: &LightBankTargets,
        use_noao: bool,
        cache: &mut LocalLightBindCache,
    ) {
        if cache.cur_srv_layout_noao == Some(use_noao) {
            return;
        }
        // SAFETY: All bound SRVs and samplers belong to this context's device and match the
        // selected no-AO vs AO-enabled retail local-light shader signature.
        unsafe {
            if use_noao {
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(bank.depth_copy_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(bank.gbuf_0.clone()),
                        Some(bank.gbuf_1.clone()),
                        Some(bank.gbuf_2.clone()),
                        Some(bank.gbuf_4.clone()),
                        Some(self.states.attenuation_lut_srv.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                    ]),
                );
            } else {
                self.gpu.ctx.PSSetShaderResources(
                    0,
                    Some(&[
                        Some(bank.depth_copy_srv.clone()),
                        Some(bank.occlusion_srv.clone()),
                        Some(self.states.spm_srv.clone()),
                        Some(bank.gbuf_0.clone()),
                        Some(bank.gbuf_1.clone()),
                        Some(bank.gbuf_2.clone()),
                        Some(bank.gbuf_3.clone()),
                        Some(bank.gbuf_4.clone()),
                        Some(self.states.attenuation_lut_srv.clone()),
                    ]),
                );
                self.gpu.ctx.PSSetSamplers(
                    0,
                    Some(&[
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.point_clamp.clone()),
                        Some(self.states.linear_clamp.clone()),
                    ]),
                );
            }
        }
        cache.cur_srv_layout_noao = Some(use_noao);
        cache.cur_s8_ptr = usize::MAX;
        cache.cur_s9_ptr = usize::MAX;
        cache.cur_t9_ptr = usize::MAX;
        cache.cur_t10_ptr = usize::MAX;
    }

    fn bind_local_light_state(
        &self,
        bank: &LightBankTargets,
        item: &PreparedLocalLight,
        pipe: LocalLightPipeline<'_>,
        cache: &mut LocalLightBindCache,
    ) {
        let is_volume = item.vol_mesh != VolMeshKind::Quad;
        self.bind_local_light_srv_layout(bank, pipe.use_noao, cache);
        // SAFETY: The scissor rectangle lives through the call. Each volume selects a matching VB,
        // u16 IB, index count and input layout; its shader tables retain the optional shadow and
        // gobo views.
        unsafe {
            if cache.cur_scissor != Some(item.scissor) {
                self.gpu.ctx.RSSetScissorRects(Some(&[item.scissor]));
                cache.cur_scissor = Some(item.scissor);
            }
            if cache.cur_depth_mode != Some(item.depth_mode) {
                let (rs, ds) = match item.depth_mode {
                    DepthSideMode::Front => (
                        &self.states.raster.cull_back_scissor,
                        &self.states.ds_local_light_front,
                    ),
                    DepthSideMode::Back => (
                        &self.states.raster.cull_front_scissor,
                        &self.states.ds_local_light_back,
                    ),
                    DepthSideMode::Quad => (
                        &self.states.raster.cull_back_scissor,
                        &self.states.ds_local_light,
                    ),
                };
                self.gpu.ctx.RSSetState(rs);
                self.gpu.ctx.OMSetDepthStencilState(ds, 0);
                cache.cur_depth_mode = Some(item.depth_mode);
            }
            if cache.cur_mesh != Some(item.vol_mesh) {
                let (vb, ib) = match item.vol_mesh {
                    VolMeshKind::Quad => (&self.native.quad_vb, &self.native.quad_ib),
                    VolMeshKind::Sphere => (&self.native.sphere_vb, &self.native.sphere_ib),
                    VolMeshKind::Cone => (&self.native.cone_vb, &self.native.cone_ib),
                    VolMeshKind::Box => (&self.native.box_vb, &self.native.box_ib),
                };
                let vb_stride = 12u32;
                let vb_off = 0u32;
                self.gpu.ctx.IASetVertexBuffers(
                    0,
                    1,
                    Some(&Some(vb.clone())),
                    Some(&vb_stride),
                    Some(&vb_off),
                );
                self.gpu.ctx.IASetIndexBuffer(ib, DXGI_FORMAT_R16_UINT, 0);
                cache.cur_mesh = Some(item.vol_mesh);
            }
            let layout_ptr = pipe.layout.as_raw() as usize;
            if cache.cur_layout_ptr != layout_ptr {
                self.gpu.ctx.IASetInputLayout(pipe.layout);
                cache.cur_layout_ptr = layout_ptr;
            }
            let vs_ptr = pipe.vs.as_raw() as usize;
            if cache.cur_vs_ptr != vs_ptr {
                self.gpu.ctx.VSSetShader(pipe.vs, None);
                cache.cur_vs_ptr = vs_ptr;
            }
            let ps_ptr = pipe.ps.as_raw() as usize;
            if cache.cur_ps_ptr != ps_ptr {
                self.gpu.ctx.PSSetShader(pipe.ps, None);
                cache.cur_ps_ptr = ps_ptr;
            }
            if cache.cur_vs_cb_vol != Some(is_volume) {
                let vs_cb = if is_volume {
                    self.scratch.cb_dir_light.clone()
                } else {
                    self.scratch.cb_common.clone()
                };
                self.gpu.ctx.VSSetConstantBuffers(0, Some(&[Some(vs_cb)]));
                cache.cur_vs_cb_vol = Some(is_volume);
            }
            if cache.cur_use_shadow_cbs != Some(pipe.use_shadow_cbs) {
                if pipe.use_shadow_cbs {
                    self.gpu.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.scratch.cb_common.clone()),
                            Some(self.scratch.cb_camera.clone()),
                            Some(self.scratch.cb_dir_light.clone()),
                            Some(bank.light_draw_cb.clone()),
                            Some(self.scratch.cb_shadow_bias.clone()),
                            Some(self.scratch.cb_omni_shadow.clone()),
                        ]),
                    );
                } else {
                    self.gpu.ctx.PSSetConstantBuffers(
                        0,
                        Some(&[
                            Some(self.scratch.cb_common.clone()),
                            Some(self.scratch.cb_camera.clone()),
                            Some(self.scratch.cb_dir_light.clone()),
                            Some(bank.light_draw_cb.clone()),
                        ]),
                    );
                }
                cache.cur_use_shadow_cbs = Some(pipe.use_shadow_cbs);
            }
            let s8_ptr = pipe.s8.as_raw() as usize;
            let s9_ptr = pipe.s9.as_raw() as usize;
            if cache.cur_s8_ptr != s8_ptr || cache.cur_s9_ptr != s9_ptr {
                let slot = if pipe.use_noao { 6 } else { 8 };
                self.gpu
                    .ctx
                    .PSSetSamplers(slot, Some(&[Some(pipe.s8.clone()), Some(pipe.s9.clone())]));
                cache.cur_s8_ptr = s8_ptr;
                cache.cur_s9_ptr = s9_ptr;
            }
            let t9_ptr = pipe.t9.as_ref().map_or(0, |s| s.as_raw() as usize);
            let t10_ptr = pipe.t10.as_ref().map_or(0, |s| s.as_raw() as usize);
            if cache.cur_t9_ptr != t9_ptr || cache.cur_t10_ptr != t10_ptr {
                if pipe.use_noao {
                    self.gpu
                        .ctx
                        .PSSetShaderResources(7, Some(&[pipe.t9, pipe.t10, None, None]));
                } else {
                    self.gpu
                        .ctx
                        .PSSetShaderResources(9, Some(&[pipe.t9, pipe.t10]));
                }
                cache.cur_t9_ptr = t9_ptr;
                cache.cur_t10_ptr = t10_ptr;
            }
        }
    }

    fn render_local_lights_for_bank(
        &mut self,
        frame: &FrameInputs<'_>,
        bank: &LightBankTargets,
        use_bank1_filter: bool,
    ) -> Result<()> {
        let FrameInputs {
            view,
            proj,
            eval_env,
            w,
            h,
            options,
            ..
        } = *frame;

        if !options.enable_point_lights || self.scene_gpu.scene_lights.is_empty() {
            return Ok(());
        }
        let visible = self.collect_visible_local_lights(frame, use_bank1_filter);
        if visible.is_empty() {
            return Ok(());
        }

        unbind_ps_srvs(&self.gpu.ctx);
        let light_rtvs = [
            Some(bank.light_diff_rtv.clone()),
            Some(bank.light_spec_rtv.clone()),
        ];
        // SAFETY: Both selected light-bank RTVs match its DSV. Shader inputs come from separate copied
        // depth and G-buffer resources owned by that bank.
        unsafe {
            self.gpu
                .ctx
                .OMSetRenderTargets(Some(&light_rtvs), Some(&bank.depth_dsv));
            self.gpu
                .ctx
                .OMSetBlendState(&self.states.bs_additive, Some(&[0.0; 4]), 0xFFFF_FFFF);
            self.gpu
                .ctx
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.gpu.ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(bank.depth_copy_srv.clone()),
                    Some(bank.occlusion_srv.clone()),
                    Some(self.states.spm_srv.clone()),
                    Some(bank.gbuf_0.clone()),
                    Some(bank.gbuf_1.clone()),
                    Some(bank.gbuf_2.clone()),
                    Some(bank.gbuf_3.clone()),
                    Some(bank.gbuf_4.clone()),
                    Some(self.states.attenuation_lut_srv.clone()),
                ]),
            );
            self.gpu.ctx.PSSetSamplers(
                0,
                Some(&[
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.linear_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.point_clamp.clone()),
                    Some(self.states.linear_clamp.clone()),
                    Some(self.states.shadow_cmp_sampler.clone()),
                    Some(self.states.point_clamp.clone()),
                ]),
            );
        }

        let common_light = pack_common_parameter_scaled(
            w,
            h,
            0.9999,
            1.0,
            crate::assets::env::normalized_glare(eval_env.glare_inputs),
        );
        update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_common, &common_light)?;
        let inv_view = view.inverse();
        let vp_mat = proj * view;

        let mut cache = LocalLightBindCache {
            cur_mesh: None,
            cur_depth_mode: None,
            cur_vs_ptr: 0,
            cur_ps_ptr: 0,
            cur_layout_ptr: 0,
            cur_vs_cb_vol: None,
            cur_use_shadow_cbs: None,
            cur_srv_layout_noao: Some(false),
            cur_s8_ptr: self.states.shadow_cmp_sampler.as_raw() as usize,
            cur_s9_ptr: self.states.point_clamp.as_raw() as usize,
            cur_t9_ptr: 0,
            cur_t10_ptr: 0,
            cur_scissor: None,
        };

        for item in &visible {
            let l = &self.scene_gpu.scene_lights[item.light_idx];
            let shadow_entry = if options.enable_omni_shadows {
                self.omni_shadows.get_for_light(item.light_idx)
            } else {
                None
            };
            let is_volume = item.vol_mesh != VolMeshKind::Quad;
            let vol_wvp = if is_volume {
                vp_mat * item.vol_world
            } else {
                Mat4::IDENTITY
            };
            let lp_bytes = pack_local_light_param_with_slot(
                l,
                eval_env,
                view,
                inv_view,
                vol_wvp,
                item.l_scale,
                shadow_entry.map_or(0.0, |e| e.fade),
                shadow_entry.and_then(|e| e.tier0_slot),
            );
            update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_dir_light, &lp_bytes)?;
            if let Some(entry) = shadow_entry {
                let omni_bytes = pack_omni_shadow_param(entry, inv_view);
                update_dynamic_buffer(&self.gpu.ctx, &self.scratch.cb_omni_shadow, &omni_bytes)?;
            }

            let gobo_srv = self
                .scene_gpu
                .light_gobo_srvs
                .get(item.light_idx)
                .and_then(|g| g.clone());
            let pipe = self.resolve_local_light_pipeline(
                l,
                is_volume,
                options.shadow_softness,
                shadow_entry,
                gobo_srv,
            );
            self.bind_local_light_state(bank, item, pipe, &mut cache);

            let idx_count = match item.vol_mesh {
                VolMeshKind::Quad => 6,
                VolMeshKind::Sphere => self.native.sphere_index_count,
                VolMeshKind::Cone => self.native.cone_index_count,
                VolMeshKind::Box => self.native.box_index_count,
            };
            // SAFETY: The matching volume VB, u16 IB, input layout, shaders, and CBs are bound.
            unsafe {
                self.gpu.ctx.DrawIndexed(idx_count, 0, 0);
            }
        }
        // SAFETY: The renderer retains the back-face rasterizer state used to restore rasterization
        // after the local-light scissor pass.
        unsafe {
            self.gpu.ctx.RSSetState(&self.states.raster.cull_back);
        }
        Ok(())
    }
}
