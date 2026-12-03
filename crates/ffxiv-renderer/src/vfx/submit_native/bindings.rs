use crate::assets::avfx::{AvfxBlendMode, AvfxParticleDesc};
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::vfx::VfxDecalFrame;
use crate::renderer::vfx::VfxExtraTexSrvs;
use crate::renderer::vfx::native_apricot::{
    ApricotCbSlot, ApricotSceneRequest, ApricotTexSlot, CompiledApricotPs, CompiledApricotVs,
    NativeApricotShaders, pack_apricot_document_params, pack_apricot_dof_coc_param,
    pack_apricot_instance_extra, pack_apricot_mat4, pack_apricot_per_instance,
    pack_apricot_ps_parameters, pack_apricot_tonemap_param, pack_apricot_uv_transform,
    retail_apricot_uv_set_count,
};
use crate::renderer::vfx::submit_native::VfxFrame;
use crate::scene::SceneLight;
use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11DeviceContext, ID3D11SamplerState, ID3D11ShaderResourceView,
};

pub(super) fn update_cb<T: bytemuck::Pod>(
    ctx: &ID3D11DeviceContext,
    cb: &ID3D11Buffer,
    val: &T,
) -> Result<usize> {
    update_dynamic_buffer(ctx, cb, bytemuck::bytes_of(val))?;
    #[cfg(any(test, feature = "test-hooks"))]
    super::super::decal_trace::mapped();
    Ok(1)
}

pub(super) struct ApricotFrameCbArgs<'a> {
    pub(super) ctx: &'a ID3D11DeviceContext,
    pub(super) vp_mat: Mat4,
    pub(super) proj: Mat4,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) hdr_scale: f32,
    pub(super) tm_blend: f32,
    pub(super) cam_near: f32,
    pub(super) cam_far: f32,
    pub(super) dof_lut_range: Option<(f32, f32)>,
}

impl<'a> ApricotFrameCbArgs<'a> {
    pub(super) fn from_vfx_frame(pass: &VfxFrame<'a>) -> Self {
        Self {
            ctx: pass.ctx,
            vp_mat: pass.vp_mat,
            proj: pass.proj,
            width: pass.width,
            height: pass.height,
            hdr_scale: pass.hdr_scale,
            tm_blend: pass.tm_blend,
            cam_near: pass.cam_near,
            cam_far: pass.cam_far,
            dof_lut_range: pass.dof_lut_override.map(|(_, s, r)| (s, r)),
        }
    }

    pub(super) fn from_decal_frame(frame: &VfxDecalFrame<'a>) -> Self {
        Self {
            ctx: frame.ctx,
            vp_mat: frame.vp_mat,
            proj: frame.proj,
            width: frame.width,
            height: frame.height,
            hdr_scale: 1.0,
            tm_blend: 0.0,
            cam_near: frame.cam_near,
            cam_far: frame.cam_far,
            dof_lut_range: None,
        }
    }
}

pub(super) fn upload_apricot_per_frame_cbs(
    native: &NativeApricotShaders,
    args: &ApricotFrameCbArgs<'_>,
) -> Result<()> {
    let &ApricotFrameCbArgs {
        ctx,
        vp_mat,
        proj,
        width,
        height,
        hdr_scale,
        tm_blend,
        cam_near,
        cam_far,
        dof_lut_range,
    } = args;
    update_cb(ctx, &native.cb_vs_view_proj, &pack_apricot_mat4(vp_mat))?;
    update_cb(
        ctx,
        &native.cb_vs_proj_inv,
        &pack_apricot_mat4(proj.inverse()),
    )?;
    update_cb(
        ctx,
        &native.cb_ps_view_proj_inv,
        &pack_apricot_mat4(vp_mat.inverse()),
    )?;
    update_cb(
        ctx,
        &native.cb_ps_tonemap,
        &pack_apricot_tonemap_param(tm_blend, 1.0, hdr_scale),
    )?;
    // Non-decal draws share a frame-invariant document CB; decals overwrite it per draw.
    update_cb(
        ctx,
        &native.cb_ps_document,
        &pack_apricot_document_params(
            width,
            height,
            0.25,
            [1.0, 1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [cam_near, cam_far, 0.0, 1.0],
        ),
    )?;
    let (lut_start_z, inv_range) =
        dof_lut_range.unwrap_or((cam_near, 1.0 / (cam_far - cam_near).max(1.0)));
    update_cb(
        ctx,
        &native.cb_ps_dof_coc,
        &pack_apricot_dof_coc_param(lut_start_z, inv_range),
    )?;
    Ok(())
}

pub(super) struct ApricotInstanceCbArgs<'a> {
    pub(super) ctx: &'a ID3D11DeviceContext,
    pub(super) desc: &'a AvfxParticleDesc,
    pub(super) world: Mat4,
    pub(super) frame: f32,
    pub(super) color_sqrt: [f32; 4],
    pub(super) dist_power: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) cam_near: f32,
    pub(super) cam_far: f32,
    pub(super) decal_centered: bool,
}

