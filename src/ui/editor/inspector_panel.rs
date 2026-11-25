use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, PopupCloseBehavior, Pos2, Rect, Response,
    RichText, Sense, Stroke, TextStyle, Vec2,
};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::{
    AquariumFishCatalogEntry, FurnitureEntry, MaterialChoiceEntry, SpecialBehavior,
};
use crate::editor::document::{PlacedObject, Transform3D, normalize_yaw};
use crate::editor::transforms::{AlignMode, Axis, CoordSpace, RotationPivot};
use crate::editor::validation::{ValidationIssue, ValidationSeverity};
use crate::i18n::UiLanguage;
use crate::scene::ids::{ObjectId, ZoneScope};

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_popover};
use super::icons::{
    IconKind, dropdown_box_button, frameless_icon_button, paint_icon, paint_inline_icon_label,
    selectable_icon_button,
};
use super::validation_text::{format_validation_issue, issue_prefix};
use super::{
    ActiveMultiDrag, ActiveSingleDrag, EditorUiCommand, EditorUiContext, EditorUiState,
    GLASS_ACCENT, GLASS_AMBER, GLASS_DANGER, GLASS_MUTED, GLASS_TEXT, draw_icon_tile,
    matches_folded_query,
};

const AXIS_X_COLOR: Color32 = Color32::from_rgb(240, 108, 108);
const AXIS_Y_COLOR: Color32 = Color32::from_rgb(108, 216, 138);
const AXIS_Z_COLOR: Color32 = Color32::from_rgb(104, 176, 248);

const STEPPER_GAP: f32 = 4.0;
const ACTION_GAP: f32 = 3.0;

fn section_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(22, 27, 38, 136)
}

fn section_border() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 16)
}

fn section_frame() -> Frame {
    Frame::new()
        .fill(section_bg())
        .stroke(Stroke::new(1.0, section_border()))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(7, 5))
}

fn input_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(8, 10, 16, 228)
}

fn input_hover_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(12, 16, 26, 240)
}

fn input_border() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 30)
}

fn btn_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(44, 53, 72, 225)
}

fn btn_hover() -> Color32 {
    Color32::from_rgba_unmultiplied(62, 75, 102, 240)
}

fn btn_active() -> Color32 {
    Color32::from_rgba_unmultiplied(76, 94, 128, 248)
}

fn btn_border() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 44)
}

fn btn_selected_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(40, 74, 118, 238)
}

fn btn_selected_hover() -> Color32 {
    Color32::from_rgba_unmultiplied(50, 90, 142, 246)
}

fn btn_disabled_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(26, 31, 43, 150)
}

fn btn_disabled_border() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, 14)
}

fn danger_btn_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(78, 30, 36, 220)
}

fn danger_btn_hover() -> Color32 {
    Color32::from_rgba_unmultiplied(104, 38, 46, 238)
}

fn danger_btn_active() -> Color32 {
    Color32::from_rgba_unmultiplied(124, 44, 54, 246)
}

fn danger_btn_border() -> Color32 {
    Color32::from_rgba_unmultiplied(235, 92, 92, 110)
}

fn apply_recessed_input_visuals(ui: &mut egui::Ui) {
    let vis = ui.visuals_mut();
    let bg = input_bg();
    let hover_bg = input_hover_bg();
    let border = input_border();
    vis.extreme_bg_color = bg;
    vis.widgets.noninteractive.bg_fill = bg;
    vis.widgets.noninteractive.weak_bg_fill = bg;
    vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
    vis.widgets.noninteractive.corner_radius = CornerRadius::same(4);
    vis.widgets.inactive.bg_fill = bg;
    vis.widgets.inactive.weak_bg_fill = bg;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, border);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.inactive.corner_radius = CornerRadius::same(4);
    vis.widgets.hovered.bg_fill = hover_bg;
    vis.widgets.hovered.weak_bg_fill = hover_bg;
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, GLASS_ACCENT);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.hovered.corner_radius = CornerRadius::same(4);
    vis.widgets.active.bg_fill = hover_bg;
    vis.widgets.active.weak_bg_fill = hover_bg;
    vis.widgets.active.bg_stroke = Stroke::new(1.2, GLASS_ACCENT);
    vis.widgets.active.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.active.corner_radius = CornerRadius::same(4);
}

fn apply_raised_widget_visuals(ui: &mut egui::Ui) {
    let vis = ui.visuals_mut();
    vis.widgets.inactive.bg_fill = btn_bg();
    vis.widgets.inactive.weak_bg_fill = btn_bg();
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, btn_border());
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.inactive.corner_radius = CornerRadius::same(5);
    vis.widgets.hovered.bg_fill = btn_hover();
    vis.widgets.hovered.weak_bg_fill = btn_hover();
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, GLASS_ACCENT);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.hovered.corner_radius = CornerRadius::same(5);
    vis.widgets.active.bg_fill = btn_active();
    vis.widgets.active.weak_bg_fill = btn_active();
    vis.widgets.active.bg_stroke = Stroke::new(1.0, GLASS_ACCENT);
    vis.widgets.active.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.active.corner_radius = CornerRadius::same(5);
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

#[derive(Clone, Copy)]
enum ButtonTone {
    Normal,
    Selected,
    Danger,
}

struct RaisedButton<'a> {
    text: &'a str,
    icon: Option<(IconKind, Color32)>,
    text_color: Color32,
    tone: ButtonTone,
    enabled: bool,
    small_text: bool,
    tooltip: &'a str,
}

impl<'a> RaisedButton<'a> {
    fn normal(text: &'a str) -> Self {
        Self {
            text,
            icon: None,
            text_color: GLASS_TEXT,
            tone: ButtonTone::Normal,
            enabled: true,
            small_text: false,
            tooltip: "",
        }
    }

    fn with_icon(mut self, kind: IconKind, color: Color32) -> Self {
        self.icon = Some((kind, color));
        self
    }

    fn with_text_color(mut self, color: Color32) -> Self {
        self.text_color = color;
        self
    }

    fn with_tone(mut self, tone: ButtonTone) -> Self {
        self.tone = tone;
        self
    }

    fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn with_small_text(mut self, small: bool) -> Self {
        self.small_text = small;
        self
    }

    fn with_tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = tooltip;
        self
    }
}

fn text_style_font(ui: &egui::Ui, style: TextStyle) -> FontId {
    ui.style()
        .text_styles
        .get(&style)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(14.0))
}

fn measure_raised_button_width(ui: &egui::Ui, text: &str, has_icon: bool, small_text: bool) -> f32 {
    let style = if small_text {
        TextStyle::Small
    } else {
        TextStyle::Button
    };
    let font_id = text_style_font(ui, style);
    let font_h = font_id.size;
    let text_w = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font_id, GLASS_TEXT)
        .size()
        .x;
    let icon_w = if has_icon {
        (font_h * 0.88).clamp(10.0, 15.0) + 2.5
    } else {
        0.0
    };
    (text_w + icon_w + 7.0).ceil()
}

fn raised_button_colors(
    tone: ButtonTone,
    text_color: Color32,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) -> (Color32, Color32, Color32) {
    if !enabled {
        return (
            btn_disabled_bg(),
            btn_disabled_border(),
            text_color.gamma_multiply(0.42),
        );
    }
    match tone {
        ButtonTone::Danger => {
            let bg = if pressed {
                danger_btn_active()
            } else if hovered {
                danger_btn_hover()
            } else {
                danger_btn_bg()
            };
            let border = if hovered {
                GLASS_DANGER
            } else {
                danger_btn_border()
            };
            (bg, border, text_color)
        }
        ButtonTone::Selected => {
            let bg = if hovered {
                btn_selected_hover()
            } else {
                btn_selected_bg()
            };
            (bg, GLASS_ACCENT, text_color)
        }
        ButtonTone::Normal => {
            let bg = if pressed {
                btn_active()
            } else if hovered {
                btn_hover()
            } else {
                btn_bg()
            };
            let border = if hovered { GLASS_ACCENT } else { btn_border() };
            (bg, border, text_color)
        }
    }
}

