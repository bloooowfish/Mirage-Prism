use egui::{Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, TextStyle, Vec2};

use crate::i18n::UiLanguage;
use mirage_housing::editor::transforms::{CoordSpace, RotationPivot};

use super::super::icons::{IconKind, paint_icon};
use super::super::theme::{
    self, AXIS_X, AXIS_Y, AXIS_Z, ButtonTone, GLASS_ACCENT, GLASS_BTN_ACTIVE, GLASS_BTN_BG,
    GLASS_BTN_HOVER, GLASS_BTN_STROKE, GLASS_DANGER, GLASS_DANGER_TEXT, GLASS_DANGER_TINT_HOVER,
    GLASS_DANGER_TINT_PRESSED, GLASS_DISABLED, GLASS_FILL_HOVER, GLASS_FILL_PRESSED,
    GLASS_FILL_SUBTLE, GLASS_MUTED, GLASS_TEXT, attach_tip, paint_focus_ring, radius, sp,
    text_style_font,
};
use super::super::{EditorUiCommand, EditorUiContext, TransformCmd};

pub(super) fn apply_combo_button_visuals(ui: &mut egui::Ui) {
    let vis = ui.visuals_mut();
    let cr = CornerRadius::same(radius::CTRL);
    vis.widgets.inactive.bg_fill = GLASS_BTN_BG;
    vis.widgets.inactive.weak_bg_fill = GLASS_BTN_BG;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, GLASS_BTN_STROKE);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.inactive.corner_radius = cr;
    vis.widgets.hovered.bg_fill = GLASS_BTN_HOVER;
    vis.widgets.hovered.weak_bg_fill = GLASS_BTN_HOVER;
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, GLASS_ACCENT);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.hovered.corner_radius = cr;
    vis.widgets.active.bg_fill = GLASS_BTN_ACTIVE;
    vis.widgets.active.weak_bg_fill = GLASS_BTN_ACTIVE;
    vis.widgets.active.bg_stroke = Stroke::new(1.0, GLASS_ACCENT);
    vis.widgets.active.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.active.corner_radius = cr;
}

fn format_step(val: f32) -> String {
    if (val - val.round()).abs() < 1e-4 {
        format!("{}", val.round() as i32)
    } else {
        format!("{val:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

pub(super) fn draw_recessed_text_edit(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    hint: &str,
) -> Response {
    ui.scope(|ui| {
        theme::apply_recessed_input_visuals(ui);
        ui.add(
            egui::TextEdit::singleline(text)
                .desired_width(width)
                .hint_text(hint),
        )
    })
    .inner
}

pub(super) fn draw_fixed_label(ui: &mut egui::Ui, size: Vec2, text: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let fg = if ui.is_enabled() {
        color
    } else {
        GLASS_DISABLED
    };
    let font_id = text_style_font(ui, TextStyle::Body);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font_id, fg);
    let pos = Pos2::new(rect.left() + 1.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().with_clip_rect(rect).galley(pos, galley, fg);
}

pub(super) fn draw_axis_prefixed_label(
    ui: &mut egui::Ui,
    size: Vec2,
    prefix: &str,
    axis_char: &str,
    axis_color: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let enabled = ui.is_enabled();
    let prefix_col = if enabled { GLASS_MUTED } else { GLASS_DISABLED };
    let axis_col = if enabled { axis_color } else { GLASS_DISABLED };
    let font_id = text_style_font(ui, TextStyle::Body);
    let mut job = egui::text::LayoutJob::default();
    job.append(
        prefix,
        0.0,
        egui::TextFormat::simple(font_id.clone(), prefix_col),
    );
    job.append(axis_char, 0.0, egui::TextFormat::simple(font_id, axis_col));
    let galley = ui.painter().layout_job(job);
    let pos = Pos2::new(rect.left() + 1.0, rect.center().y - galley.size().y * 0.5);
    ui.painter()
        .with_clip_rect(rect)
        .galley(pos, galley, prefix_col);
}

fn draw_step_char_button(ui: &mut egui::Ui, ch: &str, tip: &str) -> Response {
    let enabled = ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let side = theme::control_h(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), sense);
    let (bg, fg) = if !enabled {
        (GLASS_FILL_SUBTLE.gamma_multiply(0.6), GLASS_DISABLED)
    } else if resp.is_pointer_button_down_on() {
        (GLASS_FILL_PRESSED, Color32::WHITE)
    } else if resp.hovered() {
        (GLASS_FILL_HOVER, Color32::WHITE)
    } else {
        (GLASS_FILL_SUBTLE, GLASS_TEXT)
    };
    let cr = CornerRadius::same(radius::CTRL);
    let painter = ui.painter();
    painter.rect_filled(rect, cr, bg);
    paint_focus_ring(painter, rect, cr, &resp);

    let font_id = text_style_font(ui, TextStyle::Button);
    let galley = painter.layout_no_wrap(ch.to_owned(), font_id, fg);
    let pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, fg);
    attach_tip(resp, enabled, tip)
}

fn draw_axis_letter_cell(ui: &mut egui::Ui, size: Vec2, letter: &str, color: Color32, tip: &str) {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let fg = if ui.is_enabled() {
        color
    } else {
        GLASS_DISABLED
    };
    let font_id = text_style_font(ui, TextStyle::Body);
    let galley = ui.painter().layout_no_wrap(letter.to_owned(), font_id, fg);
    let pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(pos, galley, fg);
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
}

fn draw_rot_label_cell(ui: &mut egui::Ui, size: Vec2, tip: &str) {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let fg = if ui.is_enabled() {
        GLASS_MUTED
    } else {
        GLASS_DISABLED
    };
    let side = (size.x.min(size.y) * 0.80).clamp(10.0, 14.0);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(side));
    paint_icon(ui.painter(), icon_rect, IconKind::RotateRight, fg);
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
}

