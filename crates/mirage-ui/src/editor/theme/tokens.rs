use egui::{Color32, CornerRadius, Frame, Margin, Stroke};

use super::super::rgba_glass;

pub mod sp {
    pub const XS: f32 = 2.0;
    pub const S: f32 = 4.0;
    pub const M: f32 = 6.0;
    pub const L: f32 = 8.0;
    pub const XL: f32 = 12.0;
}

pub mod radius {
    pub const CTRL: u8 = 3;
    pub const CARD: u8 = 4;
    pub const SHELL: u8 = 6;
}

// Surfaces
pub const GLASS_HUD_BG: Color32 = rgba_glass(12, 15, 22, 224);
#[cfg(test)]
pub(crate) const GLASS_PANEL_BG: Color32 = GLASS_HUD_BG;
pub(crate) const GLASS_OVERLAY_BG: Color32 = rgba_glass(11, 14, 21, 236);
pub(crate) const GLASS_POPUP_BG: Color32 = rgba_glass(14, 17, 25, 246);
pub(crate) const GLASS_SECTION_BG: Color32 = rgba_glass(255, 255, 255, 10);
pub(crate) const GLASS_INPUT_BG: Color32 = rgba_glass(8, 10, 16, 225);
pub(crate) const GLASS_INPUT_HOVER_BG: Color32 = rgba_glass(12, 16, 26, 240);
pub(crate) const GLASS_INPUT_STROKE: Color32 = rgba_glass(255, 255, 255, 34);
pub(crate) const GLASS_BORDER: Color32 = rgba_glass(255, 255, 255, 32);
pub(crate) const GLASS_HAIRLINE: Color32 = rgba_glass(255, 255, 255, 20);
pub(crate) const GLASS_ROW_HOVER: Color32 = rgba_glass(255, 255, 255, 14);

// Buttons & selection
pub(crate) const GLASS_BTN_BG: Color32 = rgba_glass(42, 50, 68, 220);
pub(crate) const GLASS_BTN_HOVER: Color32 = rgba_glass(58, 70, 94, 238);
pub(crate) const GLASS_BTN_ACTIVE: Color32 = rgba_glass(72, 88, 118, 245);
pub(crate) const GLASS_BTN_STROKE: Color32 = rgba_glass(255, 255, 255, 42);
pub(crate) const GLASS_BAR_BG: Color32 = rgba_glass(12, 15, 22, 232);
pub(crate) const GLASS_PLACEHOLDER: Color32 = rgba_glass(30, 36, 48, 145);

// Borderless button language: buttons are expressed by fill, never by an outline.
// Outlines are reserved for inputs (text fields, combo boxes) and the focus ring.
pub(crate) const GLASS_FILL_SUBTLE: Color32 = rgba_glass(255, 255, 255, 13);
pub(crate) const GLASS_FILL_HOVER: Color32 = rgba_glass(255, 255, 255, 26);
pub(crate) const GLASS_FILL_PRESSED: Color32 = rgba_glass(255, 255, 255, 36);
pub(crate) const GLASS_ACCENT_TINT: Color32 = rgba_glass(92, 178, 255, 46);
pub(crate) const GLASS_ACCENT_TINT_HOVER: Color32 = rgba_glass(92, 178, 255, 64);
pub(crate) const GLASS_ACCENT_TEXT: Color32 = Color32::from_rgb(170, 214, 255);
pub(crate) const GLASS_PRIMARY_BG: Color32 = rgba_glass(44, 104, 172, 235);
pub(crate) const GLASS_PRIMARY_HOVER: Color32 = rgba_glass(56, 122, 196, 242);
pub(crate) const GLASS_PRIMARY_PRESSED: Color32 = rgba_glass(66, 136, 214, 248);
pub(crate) const GLASS_DANGER_TINT: Color32 = rgba_glass(235, 92, 92, 30);
pub(crate) const GLASS_DANGER_TINT_HOVER: Color32 = rgba_glass(235, 92, 92, 52);
pub(crate) const GLASS_DANGER_TINT_PRESSED: Color32 = rgba_glass(235, 92, 92, 70);

// Text 3-tier + Disabled
pub const GLASS_TEXT: Color32 = Color32::from_rgb(232, 237, 246);
pub(crate) const GLASS_TEXT_DIM: Color32 = Color32::from_rgb(194, 202, 216);
pub const GLASS_MUTED: Color32 = Color32::from_rgb(154, 164, 184);
pub(crate) const GLASS_DISABLED: Color32 = Color32::from_rgb(107, 115, 133);