fn draw_raised_button(ui: &mut egui::Ui, size: Vec2, spec: RaisedButton<'_>) -> Response {
    let enabled = spec.enabled && ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let (bg, border, fg) = raised_button_colors(
        spec.tone,
        spec.text_color,
        enabled,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let style = if spec.small_text {
        TextStyle::Small
    } else {
        TextStyle::Button
    };
    let font_id = text_style_font(ui, style);
    let font_h = font_id.size;
    let galley = painter.layout_no_wrap(spec.text.to_owned(), font_id, fg);
    let inner = rect.shrink2(Vec2::new(2.5, 1.0));

    if let Some((kind, icon_col)) = spec.icon {
        let icon_side = (font_h * 0.88).clamp(10.0, 15.0);
        let gap = 2.5;
        let content_w = icon_side + gap + galley.size().x;
        let start_x = if content_w <= inner.width() {
            inner.center().x - content_w * 0.5
        } else {
            inner.left()
        };
        let icon_rect = Rect::from_center_size(
            Pos2::new(start_x + icon_side * 0.5, rect.center().y),
            Vec2::splat(icon_side),
        );
        let tinted_icon = if enabled {
            icon_col
        } else {
            icon_col.gamma_multiply(0.42)
        };
        paint_icon(painter, icon_rect, kind, tinted_icon);

        let text_left = start_x + icon_side + gap;
        let text_clip = Rect::from_min_max(
            Pos2::new(text_left.min(inner.right()), inner.top()),
            inner.max,
        );
        let text_pos = Pos2::new(text_left, rect.center().y - galley.size().y * 0.5);
        painter
            .with_clip_rect(text_clip)
            .galley(text_pos, galley, fg);
    } else {
        let start_x = if galley.size().x <= inner.width() {
            inner.center().x - galley.size().x * 0.5
        } else {
            inner.left()
        };
        let text_pos = Pos2::new(start_x, rect.center().y - galley.size().y * 0.5);
        painter.with_clip_rect(inner).galley(text_pos, galley, fg);
    }

    if spec.tooltip.is_empty() {
        resp
    } else if enabled {
        resp.on_hover_text(spec.tooltip)
    } else {
        resp.on_disabled_hover_text(spec.tooltip)
    }
}

fn draw_recessed_drag_value(ui: &mut egui::Ui, size: Vec2, drag: egui::DragValue<'_>) -> Response {
    ui.scope(|ui| {
        apply_recessed_input_visuals(ui);
        ui.spacing_mut().interact_size = size;
        ui.spacing_mut().button_padding = Vec2::new(5.0, 2.0);
        ui.add_sized(size, drag)
    })
    .inner
}

fn draw_recessed_text_edit(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    hint: &str,
) -> Response {
    ui.scope(|ui| {
        apply_recessed_input_visuals(ui);
        ui.add(
            egui::TextEdit::singleline(text)
                .desired_width(width)
                .hint_text(hint),
        )
    })
    .inner
}

fn draw_fixed_label(ui: &mut egui::Ui, size: Vec2, text: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let fg = if ui.is_enabled() {
        color
    } else {
        color.gamma_multiply(0.45)
    };
    let font_id = text_style_font(ui, TextStyle::Body);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font_id, fg);
    let pos = Pos2::new(rect.left() + 1.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().with_clip_rect(rect).galley(pos, galley, fg);
}

struct TransformRowLayout {
    avail_w: f32,
    row_h: f32,
    label_w: f32,
    step_btn_w: f32,
}

struct TransformRowSpec<'a> {
    label: &'a str,
    label_color: Color32,
    minus_text: &'a str,
    plus_text: &'a str,
    minus_tip: &'a str,
    plus_tip: &'a str,
    small_step_text: bool,
}

#[derive(Default)]
struct TransformRowOutcome {
    drag_started: bool,
    drag_stopped: bool,
    drag_changed: bool,
    step_delta: i8,
}

fn draw_stepper_drag_row(
    ui: &mut egui::Ui,
    layout: &TransformRowLayout,
    spec: &TransformRowSpec<'_>,
    drag: egui::DragValue<'_>,
) -> TransformRowOutcome {
    let mut out = TransformRowOutcome::default();
    let drag_w =
        (layout.avail_w - layout.label_w - layout.step_btn_w * 2.0 - STEPPER_GAP * 3.0).max(52.0);
    let step_size = Vec2::new(layout.step_btn_w, layout.row_h);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = STEPPER_GAP;
        draw_fixed_label(
            ui,
            Vec2::new(layout.label_w, layout.row_h),
            spec.label,
            spec.label_color,
        );
        if draw_raised_button(
            ui,
            step_size,
            RaisedButton::normal(spec.minus_text)
                .with_small_text(spec.small_step_text)
                .with_tooltip(spec.minus_tip),
        )
        .clicked()
        {
            out.step_delta = -1;
        }
        let resp = draw_recessed_drag_value(ui, Vec2::new(drag_w, layout.row_h), drag);
        out.drag_started = resp.drag_started();
        out.drag_stopped = resp.drag_stopped();
        out.drag_changed = resp.changed();
        if draw_raised_button(
            ui,
            step_size,
            RaisedButton::normal(spec.plus_text)
                .with_small_text(spec.small_step_text)
                .with_tooltip(spec.plus_tip),
        )
        .clicked()
        {
            out.step_delta = 1;
        }
    });
    out
}

struct TransformTableSpec<'a> {
    axis_labels: [&'a str; 3],
    rot_label: &'a str,
    label_w: f32,
    rot_pivot: RotationPivot,
    font_size_px: f32,
    lang: UiLanguage,
}

#[derive(Default)]
struct TransformDragFlags {
    started: bool,
    stopped: bool,
    changed: bool,
}

fn draw_transform_stepper_table(
    ui: &mut egui::Ui,
    spec: &TransformTableSpec<'_>,
    pos: &mut [f32; 3],
    yaw_deg: &mut f32,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) -> TransformDragFlags {
    let lang = spec.lang;
    let avail_w = ui.available_width();
    let row_h = (spec.font_size_px + 7.0).round().clamp(19.0, 26.0);
    let rot_btn_w = (spec.font_size_px * 2.95).round().clamp(36.0, 46.0);
    let step = data.snap.grid_step.unwrap_or(0.1);
    let ang = data.snap.angle_step_deg.unwrap_or(15.0);
    let step_str = format_step(step);
    let ang_str = format_step(ang);
    let move_word = lang.pick("이동", "Move", "移動");
    let rot_word = lang.pick("회전", "Rotate", "回転");
    let minus_step_tip = format!("-{step_str} {move_word}");
    let plus_step_tip = format!("+{step_str} {move_word}");
    let minus_ang_lbl = format!("-{ang_str}°");
    let plus_ang_lbl = format!("+{ang_str}°");
    let minus_ang_tip = format!("-{ang_str}° {rot_word}");
    let plus_ang_tip = format!("+{ang_str}° {rot_word}");

    ui.spacing_mut().item_spacing.y = 4.0;
    let mut flags = TransformDragFlags::default();
    let pos_layout = TransformRowLayout {
        avail_w,
        row_h,
        label_w: spec.label_w,
        step_btn_w: row_h,
    };
    let axis_colors = [AXIS_X_COLOR, AXIS_Y_COLOR, AXIS_Z_COLOR];
    for idx in 0..3 {
        let row_spec = TransformRowSpec {
            label: spec.axis_labels[idx],
            label_color: axis_colors[idx],
            minus_text: "-",
            plus_text: "+",
            minus_tip: &minus_step_tip,
            plus_tip: &plus_step_tip,
            small_step_text: false,
        };
        let drag = egui::DragValue::new(&mut pos[idx])
            .speed(0.02)
            .fixed_decimals(3);
        let out = draw_stepper_drag_row(ui, &pos_layout, &row_spec, drag);
        flags.started |= out.drag_started;
        flags.stopped |= out.drag_stopped;
        flags.changed |= out.drag_changed;
        if out.step_delta != 0 {
            let mut delta = [0.0f32; 3];
            delta[idx] = step * f32::from(out.step_delta);
            commands.push(EditorUiCommand::TranslateSelected {
                delta,
                space: data.coord_space,
                merge: true,
            });
        }
    }

    let rot_layout = TransformRowLayout {
        avail_w,
        row_h,
        label_w: spec.label_w,
        step_btn_w: rot_btn_w,
    };
    let rot_spec = TransformRowSpec {
        label: spec.rot_label,
        label_color: GLASS_MUTED,
        minus_text: &minus_ang_lbl,
        plus_text: &plus_ang_lbl,
        minus_tip: &minus_ang_tip,
        plus_tip: &plus_ang_tip,
        small_step_text: true,
    };
    let rot_drag = egui::DragValue::new(yaw_deg)
        .speed(0.5)
        .fixed_decimals(1)
        .suffix("°");
    let rot_out = draw_stepper_drag_row(ui, &rot_layout, &rot_spec, rot_drag);
    flags.started |= rot_out.drag_started;
    flags.stopped |= rot_out.drag_stopped;
    flags.changed |= rot_out.drag_changed;
    if rot_out.step_delta != 0 {
        commands.push(EditorUiCommand::RotateSelected {
            delta_rad: (ang * f32::from(rot_out.step_delta)).to_radians(),
            pivot: spec.rot_pivot,
        });
    }

    ui.add_space(4.0);
    let floor_h = (row_h + 2.0).clamp(21.0, 28.0);
    if draw_raised_button(
        ui,
        Vec2::new(avail_w, floor_h),
        RaisedButton::normal(lang.pick("바닥으로 내리기", "Drop to Floor", "床に接地"))
            .with_tooltip(lang.pick(
                "선택 가구를 바닥 높이로 내림",
                "Drop selected item(s) onto the floor",
                "選択した家具を床の高さに接地",
            )),
    )
    .clicked()
    {
        commands.push(EditorUiCommand::DropSelectedToFloor);
    }

    flags
}

pub fn draw_inspector_panel(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let max_content_h = ui.available_height();
    draw_inspector_panel_bounded(ui, state, data, max_content_h, commands);
}