pub(super) fn update_apricot_common_instance_cbs(
    native: &NativeApricotShaders,
    args: &ApricotInstanceCbArgs<'_>,
) -> Result<usize> {
    let &ApricotInstanceCbArgs {
        ctx,
        desc,
        world,
        frame,
        color_sqrt,
        dist_power,
        width,
        height,
        cam_near,
        cam_far,
        decal_centered,
    } = args;
    let mut maps = 0;
    let tex = &desc.textures;
    let tc1 = &tex.tc[0].binding;
    let render = &desc.render;
    maps += update_cb(
        ctx,
        &native.cb_vs_per_instance,
        &pack_apricot_per_instance(world, render.depth_offset, color_sqrt),
    )?;
    let calc_color = if tc1.color_op != 0 || tc1.use_screen_copy {
        1.0
    } else {
        0.0
    };
    let calc_alpha = if tc1.use_screen_copy {
        0.0
    } else if tc1.alpha_op != 0 || tc1.color_to_alpha {
        1.0
    } else {
        0.0
    };
    let apply_tm = if render.apply_tonemap { 1.0 } else { 0.0 };
    // 7.58 shader CB 0x14037F905..32 uses RMT masks 0x1c1c and 0x202.
    let blend_state_type = match render.blend_kind {
        AvfxBlendMode::Additive | AvfxBlendMode::Subtract | AvfxBlendMode::Screen => 1.0,
        AvfxBlendMode::Multiply => -1.0,
        _ => 0.0,
    };
    let fresnel_axis_mod = if render.fresnel.fresnel_type != 0 {
        1.0
    } else {
        0.0
    };
    maps += update_cb(
        ctx,
        &native.cb_ps_instance_extra,
        &pack_apricot_instance_extra(
            fresnel_axis_mod,
            calc_color,
            calc_alpha,
            apply_tm,
            blend_state_type,
        ),
    )?;
    if decal_centered {
        maps += update_cb(
            ctx,
            &native.cb_ps_document,
            &pack_apricot_document_params(
                width,
                height,
                render.soft_particle_fade_range,
                color_sqrt,
                [0.0, 0.0, 0.0, 0.0],
                [cam_near, cam_far, 0.0, 1.0],
            ),
        )?;
    }
    let palette_offset = if tex.tp.binding.enabled {
        tex.tp.binding.offset.eval(frame, 0.0)
    } else {
        0.0
    };
    let reflection_rate = if tex.tr.binding.enabled {
        tex.tr.binding.rate.eval(frame, 0.5).clamp(0.0, 4.0)
    } else {
        0.0
    };
    let normal_power = if tex.tn.binding.enabled {
        tex.tn.binding.power.eval(frame, 1.0).clamp(0.0, 4.0)
    } else {
        1.0
    };
    maps += update_cb(
        ctx,
        &native.cb_ps_parameters,
        &pack_apricot_ps_parameters(dist_power, palette_offset, reflection_rate, normal_power),
    )?;
    maps += update_cb(
        ctx,
        &native.cb_ps_uv_transform,
        &pack_apricot_uv_transform(&tex.uv_sets, frame, tc1.use_screen_copy, decal_centered),
    )?;
    Ok(maps)
}

