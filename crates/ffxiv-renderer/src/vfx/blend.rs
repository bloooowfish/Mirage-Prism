use crate::assets::avfx::{ApricotRenderBucket, AvfxParticleDesc};
use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND, D3D11_BLEND_DESC, D3D11_BLEND_OP, D3D11_RENDER_TARGET_BLEND_DESC,
    ID3D11BlendState, ID3D11Device,
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Target {
    HdrEarly,
    HdrLate,
    HdrWithDof,
    GBuffer,
}

const TARGETS: [Target; 4] = [
    Target::HdrEarly,
    Target::HdrLate,
    Target::HdrWithDof,
    Target::GBuffer,
];
const DEFAULT_BLEND: u32 = 0x07a8_8541;

// Low 12 bits of the 7.58 Kernel::PackedBlendStateDesc for each Apricot RMT.
const RGB: [u32; 16] = [
    0x541, 0x201, 0x141, 0x145, 0x311, 0x091, 0x117, 0x119, 0x540, 0x201, 0x141, 0x145, 0x311,
    0x541, 0x541, 0x541,
];

fn render_target(packed: u32) -> D3D11_RENDER_TARGET_BLEND_DESC {
    let field = |shift: u32, mask: u32| ((packed >> shift) & mask) as i32 + 1;
    D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: (packed & 1 != 0).into(),
        BlendOp: D3D11_BLEND_OP(field(1, 7)),
        SrcBlend: D3D11_BLEND(field(4, 15)),
        DestBlend: D3D11_BLEND(field(8, 15)),
        BlendOpAlpha: D3D11_BLEND_OP(field(12, 7)),
        SrcBlendAlpha: D3D11_BLEND(field(15, 15)),
        DestBlendAlpha: D3D11_BLEND(field(19, 15)),
        RenderTargetWriteMask: ((packed >> 23) & 15) as u8,
    }
}

fn descriptor(mode: usize, screen_copy: bool, target: Target) -> D3D11_BLEND_DESC {
    // 0x140387308..36B. Packed material bit 12 is TC1.bUSC, independently of bATM (bit 13).
    let uses_pass_alpha = !screen_copy && matches!(mode, 0 | 1 | 3 | 5..=9 | 11);
    let alpha = match (uses_pass_alpha, target) {
        (false, _) => 0x08_0000,                                 // ZERO, ONE
        (true, Target::HdrEarly | Target::GBuffer) => 0x28_0000, // ZERO, INV_SRC_ALPHA
        (true, _) => 0x28_8000,                                  // ONE, INV_SRC_ALPHA
    };
    let packed = RGB[mode] | alpha | (15 << 23);
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = render_target(packed);
    if target == Target::GBuffer {
        // 0x14038722B..265. G-buffer PS writes RT1 (A) and RT2 (GBA).
        desc.IndependentBlendEnable = true.into();
        desc.RenderTarget[0] = render_target(0x8010);
        desc.RenderTarget[1] = render_target(0x0400_8201);
        desc.RenderTarget[2] = render_target((packed & 0x007f_ffff) | (14 << 23));
        desc.RenderTarget[3] = render_target(0x8010);
    } else if target == Target::HdrWithDof && packed & 1 != 0 {
        // 0x14038738D..402. View 30 Main VFX has a separate DoF mask on RT1.
        desc.IndependentBlendEnable = true.into();
        let write_dof = uses_pass_alpha || (0x1e1e >> mode) & 1 != 0;
        desc.RenderTarget[1] = render_target(if write_dof {
            DEFAULT_BLEND
        } else {
            (DEFAULT_BLEND & 0xff88_0101) | 0x0008_0100
        });
    }
    desc
}

pub(super) struct BlendStates(Vec<ID3D11BlendState>);

impl BlendStates {
    pub(super) fn create(device: &ID3D11Device) -> Result<Self> {
        let mut states = Vec::with_capacity(TARGETS.len() * 32);
        for target in TARGETS {
            for screen_copy in [false, true] {
                for mode in 0..16 {
                    let mut state = None;
                    // SAFETY: The descriptor initializes the active targets, and the output slot is writable.
                    unsafe {
                        device.CreateBlendState(
                            &descriptor(mode, screen_copy, target),
                            Some(&mut state),
                        )?
                    };
                    states.push(state.unwrap());
                }
            }
        }
        Ok(Self(states))
    }

    pub(super) fn get(&self, desc: &AvfxParticleDesc, gbuffer: bool) -> &ID3D11BlendState {
        use ApricotRenderBucket::*;
        let target = match (gbuffer, desc.render.render_bucket) {
            (true, _) => Target::GBuffer,
            (_, Pass6PostComposite | Pass7SkyLayer | Pass8PreWater) => Target::HdrEarly,
            (_, Pass11MainVfx) => Target::HdrWithDof,
            _ => Target::HdrLate,
        };
        let mode = usize::try_from(desc.render.blend_mode)
            .ok()
            .filter(|&m| m < 16)
            .unwrap_or(13);
        &self.0[target as usize * 32
            + usize::from(desc.textures.tc[0].binding.use_screen_copy) * 16
            + mode]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_ONE,
        D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_SRC_COLOR, D3D11_BLEND_ZERO,
    };
    impl crate::tests::logic::core_regressions::ApricotBlend {
        pub(crate) fn retail_target_states() {
            for mode in 0..16 {
                let pass_alpha = matches!(mode, 0 | 1 | 3 | 5..=9 | 11);
                for target in TARGETS {
                    for screen_copy in [false, true] {
                        let d = descriptor(mode, screen_copy, target);
                        let rt = d.RenderTarget[if target == Target::GBuffer { 2 } else { 0 }];
                        assert_eq!(rt.BlendEnable.as_bool(), mode != 8);
                        assert_eq!(
                            rt.SrcBlendAlpha,
                            if pass_alpha
                                && !screen_copy
                                && matches!(target, Target::HdrLate | Target::HdrWithDof)
                            {
                                D3D11_BLEND_ONE
                            } else {
                                D3D11_BLEND_ZERO
                            }
                        );
                        assert_eq!(
                            rt.DestBlendAlpha,
                            if pass_alpha && !screen_copy {
                                D3D11_BLEND_INV_SRC_ALPHA
                            } else {
                                D3D11_BLEND_ONE
                            }
                        );
                        if target == Target::GBuffer {
                            assert_eq!(d.RenderTarget[1].RenderTargetWriteMask, 8);
                            assert_eq!(rt.RenderTargetWriteMask, 14);
                        }
                    }
                }
            }
            for (m, src, dst) in [
                (9, D3D11_BLEND_ZERO, D3D11_BLEND_SRC_COLOR),
                (10, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ONE),
                (12, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_COLOR),
            ] {
                let rt = descriptor(m, false, Target::HdrLate).RenderTarget[0];
                assert_eq!((rt.SrcBlend, rt.DestBlend), (src, dst));
            }
        }
    }
}