pub fn draw_inspector_panel_bounded(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    max_content_h: f32,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let start_y = ui.cursor().top();
    ui.horizontal(|ui| {
        ui.strong(lang.pick("인스펙터", "Inspector", "インスペクタ"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let exp_side = (super::panel_font_size_px(state.font_size_px) + 7.0)
                .round()
                .clamp(19.0, 26.0);
            let (exp_icon, exp_tip) = if state.inspector_expanded {
                (
                    IconKind::ChevronDown,
                    lang.pick(
                        "배치 목록과 함께 분할 보기",
                        "Split view with Outliner",
                        "配置リストと分割表示",
                    ),
                )
            } else {
                (
                    IconKind::ChevronUp,
                    lang.pick(
                        "인스펙터 전체 높이로 펼치기",
                        "Expand Inspector full height",
                        "インスペクタを最大高さで展開",
                    ),
                )
            };
            if selectable_icon_button(
                ui,
                state.inspector_expanded,
                exp_icon,
                Vec2::splat(exp_side),
                GLASS_MUTED,
                exp_tip,
            )
            .clicked()
            {
                state.inspector_expanded = !state.inspector_expanded;
            }
            let (pin_icon, pin_txt, pin_col, pin_tone) = if state.inspector_pinned {
                (
                    IconKind::PinActive,
                    lang.pick("고정됨", "Pinned", "固定中"),
                    GLASS_ACCENT,
                    ButtonTone::Selected,
                )
            } else {
                (
                    IconKind::Pin,
                    lang.pick("고정", "Pin", "固定"),
                    GLASS_MUTED,
                    ButtonTone::Normal,
                )
            };
            let pin_w = measure_raised_button_width(ui, pin_txt, true, true) + 4.0;
            if draw_raised_button(
                ui,
                Vec2::new(pin_w, exp_side),
                RaisedButton::normal(pin_txt)
                    .with_icon(pin_icon, pin_col)
                    .with_tone(pin_tone)
                    .with_small_text(true)
                    .with_tooltip(lang.pick(
                        "선택 해제 시에도 인스펙터 패널 유지",
                        "Keep Inspector open when nothing is selected",
                        "選択解除時もインスペクタを表示し続ける",
                    )),
            )
            .clicked()
            {
                state.inspector_pinned = !state.inspector_pinned;
            }
        });
    });
    ui.separator();

    let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if esc_pressed
        && (state.inspector.active_single_drag.take().is_some()
            || state.inspector.active_multi_drag.take().is_some())
    {
        commands.push(EditorUiCommand::CancelTransformGesture);
    }

    let sel_len = data.session.selection.len();
    if sel_len == 0 {
        state.inspector.active_single_drag = None;
        state.inspector.active_multi_drag = None;
        ui.add_space(6.0);
        ui.colored_label(
            GLASS_MUTED,
            lang.pick(
                "선택된 가구가 없습니다.",
                "No item selected.",
                "選択中の家具がありません。",
            ),
        );
        ui.small(lang.pick(
            "뷰포트에서 가구를 클릭하거나 아웃라이너에서 선택하세요.",
            "Click an item in the viewport or select one in the Outliner.",
            "ビューポートまたはアウトライナーから家具を選択してください。",
        ));
        return;
    }

    let used_h = (ui.cursor().top() - start_y).max(0.0);
    let scroll_max_h = (max_content_h - used_h).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("mp_inspector_scroll")
        .max_height(scroll_max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if sel_len == 1 {
                state.inspector.active_multi_drag = None;
                let id = data.session.selection.ordered_ids()[0];
                let scope = data.session.active_scope();
                let obj = data
                    .session
                    .document
                    .scope_objects(scope)
                    .iter()
                    .find(|o| o.id == id)
                    .cloned();
                if let Some(obj) = obj {
                    draw_single_inspector(ui, &obj, scope, state, data, commands);
                }
            } else {
                state.inspector.active_single_drag = None;
                draw_multi_inspector(ui, state, data, commands);
            }
        });
}

fn draw_single_inspector(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let entry = data
        .catalog
        .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
        .cloned();
    let is_locked = is_object_effectively_locked(obj, data, scope);

    draw_single_header_card(ui, obj, entry.as_ref(), is_locked, state, data, commands);
    if let Some(report) = data.validation {
        let issues = report.issues_for(obj.id);
        if !issues.is_empty() {
            ui.add_space(4.0);
            draw_single_validation_card(
                ui,
                report.severity_for(obj.id),
                issues,
                scope,
                state.ui_lang,
                data,
            );
        }
    }
    ui.add_space(4.0);
    draw_single_transform_card(ui, obj, is_locked, state, data, commands);
    ui.add_space(4.0);
    draw_single_stain_card(ui, obj, entry.as_ref(), is_locked, state, data, commands);
    ui.add_space(4.0);
    draw_single_special_card(ui, obj, entry.as_ref(), is_locked, state, data, commands);
}

fn draw_single_validation_card(
    ui: &mut egui::Ui,
    worst: ValidationSeverity,
    issues: &[ValidationIssue],
    scope: ZoneScope,
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
) {
    let (fill, stroke, title, title_col) = match worst {
        ValidationSeverity::Error => (
            Color32::from_rgba_unmultiplied(64, 22, 26, 200),
            Color32::from_rgba_unmultiplied(235, 92, 92, 130),
            lang.pick(
                "배치 규칙 위반",
                "Placement Rule Violation",
                "配置ルール違反",
            ),
            GLASS_DANGER,
        ),
        ValidationSeverity::Warning | ValidationSeverity::Ok => (
            Color32::from_rgba_unmultiplied(62, 46, 18, 200),
            Color32::from_rgba_unmultiplied(245, 185, 76, 130),
            lang.pick("배치 주의사항", "Placement Warning", "配置の注意事項"),
            GLASS_AMBER,
        ),
    };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(8, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add(egui::Label::new(RichText::new(title).small().strong().color(title_col)).wrap());
            for issue in issues {
                let prefix = issue_prefix(issue.severity);
                let col = match issue.severity {
                    ValidationSeverity::Error => GLASS_DANGER,
                    ValidationSeverity::Warning => GLASS_AMBER,
                    ValidationSeverity::Ok => GLASS_TEXT,
                };
                let detail = format_validation_issue(
                    issue,
                    lang,
                    data.catalog,
                    scope,
                    &data.session.document,
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{prefix} {detail}"))
                            .small()
                            .color(col),
                    )
                    .wrap(),
                );
            }
        });
}

fn is_object_effectively_locked(
    obj: &PlacedObject,
    data: &EditorUiContext<'_>,
    scope: ZoneScope,
) -> bool {
    if obj.locked {
        return true;
    }
    let Some(gid) = obj.group_id else {
        return false;
    };
    data.session
        .document
        .scope_groups(scope)
        .iter()
        .any(|g| g.id == gid && g.locked)
}

fn draw_single_header_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let panel_px = super::panel_font_size_px(state.font_size_px);
            let icon_id = entry.map(|e| e.icon_id).unwrap_or(0);
            let icon_side = (panel_px * 2.4).round().clamp(28.0, 36.0);
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                icon_id,
                Vec2::splat(icon_side),
            );
            let lang = state.ui_lang;
            let title = entry
                .map(|e| e.name.as_str())
                .unwrap_or_else(|| lang.pick("알 수 없는 가구", "Unknown Item", "不明な家具"));
            ui.add(egui::Label::new(RichText::new(title).strong().color(GLASS_TEXT)).truncate())
                .on_hover_text(title);
        });

        let panel_px = super::panel_font_size_px(state.font_size_px);
        ui.add_space(5.0);
        draw_single_quick_action_strip(ui, obj, is_locked, panel_px, state.ui_lang, commands);

        ui.add_space(4.0);
        let save_h = (panel_px + 7.0).round().clamp(19.0, 26.0);
        let lang = state.ui_lang;
        if draw_raised_button(
            ui,
            Vec2::new(ui.available_width(), save_h),
            RaisedButton::normal(lang.pick("디자인 저장", "Save Design", "デザイン保存"))
                .with_icon(IconKind::Designs, GLASS_ACCENT)
                .with_small_text(true)
                .with_tooltip(lang.pick(
                    "현재 선택 가구를 조합 가구 디자인으로 저장",
                    "Save selected furniture as a custom design",
                    "選択した家具をカスタムデザインとして保存",
                )),
        )
        .clicked()
        {
            state.open_save_design_prompt();
        }
    });
}