pub(super) fn draw_trash_count_button(
    ui: &mut egui::Ui,
    count: usize,
    enabled: bool,
    tip: &str,
) -> Response {
    let actual_enabled = enabled && ui.is_enabled();
    let sense = if actual_enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let h = theme::control_h(ui);
    let icon_side = (h * 0.62).clamp(10.0, 18.0);
    let count_text = count.to_string();
    let font_id = text_style_font(ui, TextStyle::Small);
    let measure = ui
        .painter()
        .layout_no_wrap(count_text.clone(), font_id.clone(), GLASS_MUTED);
    let gap = sp::XS;
    let pad_x = sp::S;
    let w = (pad_x * 2.0 + icon_side + gap + measure.size().x)
        .ceil()
        .max(h);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);

    let (bg, fg) = if !actual_enabled {
        (Color32::TRANSPARENT, GLASS_DISABLED)
    } else if resp.is_pointer_button_down_on() {
        (GLASS_DANGER_TINT_PRESSED, GLASS_DANGER_TEXT)
    } else if resp.hovered() {
        (GLASS_DANGER_TINT_HOVER, GLASS_DANGER)
    } else {
        (Color32::TRANSPARENT, GLASS_MUTED)
    };

    let cr = CornerRadius::same(radius::CTRL);
    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, cr, bg);
    }
    paint_focus_ring(painter, rect, cr, &resp);

    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + pad_x + icon_side * 0.5, rect.center().y),
        Vec2::splat(icon_side),
    );
    paint_icon(painter, icon_rect, IconKind::Trash, fg);

    let text_galley = painter.layout_no_wrap(count_text, font_id, fg);
    let text_pos = Pos2::new(
        icon_rect.right() + gap,
        rect.center().y - text_galley.size().y * 0.5,
    );
    painter.galley(text_pos, text_galley, fg);
    attach_tip(resp, actual_enabled, tip)
}

pub(super) fn draw_axis_toned_button(
    ui: &mut egui::Ui,
    axis_char: &str,
    axis_color: Color32,
    tip: &str,
) -> Response {
    let enabled = ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let h = theme::control_h(ui);
    let font_id = text_style_font(ui, TextStyle::Button);
    let measure = ui
        .painter()
        .layout_no_wrap(axis_char.to_owned(), font_id.clone(), axis_color);
    let w = (measure.size().x + sp::L * 2.0).ceil().max(h);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), sense);
    let (bg, fg) = if !enabled {
        (GLASS_FILL_SUBTLE.gamma_multiply(0.6), GLASS_DISABLED)
    } else if resp.is_pointer_button_down_on() {
        (GLASS_FILL_PRESSED, axis_color)
    } else if resp.hovered() {
        (GLASS_FILL_HOVER, axis_color)
    } else {
        (GLASS_FILL_SUBTLE, axis_color)
    };
    let cr = CornerRadius::same(radius::CTRL);
    let painter = ui.painter();
    painter.rect_filled(rect, cr, bg);
    paint_focus_ring(painter, rect, cr, &resp);

    let galley = painter.layout_no_wrap(axis_char.to_owned(), font_id, fg);
    let pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, fg);
    attach_tip(resp, enabled, tip)
}

pub(super) struct TransformTableSpec<'a> {
    pub(super) grid_id: &'a str,
    pub(super) is_relative: bool,
    pub(super) rot_pivot: RotationPivot,
    pub(super) lang: UiLanguage,
}

#[derive(Default)]
pub(super) struct TransformDragFlags {
    pub(super) started: bool,
    pub(super) stopped: bool,
    pub(super) changed: bool,
}

impl TransformDragFlags {
    fn record(&mut self, resp: &Response) {
        self.started |= resp.drag_started();
        self.stopped |= resp.drag_stopped();
        self.changed |= resp.changed();
    }
}