pub(super) fn sync_document_spfr(
    pass: &VfxFrame,
    native: &NativeApricotShaders,
    spfr: f32,
    last_spfr: &mut Option<f32>,
) -> Result<()> {
    if last_spfr.is_some_and(|prev| (prev - spfr).abs() <= 1e-5) {
        return Ok(());
    }
    update_cb(
        pass.ctx,
        &native.cb_ps_document,
        &pack_apricot_document_params(
            pass.width,
            pass.height,
            spfr,
            [1.0, 1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [pass.cam_near, pass.cam_far, 0.0, 1.0],
        ),
    )?;
    *last_spfr = Some(spfr);
    Ok(())
}

pub(super) type ApricotPointLight = (Vec3, [f32; 3], f32);

#[derive(Clone, Copy)]
struct VfxLightCandidate {
    visible: bool,
    position: Vec3,
    color_linear: [f32; 3],
    intensity: f32,
    effective_range: f32,
}

fn select_nearest_vfx_lights(
    candidates: impl IntoIterator<Item = VfxLightCandidate>,
    origin: Vec3,
    max_lights: u8,
) -> (Option<ApricotPointLight>, Option<ApricotPointLight>, u8) {
    let limit = max_lights.min(2);
    if limit == 0 {
        return (None, None, 0);
    }
    let mut best0: Option<(f32, Vec3, [f32; 3], f32)> = None;
    let mut best1: Option<(f32, Vec3, [f32; 3], f32)> = None;
    for l in candidates {
        if !l.visible {
            continue;
        }
        let max_d = l.effective_range + 4.0;
        let d2 = (l.position - origin).length_squared();
        if d2 > max_d * max_d {
            continue;
        }
        let col_sq = [
            (l.color_linear[0] * l.intensity).max(0.0).sqrt(),
            (l.color_linear[1] * l.intensity).max(0.0).sqrt(),
            (l.color_linear[2] * l.intensity).max(0.0).sqrt(),
        ];
        let cand = (d2, l.position, col_sq, l.effective_range);
        if best0.is_none_or(|b| d2 < b.0) {
            if limit > 1 {
                best1 = best0;
            }
            best0 = Some(cand);
        } else if limit > 1 && best1.is_none_or(|b| d2 < b.0) {
            best1 = Some(cand);
        }
    }
    let cnt = u8::from(best0.is_some()) + u8::from(best1.is_some());
    (
        best0.map(|x| (x.1, x.2, x.3)),
        best1.map(|x| (x.1, x.2, x.3)),
        cnt,
    )
}

/// Selects up to `max_lights` (`0..=2`) nearest scene lights for VFX point lighting.
/// Retail `sub_1402C03A0` iterates all 4 scene light shapes (`Point`, `Spot`, `Flat`, `Line`).
pub(super) fn pick_nearest_vfx_lights(
    scene_lights: &[SceneLight],
    origin: Vec3,
    max_lights: u8,
) -> (Option<ApricotPointLight>, Option<ApricotPointLight>, u8) {
    select_nearest_vfx_lights(
        scene_lights.iter().map(|l| VfxLightCandidate {
            visible: l.visible,
            position: l.position,
            color_linear: l.color_linear,
            intensity: l.intensity,
            effective_range: l.effective_range,
        }),
        origin,
        max_lights,
    )
}

pub(in crate::vfx) fn build_apricot_request(
    desc: &AvfxParticleDesc,
    extra: &VfxExtraTexSrvs,
    dir_light: bool,
    point_light_count: u8,
    uv_scale_1000: bool,
) -> ApricotSceneRequest {
    let tex = &desc.textures;
    let tc1 = &tex.tc[0].binding;
    let tc2 = &tex.tc[1].binding;
    let tc3 = &tex.tc[2].binding;
    let tc4 = &tex.tc[3].binding;
    let td = &tex.td.binding;
    let tn = &tex.tn.binding;
    let tr = &tex.tr.binding;
    let tp = &tex.tp.binding;
    let blend_enc = desc.render.blend_kind.shader_key();
    let tc2_on = tc2.enabled && extra.tc2.is_some();
    let tc3_on = tc3.enabled && extra.tc3.is_some();
    let tc4_on = tc4.enabled && extra.tc4.is_some();
    let dist_on = td.enabled
        && extra.td.is_some()
        && (td.affect_t1 || td.affect_t2 || td.affect_t3 || td.affect_t4);
    ApricotSceneRequest {
        blend_enc,
        soft_particle: desc.render.soft_particle,
        color1_en: !tex.primary_path().is_empty(),
        color1_uv: tc1.uv_set.min(3) as u8,
        color1_c2a: tc1.color_to_alpha,
        screen_refract: tc1.use_screen_copy,
        color2_en: tc2_on,
        color2_uv: tc2.uv_set.min(3) as u8,
        color2_c2a: tc2.color_to_alpha,
        color2_cop: tc2.color_op,
        color2_aop: tc2.alpha_op,
        color3_en: tc3_on,
        color3_uv: tc3.uv_set.min(3) as u8,
        color3_c2a: tc3.color_to_alpha,
        color3_cop: tc3.color_op,
        color3_aop: tc3.alpha_op,
        color4_en: tc4_on,
        color4_uv: tc4.uv_set.min(3) as u8,
        color4_c2a: tc4.color_to_alpha,
        color4_cop: tc4.color_op,
        color4_aop: tc4.alpha_op,
        dist_en: dist_on,
        dist_uv: td.uv_set.min(3) as u8,
        dist_t1: td.affect_t1,
        dist_t2: td.affect_t2,
        dist_t3: td.affect_t3,
        dist_t4: td.affect_t4,
        normal_en: tn.enabled && extra.tn.is_some(),
        normal_uv: tn.uv_set.min(3) as u8,
        refl_en: tr.enabled,
        refl_cop: tr.color_op,
        palette_en: tp.enabled && extra.tp.is_some(),
        dir_light,
        point_light_count,
        uv_set_count: retail_apricot_uv_set_count(desc.kind, tex.uv_set_count),
        uv_scale_1000,
    }
}

pub(super) struct ApricotBindArgs<'a> {
    pub(super) ctx: &'a ID3D11DeviceContext,
    pub(super) vs: &'a CompiledApricotVs,
    pub(super) ps: &'a CompiledApricotPs,
    pub(super) desc: &'a AvfxParticleDesc,
    pub(super) tc1_srv: &'a ID3D11ShaderResourceView,
    pub(super) extra: &'a VfxExtraTexSrvs,
    pub(super) white_srv: &'a ID3D11ShaderResourceView,
    pub(super) flat_dist_srv: &'a ID3D11ShaderResourceView,
    pub(super) flat_normal_srv: &'a ID3D11ShaderResourceView,
    pub(super) depth_copy_srv: &'a ID3D11ShaderResourceView,
    pub(super) hdr_copy_srv: &'a ID3D11ShaderResourceView,
    pub(super) reflection_cube_srv: &'a ID3D11ShaderResourceView,
    pub(super) adapted_lum_srv: &'a ID3D11ShaderResourceView,
    pub(super) dof_lut_override: Option<&'a ID3D11ShaderResourceView>,
    pub(super) samplers: &'a [[ID3D11SamplerState; 3]; 3],
    pub(super) point_clamp: &'a ID3D11SamplerState,
    pub(super) linear_clamp: &'a ID3D11SamplerState,
}

