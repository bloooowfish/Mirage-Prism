//! Cached static layer of the directional shadow cascades.
//!
//! Animated instances bump the directional-shadow animation epoch every frame they move, which
//! used to redraw every caster of every cascade. When the scene has animated casters, a cascade is
//! now drawn in two layers: static casters, whose depth is saved into [`DirShadowStaticDepth`],
//! then animated casters and characters on top. While only the animation epoch changes, the saved
//! static depth is copied back and just the animated layer is redrawn. Depth-only rendering keeps
//! the per-texel minimum regardless of draw order, so the map is the same as drawing everything.

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_TYPELESS, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use crate::renderer::Renderer;
use crate::renderer::types::DIR_SHADOW_CASCADE_COUNT;

/// Static-caster depth of every cascade, same layout as the shadow map array.
pub(crate) struct DirShadowStaticDepth {
    tex: ID3D11Texture2D,
    size: u32,
}

fn create_static_depth(device: &ID3D11Device, size: u32) -> Result<DirShadowStaticDepth> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size,
        Height: size,
        MipLevels: 1,
        ArraySize: DIR_SHADOW_CASCADE_COUNT as u32,
        Format: DXGI_FORMAT_R32_TYPELESS,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    // SAFETY: The descriptor is a live local and the device initializes `tex` before it is read.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    Ok(DirShadowStaticDepth {
        tex: tex.context("CreateTexture2D returned no static shadow depth")?,
        size,
    })
}

/// How one cascade is brought up to date this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CascadeUpdate {
    /// Nothing it draws changed: keep last frame's depth.
    Reuse,
    /// Only animated casters changed: restore the saved static layer and redraw the rest.
    AnimatedLayer,
    /// Redraw every caster (and save a new static layer when layered).
    Full,
}

/// Picks the update of a cascade whose view still matches the cached one (`cached` holds its
/// `(animation epoch, static epoch)`; `None` when the view changed or nothing is cached). A
/// static-epoch bump always comes with an animation-epoch bump, so an unchanged animation
/// epoch means nothing changed.
pub(crate) fn plan_cascade_update(
    cached: Option<(u64, Option<u64>)>,
    anim_epoch: u64,
    static_epoch: u64,
    layered: bool,
) -> CascadeUpdate {
    match cached {
        Some((anim, _)) if anim == anim_epoch => CascadeUpdate::Reuse,
        Some((_, Some(stat))) if layered && stat == static_epoch => CascadeUpdate::AnimatedLayer,
        _ => CascadeUpdate::Full,
    }
}

/// Direction of a whole-cascade copy between the shadow map and its static layer.
#[derive(Clone, Copy)]
pub(super) enum StaticCopy {
    Save,
    Restore,
}

impl Renderer {
    /// Whether cascades are drawn as a cached static layer plus an animated layer.
    pub(super) fn dir_shadow_uses_static_layer(&self) -> bool {
        !self.scene_gpu.animated_batches.is_empty()
    }

    /// Copies cascade `cascade_idx` between the shadow map and the static layer, creating the
    /// static layer (or recreating it after a map resize) on first use. Leaves no output-merger
    /// target bound.
    pub(super) fn copy_static_cascade(
        &mut self,
        cascade_idx: usize,
        dir: StaticCopy,
    ) -> Result<()> {
        let size = self.scene_gpu.shadow_map_size;
        if self
            .scratch
            .dir_shadow_static
            .as_ref()
            .is_none_or(|s| s.size != size)
        {
            self.scratch.dir_shadow_static = Some(create_static_depth(&self.gpu.device, size)?);
        }
        let Some(stat) = &self.scratch.dir_shadow_static else {
            return Ok(());
        };
        // SAFETY: The SRV views a live texture owned by `scene_gpu`; `GetResource` returns it
        // with a reference held by the returned interface.
        let map: ID3D11Texture2D = unsafe { self.scene_gpu.shadow_srv.GetResource()? }.cast()?;
        let slice = cascade_idx as u32;
        let (dst, src) = match dir {
            StaticCopy::Save => (&stat.tex, &map),
            StaticCopy::Restore => (&map, &stat.tex),
        };
        // SAFETY: Detaching the cascade DSV only clears output-merger bindings, so neither
        // texture is bound for output during the copy below.
        unsafe {
            self.gpu.ctx.OMSetRenderTargets(None, None);
        }
        // SAFETY: Both textures are `R32_TYPELESS` arrays of `DIR_SHADOW_CASCADE_COUNT` slices
        // at `size` with one mip, so subresource `slice` exists in both and has equal extents.
        // The whole subresource is copied (no source box), as depth-stencil resources require.
        unsafe {
            self.gpu
                .ctx
                .CopySubresourceRegion(dst, slice, 0, 0, 0, src, slice, None);
        }
        Ok(())
    }
}