fn draw_mono_drag_value<'a>(ui: &mut egui::Ui, size: Vec2, drag: egui::DragValue<'a>) -> Response {
    ui.scope(|ui| {
        let sz = text_style_font(ui, TextStyle::Button).size;
        ui.style_mut()
            .text_styles
            .insert(TextStyle::Button, egui::FontId::monospace(sz));
        ui.add_sized(size, drag)
    })
    .inner
}

pub(super) fn draw_transform_stepper_table(
    ui: &mut egui::Ui,
    spec: &TransformTableSpec<'_>,
    pos: &mut [f32; 3],
    yaw_deg: &mut f32,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> TransformDragFlags {
    let lang = spec.lang;
    let avail_w = ui.available_width();
    let ctrl_h = theme::control_h(ui);
    let label_w = 14.0f32;
    let step_w = ctrl_h;
    let drag_w = (avail_w - label_w - step_w * 2.0 - sp::S * 3.0).max(52.0);

    let step = data.snap.grid_step.unwrap_or(0.1);
    let ang = data.snap.angle_step_deg.unwrap_or(15.0);
    let step_str = format_step(step);
    let ang_str = format_step(ang);
    let minus_step_tip = lang.tf("inspector.step_move_minus_tip", &[("step", &step_str)]);
    let plus_step_tip = lang.tf("inspector.step_move_plus_tip", &[("step", &step_str)]);
    let minus_ang_tip = lang.tf("inspector.step_rotate_minus_tip", &[("angle", &ang_str)]);
    let plus_ang_tip = lang.tf("inspector.step_rotate_plus_tip", &[("angle", &ang_str)]);
    let rot_tip = if spec.is_relative {
        lang.t("inspector.relative_yaw_tip")
    } else {
        lang.t("inspector.rotation_yaw_tip")
    };

    let mut flags = TransformDragFlags::default();
    let axis_labels = ["X", "Y", "Z"];
    let axis_tips = if spec.is_relative {
        ["ΔX", "ΔY", "ΔZ"]
    } else {
        ["X", "Y", "Z"]
    };
    let axis_colors = [AXIS_X, AXIS_Y, AXIS_Z];

    let step_space = if spec.is_relative {
        data.coord_space
    } else {
        CoordSpace::World
    };

    theme::apply_recessed_input_visuals(ui);
    egui::Grid::new(spec.grid_id)
        .num_columns(4)
        .min_col_width(label_w)
        .spacing([sp::S, sp::XS + 1.0])
        .show(ui, |ui| {
            for idx in 0..3 {
                draw_axis_letter_cell(
                    ui,
                    Vec2::new(label_w, ctrl_h),
                    axis_labels[idx],
                    axis_colors[idx],
                    axis_tips[idx],
                );
                if draw_step_char_button(ui, "-", &minus_step_tip).clicked() {
                    let mut delta = [0.0f32; 3];
                    delta[idx] = -step;
                    commands.push(
                        TransformCmd::TranslateSelected {
                            delta,
                            space: step_space,
                            merge: true,
                        }
                        .into(),
                    );
                }
                let resp = draw_mono_drag_value(
                    ui,
                    Vec2::new(drag_w, ctrl_h),
                    egui::DragValue::new(&mut pos[idx])
                        .speed(0.02)
                        .fixed_decimals(3)
                        .suffix(" m"),
                );
                flags.record(&resp);
                if draw_step_char_button(ui, "+", &plus_step_tip).clicked() {
                    let mut delta = [0.0f32; 3];
                    delta[idx] = step;
                    commands.push(
                        TransformCmd::TranslateSelected {
                            delta,
                            space: step_space,
                            merge: true,
                        }
                        .into(),
                    );
                }
                ui.end_row();
            }

            draw_rot_label_cell(ui, Vec2::new(label_w, ctrl_h), rot_tip);
            if theme::icon_btn(
                ui,
                IconKind::RotateLeft,
                ButtonTone::Secondary,
                true,
                &minus_ang_tip,
            )
            .clicked()
            {
                commands.push(
                    TransformCmd::RotateSelected {
                        delta_rad: (-ang).to_radians(),
                        pivot: spec.rot_pivot,
                    }
                    .into(),
                );
            }
            let rot_resp = draw_mono_drag_value(
                ui,
                Vec2::new(drag_w, ctrl_h),
                egui::DragValue::new(yaw_deg)
                    .speed(0.5)
                    .fixed_decimals(1)
                    .suffix("°"),
            );
            flags.record(&rot_resp);
            if theme::icon_btn(
                ui,
                IconKind::RotateRight,
                ButtonTone::Secondary,
                true,
                &plus_ang_tip,
            )
            .clicked()
            {
                commands.push(
                    TransformCmd::RotateSelected {
                        delta_rad: ang.to_radians(),
                        pivot: spec.rot_pivot,
                    }
                    .into(),
                );
            }
            ui.end_row();
        });

    flags
}