fn build_single_quick_specs(
    obj: &PlacedObject,
    is_locked: bool,
    lang: UiLanguage,
) -> [RaisedButton<'static>; 5] {
    let (lock_txt, lock_icon, lock_col, lock_tip, lock_tone) = if obj.locked {
        (
            lang.pick("잠김", "Locked", "固定中"),
            IconKind::Lock,
            GLASS_AMBER,
            lang.pick("잠금 해제", "Unlock", "固定解除"),
            ButtonTone::Selected,
        )
    } else {
        (
            lang.pick("잠금", "Lock", "固定"),
            IconKind::Unlock,
            GLASS_MUTED,
            lang.pick("잠금", "Lock", "固定"),
            ButtonTone::Normal,
        )
    };
    let (hide_txt, hide_icon, hide_col, hide_tip, hide_tone) = if obj.hidden {
        (
            lang.pick("숨김됨", "Hidden", "非表示"),
            IconKind::EyeOff,
            GLASS_MUTED,
            lang.pick("표시", "Show", "表示"),
            ButtonTone::Selected,
        )
    } else {
        (
            lang.pick("숨김", "Hide", "隠す"),
            IconKind::Eye,
            GLASS_TEXT,
            lang.pick("숨기기", "Hide", "非表示"),
            ButtonTone::Normal,
        )
    };
    [
        RaisedButton::normal(lang.pick("포커스", "Focus", "焦点"))
            .with_small_text(true)
            .with_tooltip(lang.pick(
                "선택 가구로 카메라 이동 (F)",
                "Frame selected item (F)",
                "選択家具にカメラ移動 (F)",
            )),
        RaisedButton::normal(lock_txt)
            .with_icon(lock_icon, lock_col)
            .with_tone(lock_tone)
            .with_small_text(true)
            .with_tooltip(lock_tip),
        RaisedButton::normal(hide_txt)
            .with_icon(hide_icon, hide_col)
            .with_tone(hide_tone)
            .with_small_text(true)
            .with_tooltip(hide_tip),
        RaisedButton::normal(lang.pick("복제", "Dup", "複製"))
            .with_small_text(true)
            .with_tooltip(lang.pick(
                "선택 가구 복제 (Ctrl+D)",
                "Duplicate selected item (Ctrl+D)",
                "選択家具を複製 (Ctrl+D)",
            )),
        RaisedButton::normal(lang.pick("삭제", "Del", "削除"))
            .with_text_color(GLASS_DANGER)
            .with_tone(ButtonTone::Danger)
            .with_enabled(!is_locked)
            .with_small_text(true)
            .with_tooltip(lang.pick(
                "선택 가구 삭제 (Del)",
                "Delete selected item (Del)",
                "選択家具を削除 (Del)",
            )),
    ]
}

fn draw_single_quick_action_strip(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    font_size_px: f32,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    let specs = build_single_quick_specs(obj, is_locked, lang);
    let min_ws: [f32; 5] = [
        measure_raised_button_width(ui, specs[0].text, false, true),
        measure_raised_button_width(ui, specs[1].text, true, true),
        measure_raised_button_width(ui, specs[2].text, true, true),
        measure_raised_button_width(ui, specs[3].text, false, true),
        measure_raised_button_width(ui, specs[4].text, false, true),
    ];

    let avail_w = ui.available_width();
    let btn_h = (font_size_px + 7.0).round().clamp(19.0, 26.0);
    let total_min = min_ws.iter().sum::<f32>() + ACTION_GAP * 4.0;
    let mut clicked = [false; 5];

    if total_min <= avail_w {
        let extra = (avail_w - total_min) / 5.0;
        let mut used = 0.0f32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ACTION_GAP;
            for (idx, spec) in specs.into_iter().enumerate() {
                let w = if idx < 4 {
                    let v = (min_ws[idx] + extra).floor();
                    used += v + ACTION_GAP;
                    v
                } else {
                    (avail_w - used).max(20.0)
                };
                clicked[idx] = draw_raised_button(ui, Vec2::new(w, btn_h), spec).clicked();
            }
        });
    } else {
        let [s0, s1, s2, s3, s4] = specs;
        let top_min = (min_ws[0] + min_ws[1] + min_ws[2]).max(1.0);
        let top_avail = (avail_w - ACTION_GAP * 2.0).max(60.0);
        let w0 = (top_avail * (min_ws[0] / top_min)).floor().max(20.0);
        let w1 = (top_avail * (min_ws[1] / top_min)).floor().max(20.0);
        let w2 = (top_avail - w0 - w1).max(20.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ACTION_GAP;
            clicked[0] = draw_raised_button(ui, Vec2::new(w0, btn_h), s0).clicked();
            clicked[1] = draw_raised_button(ui, Vec2::new(w1, btn_h), s1).clicked();
            clicked[2] = draw_raised_button(ui, Vec2::new(w2, btn_h), s2).clicked();
        });
        ui.add_space(4.0);
        let half_w = ((avail_w - ACTION_GAP) * 0.5).floor().max(32.0);
        let rem_w = (avail_w - ACTION_GAP - half_w).max(32.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ACTION_GAP;
            clicked[3] = draw_raised_button(ui, Vec2::new(half_w, btn_h), s3).clicked();
            clicked[4] = draw_raised_button(ui, Vec2::new(rem_w, btn_h), s4).clicked();
        });
    }

    if clicked[0] {
        commands.push(EditorUiCommand::FocusObject(obj.id));
    }
    if clicked[1] {
        commands.push(EditorUiCommand::ToggleObjectLocked {
            id: obj.id,
            locked: !obj.locked,
        });
    }
    if clicked[2] {
        commands.push(EditorUiCommand::ToggleObjectHidden {
            id: obj.id,
            hidden: !obj.hidden,
        });
    }
    if clicked[3] {
        commands.push(EditorUiCommand::DuplicateSelected);
    }
    if clicked[4] {
        commands.push(EditorUiCommand::DeleteObjects(vec![obj.id]));
    }
}

fn draw_single_transform_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(lang.pick("위치 · 회전", "Position & Rotation", "位置・回転"))
                    .strong()
                    .color(GLASS_TEXT),
            );
            if is_locked {
                paint_inline_icon_label(
                    ui,
                    IconKind::Lock,
                    lang.pick("잠금됨", "Locked", "固定中"),
                    GLASS_AMBER,
                );
            }
        });
        ui.add_space(6.0);

        let mut tf = state
            .inspector
            .active_single_drag
            .as_ref()
            .filter(|d| d.object_id == obj.id)
            .map(|d| d.working)
            .unwrap_or(obj.transform);

        let panel_px = super::panel_font_size_px(state.font_size_px);
        let table_spec = TransformTableSpec {
            axis_labels: ["X", "Y", "Z"],
            rot_label: lang.pick("회전", "Yaw", "回転"),
            label_w: (panel_px * 2.35).round().clamp(30.0, 44.0),
            rot_pivot: RotationPivot::IndividualOrigins,
            font_size_px: panel_px,
            lang,
        };

        ui.add_enabled_ui(!is_locked, |ui| {
            let mut yaw_deg = tf.rotation_rad.to_degrees();
            let flags = draw_transform_stepper_table(
                ui,
                &table_spec,
                &mut tf.pos,
                &mut yaw_deg,
                data,
                commands,
            );
            if flags.changed {
                tf.rotation_rad = normalize_yaw(yaw_deg.to_radians());
            }
            emit_single_transform_gesture(
                obj.id,
                tf,
                flags.started,
                flags.changed,
                flags.stopped,
                state,
                commands,
            );
        });
    });
}

fn emit_single_transform_gesture(
    id: ObjectId,
    next_tf: Transform3D,
    started: bool,
    changed: bool,
    stopped: bool,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    if started {
        state.inspector.active_single_drag = Some(ActiveSingleDrag {
            object_id: id,
            working: next_tf,
        });
        commands.push(EditorUiCommand::BeginTransformGesture {
            label: "Transform furniture".to_owned(),
        });
    }
    if changed {
        if let Some(drag) = state
            .inspector
            .active_single_drag
            .as_mut()
            .filter(|d| d.object_id == id)
        {
            drag.working = next_tf;
            commands.push(EditorUiCommand::PreviewTransformGesture {
                entries: vec![(id, next_tf)],
            });
        } else {
            commands.push(EditorUiCommand::SetObjectTransform {
                id,
                transform: next_tf,
            });
        }
    }
    if stopped && state.inspector.active_single_drag.take().is_some() {
        commands.push(EditorUiCommand::CommitTransformGesture);
    }
}

fn draw_single_stain_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(lang.pick("염색", "Dye", "染色"))
                .strong()
                .color(GLASS_TEXT),
        );
        ui.add_space(4.0);
        let dyeable = entry.is_none_or(|e| e.dye_count > 0) || obj.stain != 0;
        if !dyeable {
            ui.colored_label(
                GLASS_MUTED,
                lang.pick(
                    "염색을 지원하지 않는 가구입니다.",
                    "This item cannot be dyed.",
                    "染色非対応の家具です。",
                ),
            );
            return;
        }
        ui.add_enabled_ui(!is_locked, |ui| {
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
            };
            if let Some(stain) = draw_stain_swatch_popover(
                ui,
                "mp_insp_single_dye",
                obj.stain,
                DyeSearchSlot::Inspector,
                state,
                &dye_env,
            ) && stain != obj.stain
            {
                commands.push(EditorUiCommand::DyeSelected { stain });
            }
        });
    });
}

