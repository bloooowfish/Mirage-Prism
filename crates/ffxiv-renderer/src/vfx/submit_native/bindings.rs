use crate::assets::avfx::{AvfxBlendMode, AvfxParticleDesc};
use crate::renderer::d3d_helpers::update_dynamic_buffer;
use crate::renderer::vfx::VfxExtraTexSrvs;
use crate::renderer::vfx::native_apricot::{
    ApricotSceneRequest, ApricotTexSlot, CompiledApricotPs, CompiledApricotVs,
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

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: carry typed frame inputs through the existing VFX draw path"
)]
pub(super) fn upload_apricot_per_frame_cbs(
    ctx: &ID3D11DeviceContext,
    native: &NativeApricotShaders,
    vp_mat: Mat4,
    proj: Mat4,
    width: f32,
    height: f32,
    hdr_scale: f32,
    tm_blend: f32,
    cam_near: f32,
    cam_far: f32,
    dof_lut_range: Option<(f32, f32)>,
) -> Result<()> {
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

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: carry typed frame inputs through the existing VFX draw path"
)]
pub(super) fn update_apricot_common_instance_cbs(
    ctx: &ID3D11DeviceContext,
    native: &NativeApricotShaders,
    desc: &AvfxParticleDesc,
    world: Mat4,
    frame: f32,
    color_sqrt: [f32; 4],
    dist_power: f32,
    width: f32,
    height: f32,
    cam_near: f32,
    cam_far: f32,
    decal_centered: bool,
) -> Result<usize> {
    let mut maps = 0;
    maps += update_cb(
        ctx,
        &native.cb_vs_per_instance,
        &pack_apricot_per_instance(world, desc.depth_offset, color_sqrt),
    )?;
    let calc_color = if desc.tc1.color_op != 0 || desc.tc1.use_screen_copy {
        1.0
    } else {
        0.0
    };
    let calc_alpha = if desc.tc1.use_screen_copy {
        0.0
    } else if desc.tc1.alpha_op != 0 || desc.tc1.color_to_alpha {
        1.0
    } else {
        0.0
    };
    let apply_tm = if desc.apply_tonemap { 1.0 } else { 0.0 };
    // 7.58 shader CB 0x14037F905..32 uses RMT masks 0x1c1c and 0x202.
    let blend_state_type = match desc.blend_kind {
        AvfxBlendMode::Additive | AvfxBlendMode::Subtract | AvfxBlendMode::Screen => 1.0,
        AvfxBlendMode::Multiply => -1.0,
        _ => 0.0,
    };
    let fresnel_axis_mod = if desc.fresnel.fresnel_type != 0 {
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
                desc.soft_particle_fade_range,
                color_sqrt,
                [0.0, 0.0, 0.0, 0.0],
                [cam_near, cam_far, 0.0, 1.0],
            ),
        )?;
    }
    let palette_offset = if desc.tp.enabled {
        desc.tp.offset.eval(frame, 0.0)
    } else {
        0.0
    };
    let reflection_rate = if desc.tr.enabled {
        desc.tr.rate.eval(frame, 0.5).clamp(0.0, 4.0)
    } else {
        0.0
    };
    let normal_power = if desc.tn.enabled {
        desc.tn.power.eval(frame, 1.0).clamp(0.0, 4.0)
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
        &pack_apricot_uv_transform(
            &desc.uv_sets,
            frame,
            desc.tc1.use_screen_copy,
            decal_centered,
        ),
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
    let blend_enc = desc.blend_kind.shader_key();
    let tc2_on = desc.tc2.enabled && extra.tc2.is_some();
    let tc3_on = desc.tc3.enabled && extra.tc3.is_some();
    let tc4_on = desc.tc4.enabled && extra.tc4.is_some();
    let dist_on = desc.td.enabled
        && extra.td.is_some()
        && (desc.td.affect_t1 || desc.td.affect_t2 || desc.td.affect_t3 || desc.td.affect_t4);
    ApricotSceneRequest {
        blend_enc,
        soft_particle: desc.soft_particle,
        color1_en: !desc.texture_path.is_empty(),
        color1_uv: desc.tc1.uv_set.min(3) as u8,
        color1_c2a: desc.tc1.color_to_alpha,
        screen_refract: desc.tc1.use_screen_copy,
        color2_en: tc2_on,
        color2_uv: desc.tc2.uv_set.min(3) as u8,
        color2_c2a: desc.tc2.color_to_alpha,
        color2_cop: desc.tc2.color_op,
        color2_aop: desc.tc2.alpha_op,
        color3_en: tc3_on,
        color3_uv: desc.tc3.uv_set.min(3) as u8,
        color3_c2a: desc.tc3.color_to_alpha,
        color3_cop: desc.tc3.color_op,
        color3_aop: desc.tc3.alpha_op,
        color4_en: tc4_on,
        color4_uv: desc.tc4.uv_set.min(3) as u8,
        color4_c2a: desc.tc4.color_to_alpha,
        color4_cop: desc.tc4.color_op,
        color4_aop: desc.tc4.alpha_op,
        dist_en: dist_on,
        dist_uv: desc.td.uv_set.min(3) as u8,
        dist_t1: desc.td.affect_t1,
        dist_t2: desc.td.affect_t2,
        dist_t3: desc.td.affect_t3,
        dist_t4: desc.td.affect_t4,
        normal_en: desc.tn.enabled && extra.tn.is_some(),
        normal_uv: desc.tn.uv_set.min(3) as u8,
        refl_en: desc.tr.enabled,
        refl_cop: desc.tr.color_op,
        palette_en: desc.tp.enabled && extra.tp.is_some(),
        dir_light,
        point_light_count,
        uv_set_count: retail_apricot_uv_set_count(desc.kind, desc.uv_set_count),
        uv_scale_1000,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "remediation: carry typed frame inputs through the existing VFX draw path"
)]
pub(super) fn bind_apricot_shader_and_resources(
    ctx: &ID3D11DeviceContext,
    native: &NativeApricotShaders,
    vs: &CompiledApricotVs,
    ps: &CompiledApricotPs,
    desc: &AvfxParticleDesc,
    tc1_srv: &ID3D11ShaderResourceView,
    extra: &VfxExtraTexSrvs,
    white_srv: &ID3D11ShaderResourceView,
    flat_dist_srv: &ID3D11ShaderResourceView,
    flat_normal_srv: &ID3D11ShaderResourceView,
    depth_copy_srv: &ID3D11ShaderResourceView,
    hdr_copy_srv: &ID3D11ShaderResourceView,
    reflection_cube_srv: &ID3D11ShaderResourceView,
    adapted_lum_srv: &ID3D11ShaderResourceView,
    dof_lut_override: Option<&ID3D11ShaderResourceView>,
    samplers: &[[ID3D11SamplerState; 3]; 3],
    point_clamp: &ID3D11SamplerState,
    linear_clamp: &ID3D11SamplerState,
) {
    let mut vs_cbs: [Option<ID3D11Buffer>; 14] = Default::default();
    let (mut vs_cb_min, mut vs_cb_max) = (14usize, 0usize);
    for &(slot, cb_slot) in &vs.cbs {
        let idx = slot as usize;
        let buf = native.cb_for_slot(cb_slot).clone();
        if idx < vs_cbs.len() {
            vs_cbs[idx] = Some(buf);
            vs_cb_min = vs_cb_min.min(idx);
            vs_cb_max = vs_cb_max.max(idx);
        } else {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live buffer.
            unsafe {
                ctx.VSSetConstantBuffers(slot, Some(&[Some(buf)]));
            }
        }
    }

    let mut ps_cbs: [Option<ID3D11Buffer>; 14] = Default::default();
    let (mut ps_cb_min, mut ps_cb_max) = (14usize, 0usize);
    for &(slot, cb_slot) in &ps.cbs {
        let idx = slot as usize;
        let buf = native.cb_for_slot(cb_slot).clone();
        if idx < ps_cbs.len() {
            ps_cbs[idx] = Some(buf);
            ps_cb_min = ps_cb_min.min(idx);
            ps_cb_max = ps_cb_max.max(idx);
        } else {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live buffer.
            unsafe {
                ctx.PSSetConstantBuffers(slot, Some(&[Some(buf)]));
            }
        }
    }

    let mut ps_srvs: [Option<ID3D11ShaderResourceView>; 16] = Default::default();
    let (mut ps_srv_min, mut ps_srv_max) = (16usize, 0usize);
    for &(slot, tex_slot) in &ps.texs {
        let srv = match tex_slot {
            ApricotTexSlot::Color1 => {
                if desc.tc1.use_screen_copy {
                    hdr_copy_srv
                } else {
                    tc1_srv
                }
            }
            ApricotTexSlot::Color2 => extra.tc2.as_ref().unwrap_or(white_srv),
            ApricotTexSlot::Color3 => extra.tc3.as_ref().unwrap_or(white_srv),
            ApricotTexSlot::Color4 => extra.tc4.as_ref().unwrap_or(white_srv),
            ApricotTexSlot::Distortion => extra.td.as_ref().unwrap_or(flat_dist_srv),
            ApricotTexSlot::Normal => extra.tn.as_ref().unwrap_or(flat_normal_srv),
            ApricotTexSlot::Reflection => extra.tr.as_ref().unwrap_or(reflection_cube_srv),
            ApricotTexSlot::Palette => extra.tp.as_ref().unwrap_or(white_srv),
            ApricotTexSlot::Depth => depth_copy_srv,
            ApricotTexSlot::ToneMap => adapted_lum_srv,
            ApricotTexSlot::DofLut => dof_lut_override.unwrap_or(&native.dof_lut_srv),
            ApricotTexSlot::WhiteFallback => white_srv,
        };
        let idx = slot as usize;
        if idx < ps_srvs.len() {
            ps_srvs[idx] = Some(srv.clone());
            ps_srv_min = ps_srv_min.min(idx);
            ps_srv_max = ps_srv_max.max(idx);
        } else {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live SRV.
            unsafe {
                ctx.PSSetShaderResources(slot, Some(&[Some(srv.clone())]));
            }
        }
    }

    let mut ps_sams: [Option<ID3D11SamplerState>; 16] = Default::default();
    let (mut ps_sam_min, mut ps_sam_max) = (16usize, 0usize);
    for &(slot, sam_slot) in &ps.sams {
        let samp = match sam_slot {
            ApricotTexSlot::Color1 => {
                &samplers[usize::from(desc.tc1.wrap_u.min(2))][usize::from(desc.tc1.wrap_v.min(2))]
            }
            ApricotTexSlot::Color2 => {
                &samplers[usize::from(desc.tc2.wrap_u.min(2))][usize::from(desc.tc2.wrap_v.min(2))]
            }
            ApricotTexSlot::Color3 => {
                &samplers[usize::from(desc.tc3.wrap_u.min(2))][usize::from(desc.tc3.wrap_v.min(2))]
            }
            ApricotTexSlot::Color4 => {
                &samplers[usize::from(desc.tc4.wrap_u.min(2))][usize::from(desc.tc4.wrap_v.min(2))]
            }
            ApricotTexSlot::Distortion => {
                &samplers[usize::from(desc.td.wrap_u.min(2))][usize::from(desc.td.wrap_v.min(2))]
            }
            ApricotTexSlot::Normal => {
                &samplers[usize::from(desc.tn.wrap_u.min(2))][usize::from(desc.tn.wrap_v.min(2))]
            }
            ApricotTexSlot::Palette => {
                let b = usize::from(desc.tp.border_type.min(2));
                &samplers[b][b]
            }
            ApricotTexSlot::Depth | ApricotTexSlot::ToneMap => point_clamp,
            ApricotTexSlot::DofLut | ApricotTexSlot::Reflection | ApricotTexSlot::WhiteFallback => {
                linear_clamp
            }
        };
        let idx = slot as usize;
        if idx < ps_sams.len() {
            ps_sams[idx] = Some(samp.clone());
            ps_sam_min = ps_sam_min.min(idx);
            ps_sam_max = ps_sam_max.max(idx);
        } else {
            // SAFETY: Out-of-range fallback slot is valid for this context and borrows a live sampler.
            unsafe {
                ctx.PSSetSamplers(slot, Some(&[Some(samp.clone())]));
            }
        }
    }

    // SAFETY: Each batched binding slice spans a valid slot range and all COM handles live through the calls.
    unsafe {
        ctx.VSSetShader(&vs.shader, None);
        ctx.PSSetShader(&ps.shader, None);
        if vs_cb_min <= vs_cb_max {
            ctx.VSSetConstantBuffers(vs_cb_min as u32, Some(&vs_cbs[vs_cb_min..=vs_cb_max]));
        }
        if ps_cb_min <= ps_cb_max {
            ctx.PSSetConstantBuffers(ps_cb_min as u32, Some(&ps_cbs[ps_cb_min..=ps_cb_max]));
        }
        if ps_srv_min <= ps_srv_max {
            ctx.PSSetShaderResources(ps_srv_min as u32, Some(&ps_srvs[ps_srv_min..=ps_srv_max]));
        }
        if ps_sam_min <= ps_sam_max {
            ctx.PSSetSamplers(ps_sam_min as u32, Some(&ps_sams[ps_sam_min..=ps_sam_max]));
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