fn collect_cb_slots(
    ctx: &ID3D11DeviceContext,
    native: &NativeApricotShaders,
    slots: &[(u32, ApricotCbSlot)],
    is_vs: bool,
) -> ([Option<ID3D11Buffer>; 14], usize, usize) {
    let mut cbs: [Option<ID3D11Buffer>; 14] = Default::default();
    let (mut cb_min, mut cb_max) = (14usize, 0usize);
    for &(slot, cb_slot) in slots {
        let idx = slot as usize;
        let buf = native.cb_for_slot(cb_slot).clone();
        if idx < cbs.len() {
            cbs[idx] = Some(buf);
            cb_min = cb_min.min(idx);
            cb_max = cb_max.max(idx);
        } else if is_vs {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live buffer.
            unsafe {
                ctx.VSSetConstantBuffers(slot, Some(&[Some(buf)]));
            }
        } else {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live buffer.
            unsafe {
                ctx.PSSetConstantBuffers(slot, Some(&[Some(buf)]));
            }
        }
    }
    (cbs, cb_min, cb_max)
}

fn collect_ps_srvs(
    native: &NativeApricotShaders,
    args: &ApricotBindArgs<'_>,
) -> ([Option<ID3D11ShaderResourceView>; 16], usize, usize) {
    let mut ps_srvs: [Option<ID3D11ShaderResourceView>; 16] = Default::default();
    let (mut min_slot, mut max_slot) = (16usize, 0usize);
    for &(slot, tex_slot) in &args.ps.texs {
        let srv = match tex_slot {
            ApricotTexSlot::Color1 => {
                if args.desc.textures.tc[0].binding.use_screen_copy {
                    args.hdr_copy_srv
                } else {
                    args.tc1_srv
                }
            }
            ApricotTexSlot::Color2 => args.extra.tc2.as_ref().unwrap_or(args.white_srv),
            ApricotTexSlot::Color3 => args.extra.tc3.as_ref().unwrap_or(args.white_srv),
            ApricotTexSlot::Color4 => args.extra.tc4.as_ref().unwrap_or(args.white_srv),
            ApricotTexSlot::Distortion => args.extra.td.as_ref().unwrap_or(args.flat_dist_srv),
            ApricotTexSlot::Normal => args.extra.tn.as_ref().unwrap_or(args.flat_normal_srv),
            ApricotTexSlot::Reflection => {
                args.extra.tr.as_ref().unwrap_or(args.reflection_cube_srv)
            }
            ApricotTexSlot::Palette => args.extra.tp.as_ref().unwrap_or(args.white_srv),
            ApricotTexSlot::Depth => args.depth_copy_srv,
            ApricotTexSlot::ToneMap => args.adapted_lum_srv,
            ApricotTexSlot::DofLut => args.dof_lut_override.unwrap_or(&native.dof_lut_srv),
            ApricotTexSlot::WhiteFallback => args.white_srv,
        };
        let idx = slot as usize;
        if idx < ps_srvs.len() {
            ps_srvs[idx] = Some(srv.clone());
            min_slot = min_slot.min(idx);
            max_slot = max_slot.max(idx);
        } else {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live SRV.
            unsafe {
                args.ctx
                    .PSSetShaderResources(slot, Some(&[Some(srv.clone())]));
            }
        }
    }
    (ps_srvs, min_slot, max_slot)
}

