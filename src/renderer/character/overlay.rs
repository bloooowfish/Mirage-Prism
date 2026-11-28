//! Character G-Buffer decal/AO overlay sub-pass (`charactertattoo.shpk` -> `RT2`,
//! `characterocclusion.shpk` -> `RT1, RT2`), running immediately after opaque character G-Buffer
//! with `DepthWrite = ZERO`, `DepthFunc = GREATER_EQUAL`, and `Stencil EQUAL 0x20`.

use anyhow::Result;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::ID3D11RenderTargetView;

use super::passes::{CharaPassCtx, draw_actor_stage};
use super::{CharacterGpuRuntime, LiveCharacterActor};
use crate::scene::character::material_plan::CharaDrawStage;

fn actor_has_stage(actor: &LiveCharacterActor, stage: CharaDrawStage) -> bool {
    actor.visible && actor.draws.iter().any(|d| d.mat.stage == stage)
}

/// Renders all visible character G-Buffer overlay stages (`OverlayTattoo`, then `OverlayOcclusion`)
/// into the bound 5-MRT G-Buffer + `depth_dsv` without touching `RT0` normals or `RT3` velocity.
pub(super) fn draw_character_gbuffer_overlays(
    pctx: &CharaPassCtx<'_>,
    rt: &mut CharacterGpuRuntime,
    gbuf_rtvs: &[Option<ID3D11RenderTargetView>; 5],
    view: Mat4,
    prev_view: Mat4,
    debug_wireframe: bool,
) -> Result<usize> {
    let has_tattoo = rt
        .actors
        .iter()
        .any(|a| actor_has_stage(a, CharaDrawStage::OverlayTattoo));
    let has_occ = rt
        .actors
        .iter()
        .any(|a| actor_has_stage(a, CharaDrawStage::OverlayOcclusion));
    if !has_tattoo && !has_occ {
        return Ok(0);
    }

    // SAFETY: All 5 G-Buffer RTVs and `depth_dsv` are retained on `Renderer::gpu.targets`, and
    // `ds_overlay` enforces `DepthWriteMask = ZERO` and `Stencil EQUAL 0x20`.
    unsafe {
        pctx.ctx
            .OMSetRenderTargets(Some(gbuf_rtvs), Some(pctx.depth_dsv));
        pctx.ctx.OMSetDepthStencilState(&rt.res.ds_overlay, 0x20);
    }

    let mut draws = 0usize;
    if has_tattoo {
        // SAFETY: `bs_overlay_tattoo` enables independent blending on RT2 only (WriteMask=0 on RT0,1,3,4).
        unsafe {
            pctx.ctx
                .OMSetBlendState(&rt.res.bs_overlay_tattoo, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        draws += draw_all_actors_for_stage(
            pctx,
            rt,
            CharaDrawStage::OverlayTattoo,
            view,
            prev_view,
            debug_wireframe,
        )?;
    }

    if has_occ {
        // SAFETY: `bs_overlay_occlusion` enables multiplicative blending on RT1 & RT2 only.
        unsafe {
            pctx.ctx
                .OMSetBlendState(&rt.res.bs_overlay_occlusion, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        draws += draw_all_actors_for_stage(
            pctx,
            rt,
            CharaDrawStage::OverlayOcclusion,
            view,
            prev_view,
            debug_wireframe,
        )?;
    }

    Ok(draws)
}

fn draw_all_actors_for_stage(
    pctx: &CharaPassCtx<'_>,
    rt: &mut CharacterGpuRuntime,
    stage: CharaDrawStage,
    view: Mat4,
    prev_view: Mat4,
    debug_wireframe: bool,
) -> Result<usize> {
    let mut total = 0usize;
    for idx in 0..rt.actors.len() {
        if !actor_has_stage(&rt.actors[idx], stage) {
            continue;
        }
        total += draw_actor_stage(pctx, rt, idx, stage, view, prev_view, debug_wireframe)?;
    }
    Ok(total)
}
