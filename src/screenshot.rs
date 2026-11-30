use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use anyhow::Result;

use crate::renderer::Renderer;

pub(crate) fn save_rgba8_png(out_path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(out_path)?;
    let bw = BufWriter::new(file);
    let mut encoder = png::Encoder::new(bw, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    Ok(())
}

pub(crate) fn save_renderer_png(renderer: &Renderer, out_path: &Path) -> Result<()> {
    let (width, height, rgba) = renderer.readback_rgba8()?;
    save_rgba8_png(out_path, width, height, &rgba)
}
