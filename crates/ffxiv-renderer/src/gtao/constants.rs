use bytemuck::{Pod, Zeroable};

use crate::renderer::GtaoQuality;
use crate::renderer::camera::Camera;

pub(super) const HILBERT_WIDTH: u32 = 64;

/// Fullscreen triangle vertices for retail `shader/sm5/shcd/CopyVS.shcd` (`POSITION0 float4`):
/// `v0.xy` maps `[0,1]` -> NDC `[-1,+1] x [+1,-1]`; `v0.zw` carries UV `[0,1]`.
pub(super) const COPY_FS_TRIANGLE_VERTS: [[f32; 4]; 3] = [
    [0.0, 0.0, 0.0, 0.0],
    [2.0, 0.0, 2.0, 0.0],
    [0.0, 2.0, 0.0, 2.0],
];

/// Retail `CopyVS.shcd` `cb0` (`cParam[2]`): identity scale/offset for position and UV.
pub(super) const COPY_PARAM_IDENTITY: [[f32; 4]; 2] = [[1.0, 1.0, 0.0, 0.0]; 2];

/// Retail `0x14034DA40:348-367` `GtaoTAA` `cConstant1`:
/// `[dx, dy, temporal_enable, 0.0], [0.99, 1.0, 0.75, 6.0]`.
pub(super) const GTAO_TAA_PARAMS: [[f32; 4]; 2] = [[0.0, 0.0, 1.0, 0.0], [0.99, 1.0, 0.75, 6.0]];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct ScreenParam {
    pub(super) backbuffer_size: [f32; 2],
    pub(super) inv_backbuffer_size: [f32; 2],
    pub(super) viewport_size: [f32; 2],
    pub(super) inv_viewport_size: [f32; 2],
    pub(super) dyn_res_scale: [f32; 2],
    pub(super) dyn_res_change_scale: [f32; 2],
}

/// Retail half-resolution extent (`W >> 1`, `H >> 1`, clamped `>= 1`) used by `RTM+1528`,
/// `DownScaleGBufferNormal`, `GtaoPrefilterDepth`, `GtaoMainPass`, `GtaoDenoise`, and `GtaoTAA`.
pub(crate) fn gtao_half_extent(width: u32, height: u32) -> (u32, u32) {
    ((width >> 1).max(1), (height >> 1).max(1))
}

pub(crate) fn gtao_frame_constants(
    width: u32,
    height: u32,
    camera: &Camera,
    frame_index: u32,
    enable_taa: bool,
    quality: GtaoQuality,
) -> [[f32; 4]; 6] {
    let w = width as f32;
    let h = height as f32;
    let aspect = w / h;
    let tan_y = (camera.fov_y_rad * 0.5).tan();
    let tan_x = tan_y * aspect;
    let near = camera.near;
    let far = camera.far;
    let span = (far - near).max(0.01);

    let noise_idx = if enable_taa {
        (frame_index % 64) as f32
    } else {
        0.0
    };
    let radius_multiplier = match quality {
        GtaoQuality::Medium => 1.5,
        GtaoQuality::High | GtaoQuality::Off => 3.0,
    };
    [
        // EffectRadius, RadiusMultiplier, EffectFalloffRange, DenoiseBlurBeta
        [1.0, radius_multiplier, 0.43, 5.0],
        // DepthLinearizeMul, DepthLinearizeAdd (finite rev-Z RH), SampleDistributionPower, ThinOccluderComp
        [-(near * far) / span, -near / span, 3.04, 1.5],
        // ViewportSize, ViewportPixelSize
        [w, h, 1.0 / w, 1.0 / h],
        // NDCToViewMul.xy, NDCToViewAdd.xy
        [2.0 * tan_x, -2.0 * tan_y, -tan_x, tan_y],
        // NoiseIndex, FinalValuePower, NDCToViewMul_x_PixelSize, pad
        [noise_idx, 2.48, (2.0 * tan_x) / w, (-2.0 * tan_y) / h],
        // Retail `0x14034E7C0:45-47`: class-1/7 ThinOccluderComp `[6.0, 30.0]` + GtaoTAA UV scale `[1.0, 1.0]`
        [6.0, 30.0, 1.0, 1.0],
    ]
}

pub(super) fn hilbert_index(mut x: u32, mut y: u32) -> u16 {
    let mut index = 0u32;
    let mut cur_level = HILBERT_WIDTH / 2;
    while cur_level > 0 {
        let region_x = u32::from((x & cur_level) > 0);
        let region_y = u32::from((y & cur_level) > 0);
        index += cur_level * cur_level * ((3 * region_x) ^ region_y);
        if region_y == 0 {
            if region_x == 1 {
                x = (HILBERT_WIDTH - 1) - x;
                y = (HILBERT_WIDTH - 1) - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        cur_level /= 2;
    }
    index as u16
}

pub(super) const GTAO_PACK_CS_HLSL: &str = r#"
Texture2D<float> tAo : register(t0);
RWTexture2D<unorm float4> uOut : register(u0);

[numthreads(8, 8, 1)]
void CSMain(uint3 id : SV_DispatchThreadID) {
    uint w, h;
    uOut.GetDimensions(w, h);
    if (id.x >= w || id.y >= h) return;
    float ao = tAo.Load(int3(id.xy, 0));
    uOut[id.xy] = float4(ao, ao, 0.5, 0.0);
}
"#;
