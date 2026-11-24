use crate::assets::tex::{DecodedRgba8, decode_tex_mip0_premul_rgba8};
use crate::assets::{FastSqPack, SqPackReaderPool};

pub fn icon_hr1_path(icon_id: u32) -> String {
    let group = (icon_id / 1000) * 1000;
    format!("ui/icon/{group:06}/{icon_id:06}_hr1.tex")
}

pub fn icon_sd_path(icon_id: u32) -> String {
    let group = (icon_id / 1000) * 1000;
    format!("ui/icon/{group:06}/{icon_id:06}.tex")
}

/// Decodes a game UI icon (`_hr1.tex` preferred, SD `.tex` fallback) into premultiplied RGBA8.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "wired into egui catalog icon atlas uploader in M3"
    )
)]
pub fn decode_icon_rgba8(
    fast: &FastSqPack,
    pool: &mut SqPackReaderPool,
    icon_id: u32,
) -> Option<DecodedRgba8> {
    if icon_id == 0 {
        return None;
    }
    let hr1 = icon_hr1_path(icon_id);
    if let Ok(bytes) = fast.read_with_pool(&hr1, pool)
        && let Ok(decoded) = decode_tex_mip0_premul_rgba8(&bytes)
    {
        return Some(decoded);
    }
    let sd = icon_sd_path(icon_id);
    let bytes = fast.read_with_pool(&sd, pool).ok()?;
    decode_tex_mip0_premul_rgba8(&bytes).ok()
}