fn draw_single_special_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    entry: Option<&FurnitureEntry>,
    is_locked: bool,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let special = entry.map(|e| e.special).unwrap_or(SpecialBehavior::None);
    let has_specific = matches!(
        special,
        SpecialBehavior::Aquarium { .. }
            | SpecialBehavior::MaterialSlot { .. }
            | SpecialBehavior::InteractiveSwitch
    );

    if has_specific {
        let panel_px = super::panel_font_size_px(state.font_size_px);
        section_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!is_locked, |ui| match special {
                SpecialBehavior::Aquarium { tier } => {
                    draw_aquarium_editor(ui, obj, tier, state, data, commands);
                }
                SpecialBehavior::MaterialSlot { vase_kind } => {
                    draw_material_slot_editor(ui, obj, vase_kind, state, data, commands);
                }
                SpecialBehavior::InteractiveSwitch => {
                    draw_interactive_switch_editor(ui, obj, panel_px, lang, commands);
                }
                _ => {}
            });
        });
        ui.add_space(4.0);
    }

    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::CollapsingHeader::new(
            RichText::new(lang.pick("고급 상태 값", "Advanced State", "詳細ステート"))
                .small()
                .color(GLASS_MUTED),
        )
        .id_salt("mp_insp_adv_sgb")
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
            let row_h = (super::panel_font_size_px(state.font_size_px) + 7.0)
                .round()
                .clamp(19.0, 26.0);
            ui.add_enabled_ui(!is_locked, |ui| {
                let mut sgb_state = obj.sgb_state;
                ui.horizontal(|ui| {
                    ui.colored_label(
                        GLASS_MUTED,
                        lang.pick("상태 번호", "State ID", "ステート番号"),
                    );
                    let drag_w = ui.available_width().max(56.0);
                    if draw_recessed_drag_value(
                        ui,
                        Vec2::new(drag_w, row_h),
                        egui::DragValue::new(&mut sgb_state).range(0..=15),
                    )
                    .changed()
                    {
                        commands.push(EditorUiCommand::SetObjectCustomData {
                            id: obj.id,
                            material_item_key: obj.material_item_key,
                            sgb_state,
                            object_data: Box::new(obj.object_data.clone()),
                        });
                    }
                });
            });
        });
    });
}

fn draw_interactive_switch_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    font_size_px: f32,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    ui.label(
        RichText::new(lang.pick("상호작용 스위치", "Interactive Switch", "ギミックスイッチ"))
            .strong()
            .color(GLASS_TEXT),
    );
    ui.add_space(6.0);
    let is_alt = obj.sgb_state > 0;
    let label = if is_alt {
        lang.pick(
            "상태: 전환됨 (State 1)",
            "State: Toggled (1)",
            "状態: 切替済 (State 1)",
        )
    } else {
        lang.pick(
            "상태: 기본 (State 0)",
            "State: Default (0)",
            "状態: 標準 (State 0)",
        )
    };
    let tone = if is_alt {
        ButtonTone::Selected
    } else {
        ButtonTone::Normal
    };
    let btn_h = (font_size_px + 8.0).round().clamp(21.0, 28.0);
    if draw_raised_button(
        ui,
        Vec2::new(ui.available_width(), btn_h),
        RaisedButton::normal(label)
            .with_tone(tone)
            .with_tooltip(lang.pick(
                "클릭하여 상호작용 상태 전환",
                "Click to toggle interactive state",
                "クリックでギミック状態を切替",
            )),
    )
    .clicked()
    {
        let next_state = if is_alt { 0 } else { 1 };
        commands.push(EditorUiCommand::SetObjectCustomData {
            id: obj.id,
            material_item_key: obj.material_item_key,
            sgb_state: next_state,
            object_data: Box::new(obj.object_data.clone()),
        });
    }
}

fn draw_material_slot_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    vase_kind: u8,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let title = match vase_kind {
        1 => lang.pick("화병 꽃 선택", "Vase Flower", "花瓶の花"),
        2 => lang.pick("액자 그림 선택", "Picture Frame Art", "額縁の絵画"),
        3 => lang.pick(
            "칸막이 벽지 선택",
            "Partition Wallpaper",
            "パーティション壁紙",
        ),
        4..=7 => lang.pick("어탁 캔버스 선택", "Angler's Print", "魚拓プリント"),
        _ => lang.pick("커스텀 재질 선택", "Display Slot", "装飾スロット"),
    };
    ui.label(RichText::new(title).strong().color(GLASS_TEXT));
    ui.add_space(4.0);

    let choices: Vec<MaterialChoiceEntry> = data
        .catalog
        .map(|c| c.material_choices_for_vase(vase_kind).to_vec())
        .unwrap_or_default();

    let empty_lbl = lang.pick("비어 있음", "Empty", "なし");
    let current_name = if obj.material_item_key == 0 {
        empty_lbl.to_owned()
    } else {
        choices
            .iter()
            .find(|m| m.vase_flower_row_id == obj.material_item_key)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| {
                lang.pick("알 수 없는 재질", "Unknown Material", "不明なアイテム")
                    .to_owned()
            })
    };

    let panel_px = super::panel_font_size_px(state.font_size_px);
    let btn_h = (panel_px + 8.0).round().max(20.0);
    let row_h = (panel_px + 10.0).round().max(22.0);
    let icon_side = (row_h - 4.0).clamp(18.0, 24.0);

    let popup_id = ui.make_persistent_id("mp_insp_material_popup");
    let resp = dropdown_box_button(
        ui,
        &current_name,
        Vec2::new(ui.available_width(), btn_h),
        title,
    );
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    let mut next_key = None;
    egui::popup_below_widget(
        ui,
        popup_id,
        &resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(240.0);
            draw_recessed_text_edit(
                ui,
                &mut state.inspector.material_search,
                230.0,
                lang.pick("이름 · 초성 검색...", "Search...", "検索..."),
            );
            ui.add_space(4.0);
            if ui
                .selectable_label(obj.material_item_key == 0, empty_lbl)
                .clicked()
            {
                next_key = Some(0);
                ui.memory_mut(|m| m.close_popup());
                return;
            }
            let q = fold_text(&state.inspector.material_search);
            let filtered: Vec<&MaterialChoiceEntry> = choices
                .iter()
                .filter(|m| {
                    let id_str = m.vase_flower_row_id.to_string();
                    matches_folded_query(&m.name_folded, &m.alias_folded, &m.chosung, &id_str, &q)
                })
                .collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                egui::ScrollArea::vertical()
                    .id_salt("mp_insp_material_scroll")
                    .max_height(240.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        for choice in &filtered[range] {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), row_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().interact_size.y = (row_h - 4.0).max(18.0);
                                    draw_icon_tile(
                                        ui,
                                        data.icon_atlas,
                                        data.icon_atlas_texture_id,
                                        data.frame_index,
                                        choice.icon_id,
                                        Vec2::splat(icon_side),
                                    );
                                    if ui
                                        .selectable_label(
                                            obj.material_item_key == choice.vase_flower_row_id,
                                            &choice.name,
                                        )
                                        .clicked()
                                    {
                                        next_key = Some(choice.vase_flower_row_id);
                                        ui.memory_mut(|m| m.close_popup());
                                    }
                                },
                            );
                        }
                    });
            });
        },
    );

    if let Some(key) = next_key
        && key != obj.material_item_key
    {
        commands.push(EditorUiCommand::SetObjectCustomData {
            id: obj.id,
            material_item_key: key,
            sgb_state: obj.sgb_state,
            object_data: Box::new(obj.object_data.clone()),
        });
    }
}

fn draw_aquarium_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    tier: u8,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let aq_title = match lang {
        UiLanguage::Ko => format!("수족관 설정 (G{tier})"),
        UiLanguage::En => format!("Aquarium Settings (G{tier})"),
        UiLanguage::Ja => format!("アクアリウム設定 (G{tier})"),
    };
    ui.label(RichText::new(aq_title).strong().color(GLASS_TEXT));
    ui.add_space(6.0);

    let mut aq = obj.object_data.aquarium.clone().unwrap_or_default();
    let mut changed = false;

    if let Some(cat) = data.catalog {
        ui.scope(|ui| {
            apply_raised_widget_visuals(ui);
            ui.spacing_mut().item_spacing.y = 4.0;
            changed |= draw_aquarium_trim_combo(ui, &mut aq.trim_item_id, cat, lang);
            changed |= draw_aquarium_water_combo(ui, &mut aq.water_param, cat, lang);
        });
        ui.add_space(6.0);
        for slot in 0..4usize {
            changed |= draw_aquarium_fish_slot(
                ui,
                slot,
                tier,
                aq.water_param as u8,
                &mut aq.fish_item_ids[slot],
                state,
                data,
            );
        }
    } else {
        ui.colored_label(
            GLASS_MUTED,
            lang.pick(
                "카탈로그 로딩 중...",
                "Loading catalog...",
                "カタログ読込中...",
            ),
        );
    }

    if changed {
        let mut next_data = obj.object_data.clone();
        let is_empty = aq.trim_item_id == 0
            && aq.water_param == 0
            && aq.fish_item_ids.iter().all(|&id| id == 0);
        next_data.aquarium = (!is_empty).then_some(aq);
        commands.push(EditorUiCommand::SetObjectCustomData {
            id: obj.id,
            material_item_key: obj.material_item_key,
            sgb_state: obj.sgb_state,
            object_data: Box::new(next_data),
        });
    }
}