// Status & Axis
pub(crate) const GLASS_ACCENT: Color32 = Color32::from_rgb(92, 178, 255);
pub(crate) const GLASS_AMBER: Color32 = Color32::from_rgb(245, 185, 76);
pub(crate) const GLASS_DANGER: Color32 = Color32::from_rgb(235, 92, 92);
pub const GLASS_OK: Color32 = Color32::from_rgb(108, 212, 138);
pub(crate) const GLASS_WARN_TEXT: Color32 = Color32::from_rgb(240, 150, 110);
pub(crate) const GLASS_DANGER_BG: Color32 = rgba_glass(58, 22, 26, 228);
pub const GLASS_DANGER_TEXT: Color32 = Color32::from_rgb(255, 198, 198);
pub(crate) const AXIS_X: Color32 = Color32::from_rgb(240, 108, 108);
pub(crate) const AXIS_Y: Color32 = Color32::from_rgb(108, 216, 138);
pub(crate) const AXIS_Z: Color32 = Color32::from_rgb(104, 176, 248);

pub fn control_h(ui: &egui::Ui) -> f32 {
    ui.spacing().interact_size.y.clamp(18.0, 24.0)
}

pub fn row_h(ui: &egui::Ui) -> f32 {
    (control_h(ui) + 2.0).round()
}

pub fn icon_btn_side(ui: &egui::Ui) -> f32 {
    control_h(ui)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thumb {
    Row,
    Card,
    Tile,
}

pub const fn thumb(kind: Thumb) -> f32 {
    match kind {
        Thumb::Row => 16.0,
        Thumb::Card => 24.0,
        Thumb::Tile => 44.0,
    }
}

pub fn hud_bg_with_opacity(opacity: f32) -> Color32 {
    let a = (crate::settings::clamp_panel_opacity(opacity) * 255.0)
        .round()
        .clamp(0.0, 255.0) as u8;
    rgba_glass(12, 15, 22, a)
}

pub fn overlay_bg_with_opacity(opacity: f32) -> Color32 {
    let eff = (crate::settings::clamp_panel_opacity(opacity) + 0.05).min(0.98);
    let a = (eff * 255.0).round().clamp(0.0, 255.0) as u8;
    rgba_glass(11, 14, 21, a)
}

pub fn shell_frame() -> Frame {
    Frame::new()
        .fill(GLASS_HUD_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .corner_radius(CornerRadius::same(radius::SHELL))
        .inner_margin(Margin::same(sp::L as i8))
}

pub fn shell_frame_with_opacity(opacity: f32) -> Frame {
    shell_frame().fill(hud_bg_with_opacity(opacity))
}

pub fn overlay_frame() -> Frame {
    Frame::new()
        .fill(GLASS_OVERLAY_BG)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .corner_radius(CornerRadius::same(radius::SHELL))
        .inner_margin(Margin::same(sp::L as i8))
}

pub fn overlay_frame_with_opacity(opacity: f32) -> Frame {
    overlay_frame().fill(overlay_bg_with_opacity(opacity))
}

pub fn section_frame() -> Frame {
    Frame::new()
        .fill(GLASS_SECTION_BG)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::M as i8, sp::S as i8))
}

pub fn selected_section_frame() -> Frame {
    Frame::new()
        .fill(GLASS_ACCENT_TINT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::M as i8, sp::S as i8))
}

pub fn banner_frame(accent: Color32) -> Frame {
    Frame::new()
        .fill(GLASS_BAR_BG)
        .stroke(Stroke::new(1.0, accent))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::L as i8, sp::M as i8))
}

pub fn modal_frame() -> Frame {
    Frame::new()
        .fill(rgba_glass(14, 18, 26, 242))
        .stroke(Stroke::new(1.0, rgba_glass(150, 196, 245, 76)))
        .corner_radius(CornerRadius::same(radius::SHELL))
        .inner_margin(Margin::same(sp::XL as i8))
}

pub fn apply_recessed_input_visuals(ui: &mut egui::Ui) {
    let vis = ui.visuals_mut();
    let cr = CornerRadius::same(radius::CTRL);
    vis.extreme_bg_color = GLASS_INPUT_BG;
    vis.widgets.noninteractive.bg_fill = GLASS_INPUT_BG;
    vis.widgets.noninteractive.weak_bg_fill = GLASS_INPUT_BG;
    vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, GLASS_INPUT_STROKE);
    vis.widgets.noninteractive.corner_radius = cr;

    vis.widgets.inactive.bg_fill = GLASS_INPUT_BG;
    vis.widgets.inactive.weak_bg_fill = GLASS_INPUT_BG;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, GLASS_INPUT_STROKE);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.inactive.corner_radius = cr;

    vis.widgets.hovered.bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.hovered.weak_bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, GLASS_BTN_STROKE);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.hovered.corner_radius = cr;

    vis.widgets.active.bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.active.weak_bg_fill = GLASS_INPUT_HOVER_BG;
    vis.widgets.active.bg_stroke = Stroke::new(1.2, GLASS_ACCENT);
    vis.widgets.active.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.active.corner_radius = cr;

    for w in [
        &mut vis.widgets.noninteractive,
        &mut vis.widgets.inactive,
        &mut vis.widgets.hovered,
        &mut vis.widgets.active,
        &mut vis.widgets.open,
    ] {
        w.expansion = 0.0;
    }
}