fn collect_ps_samplers(
    args: &ApricotBindArgs<'_>,
) -> ([Option<ID3D11SamplerState>; 16], usize, usize) {
    let mut ps_sams: [Option<ID3D11SamplerState>; 16] = Default::default();
    let (mut min_slot, mut max_slot) = (16usize, 0usize);
    let wrap_samp = |u: u8, v: u8| &args.samplers[usize::from(u.min(2))][usize::from(v.min(2))];
    let tex = &args.desc.textures;
    for &(slot, sam_slot) in &args.ps.sams {
        let samp = match sam_slot {
            ApricotTexSlot::Color1 => wrap_samp(tex.tc[0].binding.wrap_u, tex.tc[0].binding.wrap_v),
            ApricotTexSlot::Color2 => wrap_samp(tex.tc[1].binding.wrap_u, tex.tc[1].binding.wrap_v),
            ApricotTexSlot::Color3 => wrap_samp(tex.tc[2].binding.wrap_u, tex.tc[2].binding.wrap_v),
            ApricotTexSlot::Color4 => wrap_samp(tex.tc[3].binding.wrap_u, tex.tc[3].binding.wrap_v),
            ApricotTexSlot::Distortion => wrap_samp(tex.td.binding.wrap_u, tex.td.binding.wrap_v),
            ApricotTexSlot::Normal => wrap_samp(tex.tn.binding.wrap_u, tex.tn.binding.wrap_v),
            ApricotTexSlot::Palette => {
                let b = tex.tp.binding.border_type;
                wrap_samp(b, b)
            }
            ApricotTexSlot::Depth | ApricotTexSlot::ToneMap => args.point_clamp,
            ApricotTexSlot::DofLut | ApricotTexSlot::Reflection | ApricotTexSlot::WhiteFallback => {
                args.linear_clamp
            }
        };
        let idx = slot as usize;
        if idx < ps_sams.len() {
            ps_sams[idx] = Some(samp.clone());
            min_slot = min_slot.min(idx);
            max_slot = max_slot.max(idx);
        } else {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live sampler.
            unsafe {
                args.ctx.PSSetSamplers(slot, Some(&[Some(samp.clone())]));
            }
        }
    }
    (ps_sams, min_slot, max_slot)
}