fn draw_aquarium_trim_combo(
    ui: &mut egui::Ui,
    trim_item_id: &mut u32,
    catalog: &HousingCatalog,
    lang: UiLanguage,
) -> bool {
    let default_lbl = lang.pick("기본 배경 (없음)", "Default (None)", "標準 (なし)");
    let selected_name = if *trim_item_id == 0 {
        default_lbl.to_owned()
    } else {
        catalog
            .aquarium_trims
            .iter()
            .find(|t| t.item_id == *trim_item_id || u32::from(t.trim_id) == *trim_item_id)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| {
                lang.pick("알 수 없는 배경", "Unknown Trim", "不明な装飾")
                    .to_owned()
            })
    };
    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.1).round().clamp(36.0, 58.0),
        (font_sz + 7.0).round().clamp(19.0, 26.0),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        draw_fixed_label(
            ui,
            label_size,
            lang.pick("배경", "Trim", "背景"),
            GLASS_MUTED,
        );
        let combo_w = (ui.available_width() - 4.0).max(60.0);
        egui::ComboBox::from_id_salt("mp_aq_trim")
            .width(combo_w)
            .truncate()
            .selected_text(selected_name)
            .show_ui(ui, |ui| {
                if ui.selectable_value(trim_item_id, 0, default_lbl).changed() {
                    changed = true;
                }
                for trim in &catalog.aquarium_trims {
                    if ui
                        .selectable_value(trim_item_id, trim.item_id, &trim.name)
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
    });
    changed
}

fn draw_aquarium_water_combo(
    ui: &mut egui::Ui,
    water_param: &mut u16,
    catalog: &HousingCatalog,
    lang: UiLanguage,
) -> bool {
    let auto_lbl = lang.pick("자동 (물고기 기준)", "Auto (By Fish)", "自動 (魚種基準)");
    let selected_name = if *water_param == 0 {
        auto_lbl.to_owned()
    } else {
        catalog
            .aquarium_waters
            .iter()
            .find(|(id, _)| u16::from(*id) == *water_param)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| {
                lang.pick("알 수 없는 수질", "Unknown Water", "不明な水質")
                    .to_owned()
            })
    };
    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.1).round().clamp(36.0, 58.0),
        (font_sz + 7.0).round().clamp(19.0, 26.0),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        draw_fixed_label(
            ui,
            label_size,
            lang.pick("수질", "Water", "水質"),
            GLASS_MUTED,
        );
        let combo_w = (ui.available_width() - 4.0).max(60.0);
        egui::ComboBox::from_id_salt("mp_aq_water")
            .width(combo_w)
            .truncate()
            .selected_text(selected_name)
            .show_ui(ui, |ui| {
                if ui.selectable_value(water_param, 0, auto_lbl).changed() {
                    changed = true;
                }
                for (id, name) in &catalog.aquarium_waters {
                    if ui
                        .selectable_value(water_param, u16::from(*id), name)
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
    });
    changed
}

fn draw_aquarium_fish_slot(
    ui: &mut egui::Ui,
    slot: usize,
    tier: u8,
    water_kind: u8,
    fish_item_id: &mut u32,
    state: &mut EditorUiState,
    data: &mut EditorUiContext<'_>,
) -> bool {
    let lang = state.ui_lang;
    let slot_prefix = lang.pick("슬롯", "Slot", "スロット");
    let empty_lbl = lang.pick("비어 있음", "Empty", "空");
    let unknown_fish = lang.pick("알 수 없는 물고기", "Unknown Fish", "不明な魚");
    let current_name = if *fish_item_id == 0 {
        format!("{slot_prefix} {}: {empty_lbl}", slot + 1)
    } else {
        data.catalog
            .and_then(|c| {
                c.aquarium_fish
                    .iter()
                    .find(|f| f.item_id == *fish_item_id || f.fish_id == *fish_item_id)
            })
            .map(|f| format!("{slot_prefix} {}: {}", slot + 1, f.name))
            .unwrap_or_else(|| format!("{slot_prefix} {}: {unknown_fish}", slot + 1))
    };

    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let btn_h = (font_sz + 7.0).round().max(19.0);
    let row_h = (font_sz + 10.0).round().max(22.0);
    let icon_side = (row_h - 4.0).clamp(18.0, 24.0);

    let popup_id = ui.make_persistent_id(("mp_aq_fish", slot));
    let mut changed = false;
    let btn_resp = ui
        .horizontal(|ui| {
            let clear_reserve = if *fish_item_id != 0 { btn_h + 6.0 } else { 0.0 };
            let btn_w = (ui.available_width() - clear_reserve).max(48.0);
            let resp = dropdown_box_button(
                ui,
                &current_name,
                Vec2::new(btn_w, btn_h),
                lang.pick("물고기 선택", "Select fish", "魚を選択"),
            );
            if *fish_item_id != 0
                && frameless_icon_button(
                    ui,
                    IconKind::Close,
                    Vec2::splat(btn_h),
                    GLASS_MUTED,
                    true,
                    lang.pick("슬롯 비우기", "Clear slot", "スロットを空にする"),
                )
                .clicked()
            {
                *fish_item_id = 0;
                changed = true;
            }
            resp
        })
        .inner;

    let search = &mut state.inspector.fish_search;
    if btn_resp.clicked() {
        search.clear();
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &btn_resp,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(236.0);
            draw_recessed_text_edit(
                ui,
                search,
                226.0,
                lang.pick("물고기 검색...", "Search fish...", "魚を検索..."),
            );
            ui.add_space(4.0);
            let Some(cat) = data.catalog else {
                return;
            };
            let q = fold_text(search);
            let list: Vec<&AquariumFishCatalogEntry> = cat
                .aquarium_fish
                .iter()
                .filter(|f| f.size <= tier.max(1))
                .filter(|f| water_kind == 0 || f.water_kind == water_kind)
                .filter(|f| {
                    let id_str = f.item_id.to_string();
                    matches_folded_query(&f.name_folded, &f.alias_folded, &f.chosung, &id_str, &q)
                })
                .collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                egui::ScrollArea::vertical()
                    .id_salt(("mp_aq_fish_scroll", slot))
                    .max_height(220.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, list.len(), |ui, range| {
                        for fish in &list[range] {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), row_h),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().interact_size.y = (row_h - 4.0).max(18.0);
                                    draw_icon_tile(
                                        ui,
                                        data.icon_atlas,
                                        data.icon_atlas_texture_id,
                                        data.frame_index,
                                        fish.icon_id,
                                        Vec2::splat(icon_side),
                                    );
                                    if ui
                                        .selectable_label(
                                            *fish_item_id == fish.item_id,
                                            format!("{} (S{})", fish.name, fish.size),
                                        )
                                        .clicked()
                                    {
                                        *fish_item_id = fish.item_id;
                                        changed = true;
                                        ui.memory_mut(|m| m.close_popup());
                                    }
                                },
                            );
                        }
                    });
            });
        },
    );
    changed
}

fn draw_multi_inspector(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let scope = data.session.active_scope();
    let count = data.session.selection.len();
    let (editable_ids, locked_count) = data
        .session
        .selection
        .partition_editable(&data.session.document, scope);

    draw_multi_header_card(
        ui,
        count,
        locked_count,
        !editable_ids.is_empty(),
        state,
        commands,
    );
    ui.add_space(4.0);
    draw_multi_relative_transform_card(ui, &editable_ids, scope, state, data, commands);
    ui.add_space(4.0);
    draw_multi_align_distribute_mirror_card(ui, editable_ids.len(), state, commands);
    ui.add_space(4.0);
    draw_multi_batch_dye_card(ui, !editable_ids.is_empty(), state, data, commands);
}

