use egui::{Color32, FontId, Frame, TextStyle, Vec2};

pub use mirage_housing::ui_prefs::{
    DEFAULT_FONT_SIZE_PX, DEFAULT_UI_SCALE_OVERRIDE, FONT_SIZE_PRESETS, MAX_FONT_SIZE_PX,
    MIN_FONT_SIZE_PX, UI_SCALE_PRESETS, clamp_font_size, panel_font_size_px,
};

use super::theme;

const fn premul_u8(c: u8, a: u8) -> u8 {
    ((c as u16 * a as u16 + 127) / 255) as u8
}

pub(crate) const fn rgba_glass(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(premul_u8(r, a), premul_u8(g, a), premul_u8(b, a), a)
}

pub fn small_font_size(font_size_px: f32) -> f32 {
    (clamp_font_size(font_size_px) * 0.84).round().max(9.5)
}

pub fn top_bar_height(font_size_px: f32) -> f32 {
    (clamp_font_size(font_size_px) * 2.3 + 6.0).max(36.0)
}

pub fn apply_font_size_to_style(style: &mut egui::Style, font_size_px: f32) {
    let px = clamp_font_size(font_size_px);
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(px));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(px));
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::monospace((px - 1.0).max(10.0)),
    );
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(small_font_size(px)));
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::proportional((px * 1.25).round()),
    );
    style.spacing.icon_width = px.round().clamp(12.0, 20.0);
    style.spacing.icon_width_inner = (px * 0.55).round().clamp(6.0, 12.0);
}

pub fn apply_panel_compact_style(style: &mut egui::Style, font_size_px: f32) {
    let px = panel_font_size_px(font_size_px);
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(px));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(px));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace((px - 1.0).max(9.5)));
    style.text_styles.insert(
        TextStyle::Small,
        FontId::proportional((px * 0.86).round().max(11.0)),
    );
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::proportional((px * 1.18).round()),
    );
    style.spacing.item_spacing = Vec2::new(6.0, 3.0);
    style.spacing.button_padding = Vec2::new(5.0, 2.0);
    style.spacing.interact_size = Vec2::new(34.0, (px + 6.0).round().clamp(18.0, 24.0));
    style.spacing.slider_rail_height = 6.0;
    style.spacing.icon_width = px.round().clamp(11.0, 17.0);
    style.spacing.icon_width_inner = (px * 0.54).round().clamp(6.0, 10.0);
    style.spacing.icon_spacing = 4.0;
    style.spacing.indent = 12.0;
}

pub fn apply_font_size_to_context(ctx: &egui::Context, font_size_px: f32) {
    let clamped = clamp_font_size(font_size_px);
    let prev = ctx.data(|d| d.get_temp::<f32>(egui::Id::new("mp_applied_font_px")));
    if prev.is_some_and(|p| (p - clamped).abs() <= 1e-4) {
        return;
    }
    ctx.style_mut(|style| apply_font_size_to_style(style, clamped));
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("mp_applied_font_px"), clamped));
}

pub(crate) fn panel_frame_with_opacity(opacity: f32) -> Frame {
    theme::shell_frame_with_opacity(opacity)
}

pub(crate) fn pill_frame(border: Color32) -> Frame {
    theme::banner_frame(border)
}