pub(super) fn bind_apricot_shader_and_resources(
    native: &NativeApricotShaders,
    args: &ApricotBindArgs<'_>,
) {
    let (vs_cbs, vs_cb_min, vs_cb_max) = collect_cb_slots(args.ctx, native, &args.vs.cbs, true);
    let (ps_cbs, ps_cb_min, ps_cb_max) = collect_cb_slots(args.ctx, native, &args.ps.cbs, false);
    let (ps_srvs, ps_srv_min, ps_srv_max) = collect_ps_srvs(native, args);
    let (ps_sams, ps_sam_min, ps_sam_max) = collect_ps_samplers(args);

    // SAFETY: Each batched binding slice spans a valid slot range and all COM handles live through the calls.
    unsafe {
        args.ctx.VSSetShader(&args.vs.shader, None);
        args.ctx.PSSetShader(&args.ps.shader, None);
        if vs_cb_min <= vs_cb_max {
            args.ctx
                .VSSetConstantBuffers(vs_cb_min as u32, Some(&vs_cbs[vs_cb_min..=vs_cb_max]));
        }
        if ps_cb_min <= ps_cb_max {
            args.ctx
                .PSSetConstantBuffers(ps_cb_min as u32, Some(&ps_cbs[ps_cb_min..=ps_cb_max]));
        }
        if ps_srv_min <= ps_srv_max {
            args.ctx
                .PSSetShaderResources(ps_srv_min as u32, Some(&ps_srvs[ps_srv_min..=ps_srv_max]));
        }
        if ps_sam_min <= ps_sam_max {
            args.ctx
                .PSSetSamplers(ps_sam_min as u32, Some(&ps_sams[ps_sam_min..=ps_sam_max]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{VfxLightCandidate, select_nearest_vfx_lights};
    use glam::Vec3;

    #[test]
    fn select_nearest_vfx_lights_honors_limit_range_and_visibility() {
        let lights = [
            VfxLightCandidate {
                visible: true,
                position: Vec3::new(2.0, 0.0, 0.0),
                color_linear: [1.0, 0.25, 0.0],
                intensity: 4.0,
                effective_range: 6.0,
            },
            VfxLightCandidate {
                visible: false,
                position: Vec3::new(0.5, 0.0, 0.0),
                color_linear: [1.0, 1.0, 1.0],
                intensity: 4.0,
                effective_range: 6.0,
            },
            VfxLightCandidate {
                visible: true,
                position: Vec3::new(1.0, 0.0, 0.0),
                color_linear: [0.25, 1.0, 0.0],
                intensity: 1.0,
                effective_range: 3.0,
            },
            VfxLightCandidate {
                visible: true,
                position: Vec3::new(50.0, 0.0, 0.0),
                color_linear: [1.0, 1.0, 1.0],
                intensity: 1.0,
                effective_range: 5.0,
            },
        ];

        assert_eq!(select_nearest_vfx_lights([], Vec3::ZERO, 2).2, 0);
        let (_, _, cnt0) = select_nearest_vfx_lights(
            lights.iter().map(|l| VfxLightCandidate { ..*l }),
            Vec3::ZERO,
            0,
        );
        assert_eq!(cnt0, 0);

        let (p0, p1, cnt1) = select_nearest_vfx_lights(
            lights.iter().map(|l| VfxLightCandidate { ..*l }),
            Vec3::ZERO,
            1,
        );
        assert_eq!(cnt1, 1);
        assert!(p1.is_none());
        assert_eq!(p0.unwrap().0, Vec3::new(1.0, 0.0, 0.0));

        let (q0, q1, cnt2) = select_nearest_vfx_lights(
            lights.iter().map(|l| VfxLightCandidate { ..*l }),
            Vec3::ZERO,
            2,
        );
        assert_eq!(cnt2, 2);
        assert_eq!(q0.unwrap().0, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(q1.unwrap().0, Vec3::new(2.0, 0.0, 0.0));
        assert!((q1.unwrap().1[0] - 2.0).abs() < 1e-5);
        assert!((q1.unwrap().1[1] - 1.0).abs() < 1e-5);
    }
}