fn draw_multi_header_card(
    ui: &mut egui::Ui,
    count: usize,
    locked_count: usize,
    has_editable: bool,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let font_size_px = super::panel_font_size_px(state.font_size_px);
    let lang = state.ui_lang;
    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let sel_title = match lang {
            UiLanguage::Ko => format!("{count}개 가구 선택됨"),
            UiLanguage::En => format!("{count} items selected"),
            UiLanguage::Ja => format!("{count}個の家具を選択中"),
        };
        ui.label(RichText::new(sel_title).strong().color(GLASS_ACCENT));
        if locked_count > 0 {
            let locked_note = match lang {
                UiLanguage::Ko => format!("잠금된 {locked_count}개 항목은 변형에서 제외됩니다."),
                UiLanguage::En => format!("{locked_count} locked item(s) excluded from edits."),
                UiLanguage::Ja => format!("固定中の{locked_count}件は編集から除外されます。"),
            };
            ui.label(RichText::new(locked_note).small().color(GLASS_AMBER));
        }
        ui.add_space(5.0);

        let avail_w = ui.available_width();
        let btn_h = (font_size_px + 7.0).round().clamp(19.0, 26.0);
        let half_w = ((avail_w - STEPPER_GAP) * 0.5).floor().max(32.0);
        let half_rem = (avail_w - STEPPER_GAP - half_w).max(32.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = STEPPER_GAP;
            if draw_raised_button(
                ui,
                Vec2::new(half_w, btn_h),
                RaisedButton::normal(lang.pick("그룹화", "Group", "グループ化"))
                    .with_small_text(true)
                    .with_tooltip(lang.pick(
                        "선택 가구 그룹화 (Ctrl+G)",
                        "Group selected items (Ctrl+G)",
                        "選択家具をグループ化 (Ctrl+G)",
                    )),
            )
            .clicked()
            {
                let grp_prefix = lang.pick("그룹", "Group", "グループ");
                commands.push(EditorUiCommand::GroupSelected {
                    name: format!("{grp_prefix} ({count})"),
                });
            }
            if draw_raised_button(
                ui,
                Vec2::new(half_rem, btn_h),
                RaisedButton::normal(lang.pick("그룹 해제", "Ungroup", "解除"))
                    .with_small_text(true)
                    .with_tooltip(lang.pick(
                        "선택 가구의 그룹 해제",
                        "Ungroup selected items",
                        "選択家具のグループ解除",
                    )),
            )
            .clicked()
            {
                commands.push(EditorUiCommand::UngroupSelected);
            }
        });

        ui.add_space(4.0);
        let third_w = ((avail_w - STEPPER_GAP * 2.0) / 3.0).floor().max(24.0);
        let third_rem = (avail_w - STEPPER_GAP * 2.0 - third_w * 2.0).max(24.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = STEPPER_GAP;
            if draw_raised_button(
                ui,
                Vec2::new(third_w, btn_h),
                RaisedButton::normal(lang.pick("포커스", "Focus", "焦点"))
                    .with_small_text(true)
                    .with_tooltip(lang.pick(
                        "선택 가구로 카메라 이동 (F)",
                        "Frame selection (F)",
                        "選択家具へカメラ移動 (F)",
                    )),
            )
            .clicked()
            {
                commands.push(EditorUiCommand::FocusSelected);
            }
            if draw_raised_button(
                ui,
                Vec2::new(third_w, btn_h),
                RaisedButton::normal(lang.pick("복제", "Dup", "複製"))
                    .with_small_text(true)
                    .with_tooltip(lang.pick(
                        "선택 가구 복제 (Ctrl+D)",
                        "Duplicate selection (Ctrl+D)",
                        "選択家具を複製 (Ctrl+D)",
                    )),
            )
            .clicked()
            {
                commands.push(EditorUiCommand::DuplicateSelected);
            }
            if draw_raised_button(
                ui,
                Vec2::new(third_rem, btn_h),
                RaisedButton::normal(lang.pick("삭제", "Del", "削除"))
                    .with_text_color(GLASS_DANGER)
                    .with_tone(ButtonTone::Danger)
                    .with_enabled(has_editable)
                    .with_small_text(true)
                    .with_tooltip(lang.pick(
                        "선택 가구 삭제 (Del)",
                        "Delete selection (Del)",
                        "選択家具を削除 (Del)",
                    )),
            )
            .clicked()
            {
                commands.push(EditorUiCommand::DeleteSelected);
            }
        });

        ui.add_space(4.0);
        if draw_raised_button(
            ui,
            Vec2::new(avail_w, btn_h),
            RaisedButton::normal(lang.pick("디자인 저장", "Save Design", "デザイン保存"))
                .with_icon(IconKind::Designs, GLASS_ACCENT)
                .with_tone(ButtonTone::Selected)
                .with_small_text(true)
                .with_tooltip(lang.pick(
                    "선택한 조합 가구를 커스텀 디자인으로 저장",
                    "Save selected combination as a custom design",
                    "選択した家具の組み合わせをカスタムデザインとして保存",
                )),
        )
        .clicked()
        {
            state.open_save_design_prompt();
        }
    });
}

fn draw_multi_pivot_toggle(
    ui: &mut egui::Ui,
    pivot: &mut RotationPivot,
    font_size_px: f32,
    lang: UiLanguage,
) {
    let avail_w = ui.available_width();
    let pivot_h = (font_size_px + 6.0).round().clamp(18.0, 24.0);
    let half_w = ((avail_w - STEPPER_GAP) * 0.5).floor().max(32.0);
    let half_rem = (avail_w - STEPPER_GAP - half_w).max(32.0);
    let center_sel = *pivot == RotationPivot::SelectionCenter;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = STEPPER_GAP;
        if draw_raised_button(
            ui,
            Vec2::new(half_w, pivot_h),
            RaisedButton::normal(lang.pick("선택 중심", "Center Pivot", "選択中心"))
                .with_tone(if center_sel {
                    ButtonTone::Selected
                } else {
                    ButtonTone::Normal
                })
                .with_small_text(true)
                .with_tooltip(lang.pick(
                    "선택 중심을 회전 기준점으로 사용",
                    "Rotate around selection center",
                    "選択範囲の中心を回転軸に使用",
                )),
        )
        .clicked()
        {
            *pivot = RotationPivot::SelectionCenter;
        }
        if draw_raised_button(
            ui,
            Vec2::new(half_rem, pivot_h),
            RaisedButton::normal(lang.pick("각 가구 기준", "Individual", "各家具原点"))
                .with_tone(if !center_sel {
                    ButtonTone::Selected
                } else {
                    ButtonTone::Normal
                })
                .with_small_text(true)
                .with_tooltip(lang.pick(
                    "각 가구 자체 원점을 회전 기준점으로 사용",
                    "Rotate each item around its own origin",
                    "各家具の原点を回転軸に使用",
                )),
        )
        .clicked()
        {
            *pivot = RotationPivot::IndividualOrigins;
        }
    });
}

fn draw_multi_relative_transform_card(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(lang.pick(
                "상대 이동 · 회전 (Δ)",
                "Relative Transform (Δ)",
                "相対移動・回転 (Δ)",
            ))
            .strong()
            .color(GLASS_TEXT),
        );
        ui.add_space(5.0);

        let panel_px = super::panel_font_size_px(state.font_size_px);
        draw_multi_pivot_toggle(ui, &mut state.inspector.batch_pivot, panel_px, lang);
        ui.add_space(5.0);

        let table_spec = TransformTableSpec {
            axis_labels: ["ΔX", "ΔY", "ΔZ"],
            rot_label: lang.pick("Δ회전", "ΔYaw", "Δ回転"),
            label_w: (panel_px * 2.75).round().clamp(34.0, 48.0),
            rot_pivot: state.inspector.batch_pivot,
            font_size_px: panel_px,
            lang,
        };

        ui.add_enabled_ui(!editable_ids.is_empty(), |ui| {
            let mut delta_pos = state
                .inspector
                .active_multi_drag
                .as_ref()
                .map(|d| d.delta_pos)
                .unwrap_or([0.0; 3]);
            let mut delta_yaw = state
                .inspector
                .active_multi_drag
                .as_ref()
                .map(|d| d.delta_yaw_deg)
                .unwrap_or(0.0);

            let flags = draw_transform_stepper_table(
                ui,
                &table_spec,
                &mut delta_pos,
                &mut delta_yaw,
                data,
                commands,
            );
            emit_multi_transform_gesture(
                MultiGestureInput {
                    editable_ids,
                    scope,
                    delta_pos,
                    delta_yaw,
                    started: flags.started,
                    changed: flags.changed,
                    stopped: flags.stopped,
                },
                state,
                data,
                commands,
            );
        });
    });
}

struct MultiGestureInput<'a> {
    editable_ids: &'a [ObjectId],
    scope: ZoneScope,
    delta_pos: [f32; 3],
    delta_yaw: f32,
    started: bool,
    changed: bool,
    stopped: bool,
}

fn compute_multi_preview(drag: &ActiveMultiDrag) -> Vec<(ObjectId, Transform3D)> {
    let delta_rad = drag.delta_yaw_deg.to_radians();
    let (sin_d, cos_d) = delta_rad.sin_cos();
    let pivot_xz = if drag.pivot == RotationPivot::SelectionCenter && !drag.initial.is_empty() {
        let mut sx = 0.0f32;
        let mut sz = 0.0f32;
        for (_, tf) in &drag.initial {
            sx += tf.pos[0];
            sz += tf.pos[2];
        }
        let n = drag.initial.len() as f32;
        Some([sx / n, sz / n])
    } else {
        None
    };

    let d = glam::Vec3::from_array(drag.delta_pos);
    drag.initial
        .iter()
        .map(|&(id, orig)| {
            let mut next = orig;
            let yaw_for_space = match drag.space {
                CoordSpace::World => 0.0,
                CoordSpace::Local => orig.rotation_rad,
            };
            let rot = glam::Quat::from_rotation_y(yaw_for_space);
            let shifted = glam::Vec3::from_array(orig.pos) + rot * d;
            next.pos = shifted.to_array();
            if delta_rad.abs() > 1e-6 {
                next.rotation_rad = normalize_yaw(orig.rotation_rad + delta_rad);
                if let Some([px, pz]) = pivot_xz {
                    let dx = next.pos[0] - px;
                    let dz = next.pos[2] - pz;
                    next.pos[0] = px + dx * cos_d + dz * sin_d;
                    next.pos[2] = pz - dx * sin_d + dz * cos_d;
                }
            }
            (id, next)
        })
        .collect()
}

fn emit_multi_transform_gesture(
    input: MultiGestureInput<'_>,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    if input.started {
        let initial: Vec<(ObjectId, Transform3D)> = data
            .session
            .document
            .scope_objects(input.scope)
            .iter()
            .filter(|o| input.editable_ids.contains(&o.id))
            .map(|o| (o.id, o.transform))
            .collect();
        state.inspector.active_multi_drag = Some(ActiveMultiDrag {
            initial,
            pivot: state.inspector.batch_pivot,
            space: data.coord_space,
            delta_pos: [0.0; 3],
            delta_yaw_deg: 0.0,
        });
        commands.push(EditorUiCommand::BeginTransformGesture {
            label: "Transform selection".to_owned(),
        });
    }
    if input.changed {
        if let Some(drag) = state.inspector.active_multi_drag.as_mut() {
            drag.delta_pos = input.delta_pos;
            drag.delta_yaw_deg = input.delta_yaw;
            let entries = compute_multi_preview(drag);
            commands.push(EditorUiCommand::PreviewTransformGesture { entries });
        } else {
            if input.delta_pos.iter().any(|&v| v.abs() > 1e-6) {
                commands.push(EditorUiCommand::TranslateSelected {
                    delta: input.delta_pos,
                    space: data.coord_space,
                    merge: false,
                });
            }
            if input.delta_yaw.abs() > 1e-4 {
                commands.push(EditorUiCommand::RotateSelected {
                    delta_rad: input.delta_yaw.to_radians(),
                    pivot: state.inspector.batch_pivot,
                });
            }
        }
    }
    if input.stopped && state.inspector.active_multi_drag.take().is_some() {
        commands.push(EditorUiCommand::CommitTransformGesture);
    }
}

struct BatchGridMetrics {
    row_h: f32,
    label_w: f32,
    rest_w: f32,
    col3_w: f32,
    col3_rem: f32,
}

fn draw_multi_align_rows(
    ui: &mut egui::Ui,
    metrics: &BatchGridMetrics,
    editable_count: usize,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    let min_lbl = lang.pick("최소", "Min", "最小");
    let mid_lbl = lang.pick("중앙", "Mid", "中央");
    let max_lbl = lang.pick("최대", "Max", "最大");
    let min_tip = lang.pick("최소 위치로 정렬 (Min)", "Align to min", "最小位置に整列");
    let mid_tip = lang.pick(
        "중앙 위치로 정렬 (Center)",
        "Align to center",
        "中央位置に整列",
    );
    let max_tip = lang.pick("최대 위치로 정렬 (Max)", "Align to max", "最大位置に整列");
    ui.add_enabled_ui(editable_count >= 2, |ui| {
        for (lbl, color, axis) in [
            (
                lang.pick("정렬 X", "Align X", "整列 X"),
                AXIS_X_COLOR,
                Axis::X,
            ),
            (
                lang.pick("정렬 Y", "Align Y", "整列 Y"),
                AXIS_Y_COLOR,
                Axis::Y,
            ),
            (
                lang.pick("정렬 Z", "Align Z", "整列 Z"),
                AXIS_Z_COLOR,
                Axis::Z,
            ),
        ] {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = STEPPER_GAP;
                draw_fixed_label(ui, Vec2::new(metrics.label_w, metrics.row_h), lbl, color);
                for (text, tip, mode, w) in [
                    (min_lbl, min_tip, AlignMode::Min, metrics.col3_w),
                    (mid_lbl, mid_tip, AlignMode::Center, metrics.col3_w),
                    (max_lbl, max_tip, AlignMode::Max, metrics.col3_rem),
                ] {
                    if draw_raised_button(
                        ui,
                        Vec2::new(w, metrics.row_h),
                        RaisedButton::normal(text)
                            .with_small_text(true)
                            .with_tooltip(tip),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::AlignSelected { axis, mode });
                    }
                }
            });
        }
    });
}

fn draw_multi_align_distribute_mirror_card(
    ui: &mut egui::Ui,
    editable_count: usize,
    state: &mut EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(lang.pick(
                "정렬 · 균등 분배 · 대칭",
                "Align, Distribute & Mirror",
                "整列・均等配置・反転",
            ))
            .strong()
            .color(GLASS_TEXT),
        );
        ui.add_space(6.0);

        let avail_w = ui.available_width();
        let panel_px = super::panel_font_size_px(state.font_size_px);
        let row_h = (panel_px + 7.0).round().clamp(19.0, 26.0);
        let label_w = (panel_px * 3.8).round().clamp(46.0, 68.0);
        let rest_w = (avail_w - label_w - STEPPER_GAP).max(80.0);
        let col3_w = ((rest_w - STEPPER_GAP * 2.0) / 3.0).floor().max(24.0);
        let col3_rem = (rest_w - STEPPER_GAP * 2.0 - col3_w * 2.0).max(24.0);
        let metrics = BatchGridMetrics {
            row_h,
            label_w,
            rest_w,
            col3_w,
            col3_rem,
        };

        ui.spacing_mut().item_spacing.y = 4.0;
        draw_multi_align_rows(ui, &metrics, editable_count, lang, commands);

        ui.add_space(4.0);
        ui.add_enabled_ui(editable_count >= 3, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = STEPPER_GAP;
                draw_fixed_label(
                    ui,
                    Vec2::new(metrics.label_w, metrics.row_h),
                    lang.pick("균등 분배", "Space", "均等配置"),
                    GLASS_MUTED,
                );
                let dist_tip = lang.pick(
                    "선택 가구를 축 방향으로 균등 배치",
                    "Distribute evenly along axis",
                    "選択家具を軸方向に均等配置",
                );
                for (lbl, color, axis, w) in [
                    ("X", AXIS_X_COLOR, Axis::X, metrics.col3_w),
                    ("Y", AXIS_Y_COLOR, Axis::Y, metrics.col3_w),
                    ("Z", AXIS_Z_COLOR, Axis::Z, metrics.col3_rem),
                ] {
                    if draw_raised_button(
                        ui,
                        Vec2::new(w, metrics.row_h),
                        RaisedButton::normal(lbl)
                            .with_text_color(color)
                            .with_small_text(true)
                            .with_tooltip(dist_tip),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::DistributeSelected { axis });
                    }
                }
            });
        });

        ui.add_space(4.0);
        let col2_w = ((metrics.rest_w - STEPPER_GAP) * 0.5).floor().max(36.0);
        let col2_rem = (metrics.rest_w - STEPPER_GAP - col2_w).max(36.0);
        ui.add_enabled_ui(editable_count >= 1, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = STEPPER_GAP;
                draw_fixed_label(
                    ui,
                    Vec2::new(metrics.label_w, metrics.row_h),
                    lang.pick("대칭", "Mirror", "反転"),
                    GLASS_MUTED,
                );
                for (lbl, tip, axis, w) in [
                    (
                        lang.pick("좌우 (X)", "Flip X", "左右 (X)"),
                        lang.pick(
                            "X축 기준 좌우 대칭 반전",
                            "Mirror across X axis",
                            "X軸基準で左右反転",
                        ),
                        Axis::X,
                        col2_w,
                    ),
                    (
                        lang.pick("앞뒤 (Z)", "Flip Z", "前後 (Z)"),
                        lang.pick(
                            "Z축 기준 앞뒤 대칭 반전",
                            "Mirror across Z axis",
                            "Z軸基準で前後反転",
                        ),
                        Axis::Z,
                        col2_rem,
                    ),
                ] {
                    if draw_raised_button(
                        ui,
                        Vec2::new(w, metrics.row_h),
                        RaisedButton::normal(lbl)
                            .with_small_text(true)
                            .with_tooltip(tip),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::MirrorSelected {
                            axis,
                            mirror_rotation: state.inspector.batch_mirror_rotation,
                        });
                    }
                }
            });
        });

        ui.add_space(2.0);
        ui.checkbox(
            &mut state.inspector.batch_mirror_rotation,
            lang.pick("회전 반전", "Mirror Rotation", "回転も反転"),
        );
    });
}

fn draw_multi_batch_dye_card(
    ui: &mut egui::Ui,
    can_edit: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new(lang.pick("일괄 염색", "Batch Dye", "一括染色"))
                .strong()
                .color(GLASS_TEXT),
        );
        ui.add_space(4.0);
        ui.add_enabled_ui(can_edit, |ui| {
            let dye_env = DyePickerEnv {
                catalog: data.catalog,
            };
            if let Some(stain) = draw_stain_swatch_popover(
                ui,
                "mp_insp_batch_dye",
                0,
                DyeSearchSlot::Inspector,
                state,
                &dye_env,
            ) {
                commands.push(EditorUiCommand::DyeSelected { stain });
            }
        });
    });
}
