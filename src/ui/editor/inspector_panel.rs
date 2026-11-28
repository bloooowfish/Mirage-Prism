use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, PopupCloseBehavior, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, TextStyle, Vec2,
};

use crate::catalog::HousingCatalog;
use crate::catalog::search::fold_text;
use crate::catalog::types::{
    AquariumFishCatalogEntry, FurnitureEntry, MaterialChoiceEntry, SpecialBehavior,
};
use crate::db::EmploymentNpcVariant;
use crate::editor::document::{PlacedObject, Transform3D, normalize_yaw};
use crate::editor::transforms::{AlignMode, Axis, CoordSpace, RotationPivot};
use crate::editor::validation::ValidationIssue;
use crate::i18n::{UiLanguage, placement_filter_label};
use crate::scene::ids::{ObjectId, ZoneScope};

use super::dye_picker::{DyePickerEnv, DyeSearchSlot, draw_stain_swatch_popover};
use super::icons::{
    IconKind, dropdown_box_button_with_lead, frameless_icon_button, paint_icon,
    paint_inline_icon_label,
};
use super::theme::{
    self, AXIS_X, AXIS_Y, AXIS_Z, ButtonTone, GLASS_ACCENT, GLASS_BTN_ACTIVE, GLASS_BTN_BG,
    GLASS_BTN_HOVER, GLASS_BTN_STROKE, GLASS_DANGER, GLASS_DANGER_BG, GLASS_DANGER_TEXT,
    GLASS_DANGER_TINT_HOVER, GLASS_DANGER_TINT_PRESSED, GLASS_DISABLED, GLASS_FILL_HOVER,
    GLASS_FILL_PRESSED, GLASS_FILL_SUBTLE, GLASS_MUTED, GLASS_TEXT, GLASS_TEXT_DIM,
    GLASS_WARN_TEXT, Thumb, radius, sp,
};
use super::validation_text::{format_validation_issue, issue_prefix};
use super::{
    ActiveMultiDrag, ActiveSingleDrag, EditorUiCommand, EditorUiContext, EditorUiState,
    draw_icon_tile, matches_folded_query, paint_icon_tile, paint_none_tile,
};

fn apply_combo_button_visuals(ui: &mut egui::Ui) {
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

fn text_style_font(ui: &egui::Ui, style: TextStyle) -> FontId {
    ui.style()
        .text_styles
        .get(&style)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(super::DEFAULT_FONT_SIZE_PX))
}

fn attach_tip(resp: Response, enabled: bool, tip: &str) -> Response {
    if tip.is_empty() {
        resp
    } else if enabled {
        resp.on_hover_text(tip)
    } else {
        resp.on_disabled_hover_text(tip)
    }
}

fn paint_focus_ring(painter: &egui::Painter, rect: Rect, cr: CornerRadius, resp: &Response) {
    if resp.has_focus() {
        painter.rect_stroke(
            rect,
            cr,
            Stroke::new(1.5, GLASS_ACCENT),
            StrokeKind::Outside,
        );
    }
}

fn draw_recessed_text_edit(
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

fn draw_fixed_label(ui: &mut egui::Ui, size: Vec2, text: &str, color: Color32) {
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

fn draw_axis_prefixed_label(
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

fn draw_trash_count_button(ui: &mut egui::Ui, count: usize, enabled: bool, tip: &str) -> Response {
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

fn draw_axis_toned_button(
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

struct TransformTableSpec<'a> {
    grid_id: &'a str,
    is_relative: bool,
    rot_pivot: RotationPivot,
    lang: UiLanguage,
}

#[derive(Default)]
struct TransformDragFlags {
    started: bool,
    stopped: bool,
    changed: bool,
}

impl TransformDragFlags {
    fn record(&mut self, resp: &Response) {
        self.started |= resp.drag_started();
        self.stopped |= resp.drag_stopped();
        self.changed |= resp.changed();
    }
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
    let ctrl_h = theme::control_h(ui);
    let label_w = 14.0f32;
    let step_w = ctrl_h;
    let drag_w = (avail_w - label_w - step_w * 2.0 - sp::S * 3.0).max(52.0);

    let step = data.snap.grid_step.unwrap_or(0.1);
    let ang = data.snap.angle_step_deg.unwrap_or(15.0);
    let step_str = format_step(step);
    let ang_str = format_step(ang);
    let move_word = lang.pick("이동", "Move", "移動");
    let rot_word = lang.pick("회전", "Rotate", "回転");
    let minus_step_tip = format!("-{step_str} m {move_word}");
    let plus_step_tip = format!("+{step_str} m {move_word}");
    let minus_ang_tip = format!("-{ang_str}° {rot_word}");
    let plus_ang_tip = format!("+{ang_str}° {rot_word}");
    let rot_tip = if spec.is_relative {
        lang.pick("상대 회전 (ΔYaw)", "Relative Yaw (Δ)", "相対回転 (ΔYaw)")
    } else {
        lang.pick("회전 (Yaw)", "Rotation (Yaw)", "回転 (Yaw)")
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
                    commands.push(EditorUiCommand::TranslateSelected {
                        delta,
                        space: step_space,
                        merge: true,
                    });
                }
                let resp = ui.add_sized(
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
                    commands.push(EditorUiCommand::TranslateSelected {
                        delta,
                        space: step_space,
                        merge: true,
                    });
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
                commands.push(EditorUiCommand::RotateSelected {
                    delta_rad: (-ang).to_radians(),
                    pivot: spec.rot_pivot,
                });
            }
            let rot_resp = ui.add_sized(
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
                commands.push(EditorUiCommand::RotateSelected {
                    delta_rad: ang.to_radians(),
                    pivot: spec.rot_pivot,
                });
            }
            ui.end_row();
        });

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
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.strong(lang.pick("인스펙터", "Inspector", "インスペクタ"));
        },
        |ui| {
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
            let exp_tone = if state.inspector_expanded {
                ButtonTone::Primary
            } else {
                ButtonTone::Ghost
            };
            if theme::icon_btn(ui, exp_icon, exp_tone, true, exp_tip).clicked() {
                state.inspector_expanded = !state.inspector_expanded;
            }
            let (pin_icon, pin_tone, pin_tip) = if state.inspector_pinned {
                (
                    IconKind::PinActive,
                    ButtonTone::Primary,
                    lang.pick(
                        "고정됨 · 선택 해제 시에도 인스펙터 패널 유지",
                        "Pinned · Keep Inspector open when nothing is selected",
                        "ピン留め中 · 選択解除時もインスペクタを表示",
                    ),
                )
            } else {
                (
                    IconKind::Pin,
                    ButtonTone::Ghost,
                    lang.pick(
                        "고정 · 선택 해제 시에도 인스펙터 패널 유지",
                        "Pin · Keep Inspector open when nothing is selected",
                        "ピン留め · 選択解除時もインスペクタを表示",
                    ),
                )
            };
            if theme::icon_btn(ui, pin_icon, pin_tone, true, pin_tip).clicked() {
                state.inspector_pinned = !state.inspector_pinned;
            }
        },
    );
    theme::hairline(ui);

    let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if esc_pressed
        && (state.inspector.active_single_drag.take().is_some()
            || state.inspector.active_multi_drag.take().is_some())
    {
        commands.push(EditorUiCommand::CancelTransformGesture);
    }

    let session = data.session;
    let sel_len = session.selection.len();
    if sel_len == 0 {
        state.inspector.active_single_drag = None;
        state.inspector.active_multi_drag = None;
        ui.add_space(sp::M);
        ui.colored_label(
            GLASS_MUTED,
            lang.pick(
                "선택된 가구가 없습니다.",
                "No item selected.",
                "選択中の家具がありません。",
            ),
        );
        ui.small(lang.pick(
            "화면에서 가구를 클릭하거나 배치 목록에서 선택하세요.",
            "Click an item on screen or select one in the Outliner.",
            "画面で家具をクリックするか、配置リストから選択してください。",
        ));
        return;
    }

    let used_h = (ui.cursor().top() - start_y).max(0.0);
    let scroll_max_h = (max_content_h - used_h).max(80.0);
    theme::VScroll::new("mp_inspector_scroll")
        .max_height(scroll_max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if sel_len == 1 {
                state.inspector.active_multi_drag = None;
                let id = session.selection.ordered_ids()[0];
                let scope = session.active_scope();
                if let Some(obj) = session
                    .document
                    .scope_objects(scope)
                    .iter()
                    .find(|o| o.id == id)
                {
                    draw_single_inspector(ui, obj, scope, state, data, commands);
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
    let catalog = data.catalog;
    let entry = catalog.and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id));
    let is_locked = is_object_effectively_locked(obj, data, scope);

    draw_single_header_card(ui, obj, entry, is_locked, state, data, commands);
    if let Some(report) = data.validation {
        let issues = report.issues_for(obj.id);
        if !issues.is_empty() {
            ui.add_space(sp::S);
            draw_single_validation_card(ui, issues, scope, state.ui_lang, data);
        }
    }
    ui.add_space(sp::S);
    draw_single_transform_card(ui, obj, is_locked, state, data, commands);
    ui.add_space(sp::S);
    draw_single_stain_card(ui, obj, entry, is_locked, state, data, commands);
    ui.add_space(sp::S);
    draw_single_special_card(ui, obj, entry, is_locked, state, data, commands);
}

fn draw_single_validation_card(
    ui: &mut egui::Ui,
    issues: &[ValidationIssue],
    scope: ZoneScope,
    lang: UiLanguage,
    data: &EditorUiContext<'_>,
) {
    let fill = GLASS_DANGER_BG;
    let stroke = GLASS_DANGER.gamma_multiply(0.55);
    let title = lang.pick(
        "배치 규칙 위반",
        "Placement Rule Violation",
        "配置ルール違反",
    );
    let title_col = GLASS_DANGER;
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(sp::L as i8, sp::M as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
            ui.add(egui::Label::new(RichText::new(title).small().strong().color(title_col)).wrap());
            for issue in issues {
                let prefix = issue_prefix(issue.severity);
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
                            .color(GLASS_DANGER),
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
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::M;
            let icon_id = entry.map_or(0, |e| e.icon_id);
            draw_icon_tile(
                ui,
                data.icon_atlas,
                data.icon_atlas_texture_id,
                data.frame_index,
                icon_id,
                Vec2::splat(theme::thumb(Thumb::Card)),
            );
            let title = if !obj.label.trim().is_empty() {
                obj.label.as_str()
            } else {
                entry
                    .map(|e| e.name.as_str())
                    .unwrap_or_else(|| lang.pick("알 수 없는 가구", "Unknown Item", "不明な家具"))
            };
            let caption = if let Some(e) = entry {
                let cat = placement_filter_label(lang, Some(e.category));
                format!("#{} · {cat}", obj.catalog_id)
            } else if obj.catalog_id == 0 && obj.item_id != 0 {
                format!("Item #{}", obj.item_id)
            } else {
                format!("#{}", obj.catalog_id)
            };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(
                    egui::Label::new(RichText::new(title).strong().color(GLASS_TEXT)).truncate(),
                )
                .on_hover_text(title);
                ui.add(
                    egui::Label::new(RichText::new(caption).small().color(GLASS_MUTED)).truncate(),
                );
            });
        });

        ui.add_space(sp::S);
        draw_single_quick_action_strip(ui, obj, is_locked, state, commands);

        if entry.is_none() && data.catalog.is_some() {
            ui.add_space(sp::S);
            let missing_msg = lang.pick(
                "이 클라이언트에 없는 가구입니다. 프리셋 저장 시 원본 itemId와 배치가 유지됩니다.",
                "This item is missing in the active FFXIV client. Its original itemId and placement are preserved on save.",
                "現在のFFXIVクライアントに未収録の家具です。プリセット保存時に元のitemIdと配置は保持されます。",
            );
            ui.colored_label(GLASS_WARN_TEXT, RichText::new(missing_msg).small());
        }

        ui.add_space(sp::S);
        let save_lbl = lang.pick("디자인 저장", "Save Design", "デザイン保存");
        let save_tip = lang.pick(
            "현재 선택 가구를 조합 가구 디자인으로 저장",
            "Save selected furniture as a custom design",
            "選択した家具をカスタムデザインとして保存",
        );
        if theme::toned_button(ui, save_lbl, ButtonTone::Secondary, false, true)
            .on_hover_text(save_tip)
            .clicked()
        {
            state.open_save_design_prompt();
        }
    });
}

fn draw_single_quick_action_strip(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    state: &EditorUiState,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    let kb = &state.keybinds;
    let mut delete_clicked = false;
    egui::Sides::new().show(
        ui,
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::XS + 1.0;
                if theme::icon_btn(
                    ui,
                    IconKind::Focus,
                    ButtonTone::Ghost,
                    true,
                    &kb.hint_suffix(
                        crate::keybinds::ShortcutAction::FocusSelection,
                        lang.pick(
                            "선택 가구로 카메라 이동",
                            "Frame selected item",
                            "選択家具にフォーカス",
                        ),
                    ),
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::FocusObject(obj.id));
                }

                let (eye_icon, eye_tone, eye_tip) = if obj.hidden {
                    (
                        IconKind::EyeOff,
                        ButtonTone::Secondary,
                        lang.pick("숨김 해제", "Show", "表示する"),
                    )
                } else {
                    (
                        IconKind::Eye,
                        ButtonTone::Ghost,
                        lang.pick("숨김", "Hide", "非表示"),
                    )
                };
                if theme::icon_btn(ui, eye_icon, eye_tone, true, eye_tip).clicked() {
                    commands.push(EditorUiCommand::ToggleObjectHidden {
                        id: obj.id,
                        hidden: !obj.hidden,
                    });
                }

                let (lock_icon, lock_tone, lock_tip) = if obj.locked {
                    (
                        IconKind::Lock,
                        ButtonTone::Secondary,
                        lang.pick("잠금 해제", "Unlock", "固定解除"),
                    )
                } else {
                    (
                        IconKind::Unlock,
                        ButtonTone::Ghost,
                        lang.pick("잠금", "Lock", "固定"),
                    )
                };
                if theme::icon_btn(ui, lock_icon, lock_tone, true, lock_tip).clicked() {
                    commands.push(EditorUiCommand::ToggleObjectLocked {
                        id: obj.id,
                        locked: !obj.locked,
                    });
                }

                if theme::icon_btn(
                    ui,
                    IconKind::Duplicate,
                    ButtonTone::Ghost,
                    true,
                    &kb.hint_suffix(
                        crate::keybinds::ShortcutAction::DuplicateSelection,
                        lang.pick(
                            "선택 가구 복제",
                            "Duplicate selected item",
                            "選択家具を複製",
                        ),
                    ),
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::DuplicateSelected);
                }
            });
        },
        |ui| {
            delete_clicked = theme::icon_btn(
                ui,
                IconKind::Trash,
                ButtonTone::Danger,
                !is_locked,
                &kb.hint_suffix(
                    crate::keybinds::ShortcutAction::DeleteSelection,
                    lang.pick("선택 가구 삭제", "Delete selected item", "選択家具を削除"),
                ),
            )
            .clicked();
        },
    );
    if delete_clicked {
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
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick("위치 · 회전", "Position & Rotation", "位置・回転"),
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = sp::S;
                    if is_locked {
                        paint_inline_icon_label(
                            ui,
                            IconKind::Lock,
                            lang.pick("잠금", "Locked", "固定中"),
                            GLASS_TEXT_DIM,
                        );
                    }
                    if theme::icon_btn(
                        ui,
                        IconKind::DropToFloor,
                        ButtonTone::Ghost,
                        !is_locked,
                        lang.pick("바닥으로 내리기", "Drop to Floor", "床に接地"),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::DropSelectedToFloor);
                    }
                });
            },
        );
        ui.add_space(sp::XS + 1.0);

        let mut tf = state
            .inspector
            .active_single_drag
            .as_ref()
            .filter(|d| d.object_id == obj.id)
            .map(|d| d.working)
            .unwrap_or(obj.transform);

        let table_spec = TransformTableSpec {
            grid_id: "mp_insp_tf_single",
            is_relative: false,
            rot_pivot: RotationPivot::IndividualOrigins,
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
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, lang.pick("염색", "Dye", "染色"), |_| {});
        ui.add_space(sp::XS + 1.0);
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
    let has_vfx_card = entry.is_some_and(|e| e.has_vfx) || obj.vfx_disabled;
    if has_vfx_card {
        draw_single_vfx_card(ui, obj, is_locked, lang, commands);
        ui.add_space(sp::S);
    }
    let has_specific = matches!(
        special,
        SpecialBehavior::Aquarium { .. }
            | SpecialBehavior::MaterialSlot { .. }
            | SpecialBehavior::InteractiveSwitch
            | SpecialBehavior::NpcPermit { .. }
    );

    if has_specific {
        theme::section_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!is_locked, |ui| match special {
                SpecialBehavior::Aquarium { tier } => {
                    draw_aquarium_editor(ui, obj, tier, state, data, commands);
                }
                SpecialBehavior::MaterialSlot { vase_kind } => {
                    draw_material_slot_editor(ui, obj, vase_kind, state, data, commands);
                }
                SpecialBehavior::InteractiveSwitch => {
                    draw_interactive_switch_editor(ui, obj, lang, commands);
                }
                SpecialBehavior::NpcPermit { npc_list_id } => {
                    draw_npc_permit_editor(ui, obj, npc_list_id, state, data, commands);
                }
                _ => {}
            });
        });
        ui.add_space(sp::S);
    }

    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::CollapsingHeader::new(
            RichText::new(lang.pick("고급 상태 값", "Advanced State", "詳細ステート"))
                .small()
                .strong()
                .color(GLASS_MUTED),
        )
        .id_salt("mp_insp_adv_sgb")
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(sp::S);
            let ctrl_h = theme::control_h(ui);
            ui.add_enabled_ui(!is_locked, |ui| {
                theme::apply_recessed_input_visuals(ui);
                let mut sgb_state = obj.sgb_state;
                ui.horizontal(|ui| {
                    ui.colored_label(
                        GLASS_MUTED,
                        lang.pick("상태 번호", "State ID", "ステート番号"),
                    );
                    let drag_w = ui.available_width().max(56.0);
                    if ui
                        .add_sized(
                            Vec2::new(drag_w, ctrl_h),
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
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    theme::section_header(
        ui,
        None,
        lang.pick("상호작용 스위치", "Interactive Switch", "ギミックスイッチ"),
        |_| {},
    );
    ui.add_space(sp::XS + 1.0);
    let is_alt = obj.sgb_state > 0;
    let label = if is_alt {
        lang.pick("상태: 켜짐", "State: On", "状態: オン")
    } else {
        lang.pick("상태: 기본", "State: Default", "状態: 標準")
    };
    let tip = lang.pick(
        "클릭하여 상호작용 상태 전환",
        "Click to toggle interactive state",
        "クリックでギミック状態を切替",
    );
    if theme::toned_button(ui, label, ButtonTone::Secondary, is_alt, true)
        .on_hover_text(tip)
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

/// Builds a `SetObjectCustomData` command updating `npc_variant` when the requested `(race_id, gender)`
/// resolves to a concrete employment NPC entry different from the current selection.
pub(crate) fn build_npc_permit_custom_data_cmd(
    obj: &PlacedObject,
    catalog: &HousingCatalog,
    npc_list_id: u32,
    target_race_id: u8,
    target_gender: u8,
) -> Option<EditorUiCommand> {
    let resolved = catalog.resolve_permit_variant(
        npc_list_id,
        Some(EmploymentNpcVariant {
            race_id: target_race_id,
            gender: target_gender,
            enpc_base_id: 0,
        }),
    )?;
    let next_variant = EmploymentNpcVariant {
        race_id: resolved.race_id,
        gender: resolved.gender,
        enpc_base_id: resolved.enpc_base_id,
    };
    if obj.object_data.npc_variant == Some(next_variant) {
        return None;
    }
    let mut next_data = obj.object_data.clone();
    next_data.npc_variant = Some(next_variant);
    Some(EditorUiCommand::SetObjectCustomData {
        id: obj.id,
        material_item_key: obj.material_item_key,
        sgb_state: obj.sgb_state,
        object_data: Box::new(next_data),
    })
}

fn draw_npc_permit_editor(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    npc_list_id: u32,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    theme::section_header(
        ui,
        None,
        lang.pick("고용 NPC 외형", "Employment NPC", "雇用NPC外見"),
        |_| {},
    );
    ui.add_space(sp::XS + 1.0);

    let Some(cat) = data.catalog else {
        ui.colored_label(
            GLASS_MUTED,
            lang.pick(
                "카탈로그 로딩 중...",
                "Loading catalog...",
                "カタログ読込中...",
            ),
        );
        return;
    };
    let options = cat.employment_npc_options(npc_list_id);
    let Some(resolved) = cat.resolve_permit_variant(npc_list_id, obj.object_data.npc_variant)
    else {
        ui.colored_label(
            GLASS_MUTED,
            lang.pick(
                "선택 가능한 외형이 없습니다.",
                "No appearance variants available.",
                "選択可能な外見がありません。",
            ),
        );
        return;
    };

    let mut next_race = resolved.race_id;
    let mut next_gender = resolved.gender;
    let mut changed = false;

    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.6).round().clamp(44.0, 68.0),
        theme::control_h(ui),
    );

    ui.scope(|ui| {
        apply_combo_button_visuals(ui);
        ui.spacing_mut().item_spacing.y = sp::S;

        // Race / Style row
        ui.horizontal(|ui| {
            draw_fixed_label(
                ui,
                label_size,
                lang.pick("종족", "Race", "種族"),
                GLASS_MUTED,
            );
            if options.len() > 1 {
                let combo_w = (ui.available_width() - sp::S).max(60.0);
                egui::ComboBox::from_id_salt(("mp_npc_race", obj.id.0.get()))
                    .width(combo_w)
                    .truncate()
                    .selected_text(&resolved.race_name)
                    .show_ui(ui, |ui| {
                        for opt in options {
                            if ui
                                .selectable_value(&mut next_race, opt.race_id, &opt.race_name)
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
            } else {
                ui.add(
                    egui::Label::new(RichText::new(&resolved.race_name).color(GLASS_TEXT))
                        .truncate(),
                );
            }
        });

        // Male / Female segmented row ONLY when the active race has both gender slots
        let active_race_opt = options.iter().find(|o| o.race_id == next_race);
        if active_race_opt.is_some_and(|o| o.has_both_genders()) {
            ui.horizontal(|ui| {
                draw_fixed_label(
                    ui,
                    label_size,
                    lang.pick("성별", "Gender", "性別"),
                    GLASS_MUTED,
                );
                let male_lbl = lang.pick("남성", "Male", "男性");
                let female_lbl = lang.pick("여성", "Female", "女性");
                if theme::toned_button(ui, male_lbl, ButtonTone::Secondary, next_gender == 0, true)
                    .clicked()
                    && next_gender != 0
                {
                    next_gender = 0;
                    changed = true;
                }
                if theme::toned_button(
                    ui,
                    female_lbl,
                    ButtonTone::Secondary,
                    next_gender == 1,
                    true,
                )
                .clicked()
                    && next_gender != 1
                {
                    next_gender = 1;
                    changed = true;
                }
            });
        }
    });

    if !resolved.resident_name.is_empty() {
        ui.add_space(sp::XS);
        ui.add(
            egui::Label::new(
                RichText::new(&resolved.resident_name)
                    .small()
                    .color(GLASS_MUTED),
            )
            .truncate(),
        );
    }

    if changed
        && let Some(cmd) =
            build_npc_permit_custom_data_cmd(obj, cat, npc_list_id, next_race, next_gender)
    {
        commands.push(cmd);
    }
}

fn draw_single_vfx_card(
    ui: &mut egui::Ui,
    obj: &PlacedObject,
    is_locked: bool,
    lang: UiLanguage,
    commands: &mut Vec<EditorUiCommand>,
) {
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick("이펙트", "Effects", "エフェクト"),
            |_| {},
        );
        ui.add_space(sp::XS + 1.0);
        ui.add_enabled_ui(!is_locked, |ui| {
            let mut vfx_enabled = !obj.vfx_disabled;
            if ui
                .checkbox(
                    &mut vfx_enabled,
                    lang.pick("이펙트 표시", "Show Effects", "エフェクトを表示"),
                )
                .changed()
            {
                commands.push(EditorUiCommand::SetObjectsVfxDisabled {
                    ids: vec![obj.id],
                    vfx_disabled: !vfx_enabled,
                });
            }
        });
    });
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
        1 => lang.pick("꽃병 설정", "Flower Vase", "花瓶設定"),
        2 => lang.pick("그림 액자 설정", "Frame Painting", "絵画設定"),
        3 => lang.pick(
            "칸막이 벽지 선택",
            "Partition Wallpaper",
            "パーティション壁紙",
        ),
        4..=7 => lang.pick("어탁 설정", "Angler's Print", "魚拓設定"),
        _ => lang.pick("커스텀 재질 선택", "Display Slot", "装飾スロット"),
    };
    theme::section_header(ui, None, title, |_| {});
    ui.add_space(sp::XS + 1.0);

    let catalog = data.catalog;
    let choices: &[MaterialChoiceEntry] = catalog
        .map(|c| c.material_choices_for_vase(vase_kind))
        .unwrap_or(&[]);

    let empty_lbl = lang.pick("비어 있음", "Empty", "なし");
    let current_choice = (obj.material_item_key != 0)
        .then(|| {
            choices
                .iter()
                .find(|m| m.vase_flower_row_id == obj.material_item_key)
        })
        .flatten();
    let current_name: &str = if obj.material_item_key == 0 {
        empty_lbl
    } else {
        current_choice
            .map(|m| m.name.as_str())
            .unwrap_or_else(|| lang.pick("알 수 없는 재질", "Unknown Material", "不明なアイテム"))
    };

    let btn_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);

    let popup_id = ui.make_persistent_id("mp_insp_material_popup");
    let (resp, lead) = dropdown_box_button_with_lead(
        ui,
        current_name,
        Vec2::new(ui.available_width(), btn_h),
        title,
        icon_side,
    );
    if let Some(lead) = lead {
        paint_choice_lead(
            ui.painter(),
            data,
            lead,
            current_choice.map(|m| m.icon_id),
            obj.material_item_key == 0,
        );
    }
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
            ui.add_space(sp::S);
            let q = fold_text(&state.inspector.material_search);
            let filtered: Vec<&MaterialChoiceEntry> = choices
                .iter()
                .filter(|m| {
                    matches_item_id_query(
                        &m.name_folded,
                        &m.alias_folded,
                        &m.chosung,
                        u32::from(m.vase_flower_row_id),
                        &q,
                    )
                })
                .collect();

            // Row 0 is the "Empty" choice, laid out exactly like the item rows (inside the list,
            // with a none tile) so it reads as a selectable option, not a header.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
                theme::VScroll::new("mp_insp_material_scroll")
                    .max_height(240.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len() + 1, |ui, range| {
                        for idx in range {
                            let (key, label, icon) = if idx == 0 {
                                (0, empty_lbl, None)
                            } else {
                                let c = filtered[idx - 1];
                                (c.vase_flower_row_id, c.name.as_str(), Some(c.icon_id))
                            };
                            let selected = obj.material_item_key == key;
                            if draw_choice_row(ui, data, row_h, icon_side, icon, label, selected) {
                                next_key = Some(key);
                                ui.memory_mut(|m| m.close_popup());
                            }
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
        UiLanguage::Ko => format!("수조 설정 (G{tier})"),
        UiLanguage::En => format!("Aquarium Settings (G{tier})"),
        UiLanguage::Ja => format!("水槽設定 (G{tier})"),
    };
    theme::section_header(ui, None, &aq_title, |_| {});
    ui.add_space(sp::XS + 1.0);

    let mut aq = obj.object_data.aquarium.clone().unwrap_or_default();
    let mut changed = false;
    let catalog = data.catalog;

    if let Some(cat) = catalog {
        ui.scope(|ui| {
            apply_combo_button_visuals(ui);
            ui.spacing_mut().item_spacing.y = sp::S;
            changed |= draw_aquarium_trim_combo(ui, &mut aq.trim_item_id, cat, lang);
            changed |= draw_aquarium_water_combo(ui, &mut aq.water_param, cat, lang);
        });
        ui.add_space(sp::M);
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
    let default_lbl = lang.pick("기본값 (없음)", "Default (None)", "標準 (なし)");
    let selected_name: &str = if *trim_item_id == 0 {
        default_lbl
    } else {
        catalog
            .aquarium_trims
            .iter()
            .find(|t| t.item_id == *trim_item_id || u32::from(t.trim_id) == *trim_item_id)
            .map(|t| t.name.as_str())
            .unwrap_or_else(|| lang.pick("알 수 없는 장식물", "Unknown Accessory", "不明な内装"))
    };
    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.1).round().clamp(36.0, 58.0),
        theme::control_h(ui),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        draw_fixed_label(
            ui,
            label_size,
            lang.pick("장식물", "Accessories", "内装"),
            GLASS_MUTED,
        );
        let combo_w = (ui.available_width() - sp::S).max(60.0);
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
    let selected_name: &str = if *water_param == 0 {
        auto_lbl
    } else {
        catalog
            .aquarium_waters
            .iter()
            .find(|(id, _)| u16::from(*id) == *water_param)
            .map(|(_, name)| name.as_str())
            .unwrap_or_else(|| lang.pick("알 수 없는 수질", "Unknown Water", "不明な水質"))
    };
    let font_sz = text_style_font(ui, TextStyle::Body).size;
    let label_size = Vec2::new(
        (font_sz * 3.1).round().clamp(36.0, 58.0),
        theme::control_h(ui),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        draw_fixed_label(ui, label_size, lang.pick("물", "Water", "水"), GLASS_MUTED);
        let combo_w = (ui.available_width() - sp::S).max(60.0);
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
    let catalog = data.catalog;
    let slot_prefix = lang.pick("슬롯", "Slot", "スロット");
    let empty_lbl = lang.pick("비어 있음", "Empty", "空");
    let unknown_fish = lang.pick("알 수 없는 물고기", "Unknown Fish", "不明な魚");
    let current_fish = (*fish_item_id != 0)
        .then(|| {
            catalog.and_then(|c| {
                c.aquarium_fish
                    .iter()
                    .find(|f| f.item_id == *fish_item_id || f.fish_id == *fish_item_id)
            })
        })
        .flatten();
    let current_name = if *fish_item_id == 0 {
        format!("{slot_prefix} {}: {empty_lbl}", slot + 1)
    } else {
        current_fish
            .map(|f| format!("{slot_prefix} {}: {}", slot + 1, f.name))
            .unwrap_or_else(|| format!("{slot_prefix} {}: {unknown_fish}", slot + 1))
    };

    let btn_h = theme::control_h(ui);
    let row_h = theme::row_h(ui);
    let icon_side = theme::thumb(Thumb::Row);

    let popup_id = ui.make_persistent_id(("mp_aq_fish", slot));
    let mut changed = false;
    let btn_resp = ui
        .horizontal(|ui| {
            let clear_reserve = if *fish_item_id != 0 {
                btn_h + sp::M
            } else {
                0.0
            };
            let btn_w = (ui.available_width() - clear_reserve).max(48.0);
            let (resp, lead) = dropdown_box_button_with_lead(
                ui,
                &current_name,
                Vec2::new(btn_w, btn_h),
                lang.pick("물고기 선택", "Select fish", "魚を選択"),
                icon_side,
            );
            if let Some(lead) = lead {
                paint_choice_lead(
                    ui.painter(),
                    data,
                    lead,
                    current_fish.map(|f| f.icon_id),
                    *fish_item_id == 0,
                );
            }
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
            ui.add_space(sp::S);
            let Some(cat) = catalog else {
                return;
            };
            let q = fold_text(search);
            let list: Vec<&AquariumFishCatalogEntry> = cat
                .aquarium_fish
                .iter()
                .filter(|f| f.size <= tier.max(1))
                .filter(|f| water_kind == 0 || f.water_kind == water_kind)
                .filter(|f| {
                    matches_item_id_query(
                        &f.name_folded,
                        &f.alias_folded,
                        &f.chosung,
                        f.item_id,
                        &q,
                    )
                })
                .collect();

            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = sp::XS + 1.0;
                theme::VScroll::new(("mp_aq_fish_scroll", slot))
                    .max_height(220.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, list.len() + 1, |ui, range| {
                        for idx in range {
                            let (item_id, label, icon) = if idx == 0 {
                                (0, empty_lbl.to_owned(), None)
                            } else {
                                let f = list[idx - 1];
                                (
                                    f.item_id,
                                    format!("{} (S{})", f.name, f.size),
                                    Some(f.icon_id),
                                )
                            };
                            let selected = *fish_item_id == item_id;
                            if draw_choice_row(ui, data, row_h, icon_side, icon, &label, selected) {
                                if *fish_item_id != item_id {
                                    *fish_item_id = item_id;
                                    changed = true;
                                }
                                ui.memory_mut(|m| m.close_popup());
                            }
                        }
                    });
            });
        },
    );
    changed
}

/// Paints the leading icon of a picker field: the chosen item's icon, or the none tile.
fn paint_choice_lead(
    painter: &egui::Painter,
    data: &mut EditorUiContext<'_>,
    rect: Rect,
    icon_id: Option<u32>,
    is_empty: bool,
) {
    if is_empty {
        paint_none_tile(painter, rect);
    } else {
        paint_icon_tile(
            painter,
            data.icon_atlas,
            data.icon_atlas_texture_id,
            data.frame_index,
            icon_id.unwrap_or(0),
            rect,
        );
    }
}

/// One picker list row: icon (or none tile when `icon` is `None`) + selectable label.
/// Returns `true` when clicked.
fn draw_choice_row(
    ui: &mut egui::Ui,
    data: &mut EditorUiContext<'_>,
    row_h: f32,
    icon_side: f32,
    icon: Option<u32>,
    label: &str,
    selected: bool,
) -> bool {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = theme::control_h(ui);
            match icon {
                Some(icon_id) => {
                    draw_icon_tile(
                        ui,
                        data.icon_atlas,
                        data.icon_atlas_texture_id,
                        data.frame_index,
                        icon_id,
                        Vec2::splat(icon_side),
                    );
                }
                None => {
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::splat(icon_side), egui::Sense::hover());
                    paint_none_tile(ui.painter(), rect);
                }
            }
            ui.selectable_label(selected, label).clicked()
        },
    )
    .inner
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
    ui.add_space(sp::S);
    draw_multi_relative_transform_card(ui, &editable_ids, scope, state, data, commands);
    ui.add_space(sp::S);
    draw_multi_align_distribute_mirror_card(ui, editable_ids.len(), state, commands);
    ui.add_space(sp::S);
    draw_multi_vfx_card(ui, &editable_ids, scope, state, data, commands);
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
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let sel_title = match lang {
            UiLanguage::Ko => format!("{count}개 가구 선택됨"),
            UiLanguage::En => format!("{count} items selected"),
            UiLanguage::Ja => format!("{count}個の家具を選択中"),
        };
        ui.add(egui::Label::new(RichText::new(sel_title).strong().color(GLASS_TEXT)).truncate());
        if locked_count > 0 {
            let locked_note = match lang {
                UiLanguage::Ko => format!("잠금된 {locked_count}개 항목은 변형에서 제외됩니다."),
                UiLanguage::En => format!("{locked_count} locked item(s) excluded from edits."),
                UiLanguage::Ja => format!("固定中の{locked_count}件は編集から除外されます。"),
            };
            ui.add(
                egui::Label::new(RichText::new(locked_note).small().color(GLASS_WARN_TEXT)).wrap(),
            );
        }
        ui.add_space(sp::S);

        let mut delete_clicked = false;
        egui::Sides::new().show(
            ui,
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = sp::XS + 1.0;
                    if theme::icon_btn(
                        ui,
                        IconKind::Group,
                        ButtonTone::Ghost,
                        true,
                        &state.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::GroupSelection,
                            lang.pick(
                                "선택 가구 그룹화",
                                "Group selected items",
                                "選択家具をグループ化",
                            ),
                        ),
                    )
                    .clicked()
                    {
                        let grp_prefix = lang.pick("그룹", "Group", "グループ");
                        commands.push(EditorUiCommand::GroupSelected {
                            name: format!("{grp_prefix} ({count})"),
                        });
                    }
                    if theme::icon_btn(
                        ui,
                        IconKind::Ungroup,
                        ButtonTone::Ghost,
                        true,
                        &state.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::UngroupSelection,
                            lang.pick(
                                "선택 가구 그룹 해제",
                                "Ungroup selected items",
                                "選択家具のグループ解除",
                            ),
                        ),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::UngroupSelected);
                    }
                    if theme::icon_btn(
                        ui,
                        IconKind::Focus,
                        ButtonTone::Ghost,
                        true,
                        &state.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::FocusSelection,
                            lang.pick(
                                "선택 가구로 카메라 이동",
                                "Frame selection",
                                "選択家具にフォーカス",
                            ),
                        ),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::FocusSelected);
                    }
                    if theme::icon_btn(
                        ui,
                        IconKind::Duplicate,
                        ButtonTone::Ghost,
                        true,
                        &state.keybinds.hint_suffix(
                            crate::keybinds::ShortcutAction::DuplicateSelection,
                            lang.pick("선택 가구 복제", "Duplicate selection", "選択家具を複製"),
                        ),
                    )
                    .clicked()
                    {
                        commands.push(EditorUiCommand::DuplicateSelected);
                    }
                });
            },
            |ui| {
                let del_tip = state.keybinds.hint_suffix(
                    crate::keybinds::ShortcutAction::DeleteSelection,
                    lang.pick("선택 가구 삭제", "Delete selection", "選択家具を削除"),
                );
                delete_clicked =
                    draw_trash_count_button(ui, count, has_editable, &del_tip).clicked();
            },
        );
        if delete_clicked {
            commands.push(EditorUiCommand::DeleteSelected);
        }

        ui.add_space(sp::S);
        let save_lbl = lang.pick("디자인 저장", "Save Design", "デザイン保存");
        let save_tip = lang.pick(
            "선택한 조합 가구를 커스텀 디자인으로 저장",
            "Save selected combination as a custom design",
            "選択した家具の組み合わせをカスタムデザインとして保存",
        );
        if theme::toned_button(ui, save_lbl, ButtonTone::Secondary, false, true)
            .on_hover_text(save_tip)
            .clicked()
        {
            state.open_save_design_prompt();
        }
    });
}

fn draw_multi_pivot_toggle(ui: &mut egui::Ui, pivot: &mut RotationPivot, lang: UiLanguage) {
    let items = [
        (
            RotationPivot::SelectionCenter,
            lang.pick("선택 중심", "Center Pivot", "選択中心"),
            lang.pick(
                "선택 중심을 회전 기준점으로 사용",
                "Rotate around selection center",
                "選択範囲の中心を回転軸に使用",
            ),
        ),
        (
            RotationPivot::IndividualOrigins,
            lang.pick("각 가구 기준", "Individual", "各家具原点"),
            lang.pick(
                "각 가구 자체 원점을 회전 기준점으로 사용",
                "Rotate each item around its own origin",
                "各家具の原点を回転軸に使用",
            ),
        ),
    ];
    theme::segmented(ui, pivot, &items);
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
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick(
                "상대 이동 · 회전 (Δ)",
                "Relative Transform (Δ)",
                "相対移動・回転 (Δ)",
            ),
            |ui| {
                if theme::icon_btn(
                    ui,
                    IconKind::DropToFloor,
                    ButtonTone::Ghost,
                    !editable_ids.is_empty(),
                    lang.pick("바닥으로 내리기", "Drop to Floor", "床に接地"),
                )
                .clicked()
                {
                    commands.push(EditorUiCommand::DropSelectedToFloor);
                }
            },
        );
        ui.add_space(sp::XS + 1.0);

        draw_multi_pivot_toggle(ui, &mut state.inspector.batch_pivot, lang);
        ui.add_space(sp::M);

        let table_spec = TransformTableSpec {
            grid_id: "mp_insp_tf_multi",
            is_relative: true,
            rot_pivot: state.inspector.batch_pivot,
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

fn draw_multi_align_rows(
    ui: &mut egui::Ui,
    label_w: f32,
    row_h: f32,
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
    let align_prefix = lang.pick("정렬 ", "Align ", "整列 ");
    ui.add_enabled_ui(editable_count >= 2, |ui| {
        for (axis_char, color, axis) in [
            ("X", AXIS_X, Axis::X),
            ("Y", AXIS_Y, Axis::Y),
            ("Z", AXIS_Z, Axis::Z),
        ] {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::S;
                draw_axis_prefixed_label(
                    ui,
                    Vec2::new(label_w, row_h),
                    align_prefix,
                    axis_char,
                    color,
                );
                for (text, tip, mode) in [
                    (min_lbl, min_tip, AlignMode::Min),
                    (mid_lbl, mid_tip, AlignMode::Center),
                    (max_lbl, max_tip, AlignMode::Max),
                ] {
                    if theme::toned_button(ui, text, ButtonTone::Secondary, false, true)
                        .on_hover_text(tip)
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
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::CollapsingHeader::new(
            RichText::new(lang.pick(
                "정렬 · 균등 분배 · 대칭",
                "Align, Distribute & Mirror",
                "整列・均等配置・反転",
            ))
            .small()
            .strong()
            .color(GLASS_MUTED),
        )
        .id_salt("mp_insp_batch_adm")
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(sp::S);
            let panel_px = super::panel_font_size_px(state.font_size_px);
            let row_h = theme::control_h(ui);
            let label_w = (panel_px * 3.8).round().clamp(46.0, 68.0);

            ui.spacing_mut().item_spacing.y = sp::S;
            draw_multi_align_rows(ui, label_w, row_h, editable_count, lang, commands);

            ui.add_space(sp::S);
            ui.add_enabled_ui(editable_count >= 3, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = sp::S;
                    draw_fixed_label(
                        ui,
                        Vec2::new(label_w, row_h),
                        lang.pick("균등 분배", "Space", "均等配置"),
                        GLASS_MUTED,
                    );
                    let dist_tip = lang.pick(
                        "선택 가구를 축 방향으로 균등 배치",
                        "Distribute evenly along axis",
                        "選択家具を軸方向に均等配置",
                    );
                    for (lbl, color, axis) in [
                        ("X", AXIS_X, Axis::X),
                        ("Y", AXIS_Y, Axis::Y),
                        ("Z", AXIS_Z, Axis::Z),
                    ] {
                        if draw_axis_toned_button(ui, lbl, color, dist_tip).clicked() {
                            commands.push(EditorUiCommand::DistributeSelected { axis });
                        }
                    }
                });
            });

            ui.add_space(sp::S);
            ui.add_enabled_ui(editable_count >= 1, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = sp::S;
                    draw_fixed_label(
                        ui,
                        Vec2::new(label_w, row_h),
                        lang.pick("대칭", "Mirror", "反転"),
                        GLASS_MUTED,
                    );
                    for (lbl, tip, axis) in [
                        (
                            lang.pick("좌우 (X)", "Flip X", "左右 (X)"),
                            lang.pick(
                                "X축 기준 좌우 대칭 반전",
                                "Mirror across X axis",
                                "X軸基準で左右反転",
                            ),
                            Axis::X,
                        ),
                        (
                            lang.pick("앞뒤 (Z)", "Flip Z", "前後 (Z)"),
                            lang.pick(
                                "Z축 기준 앞뒤 대칭 반전",
                                "Mirror across Z axis",
                                "Z軸基準で前後反転",
                            ),
                            Axis::Z,
                        ),
                    ] {
                        if theme::toned_button(ui, lbl, ButtonTone::Secondary, false, true)
                            .on_hover_text(tip)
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

            ui.add_space(sp::XS);
            ui.checkbox(
                &mut state.inspector.batch_mirror_rotation,
                lang.pick("회전 반전", "Mirror Rotation", "回転も反転"),
            );
        });
    });
}

fn draw_multi_vfx_card(
    ui: &mut egui::Ui,
    editable_ids: &[ObjectId],
    scope: ZoneScope,
    state: &EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let mut vfx_ids = Vec::new();
    let mut enabled_cnt = 0usize;
    let mut disabled_cnt = 0usize;
    for obj in data.session.document.scope_objects(scope) {
        if !editable_ids.contains(&obj.id) {
            continue;
        }
        let has_vfx = data
            .catalog
            .and_then(|c| c.furniture_by_catalog(scope, obj.catalog_id))
            .is_some_and(|e| e.has_vfx);
        if has_vfx || obj.vfx_disabled {
            vfx_ids.push(obj.id);
            if obj.vfx_disabled {
                disabled_cnt += 1;
            } else {
                enabled_cnt += 1;
            }
        }
    }
    if vfx_ids.is_empty() {
        return;
    }

    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick("일괄 이펙트", "Batch Effects", "一括エフェクト"),
            |_| {},
        );
        ui.add_space(sp::XS + 1.0);
        let all_on = disabled_cnt == 0;
        let all_off = enabled_cnt == 0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            if theme::toned_button(
                ui,
                lang.pick("모두 켜기", "Enable All", "すべてオン"),
                ButtonTone::Secondary,
                all_on,
                true,
            )
            .clicked()
            {
                commands.push(EditorUiCommand::SetObjectsVfxDisabled {
                    ids: vfx_ids.clone(),
                    vfx_disabled: false,
                });
            }
            if theme::toned_button(
                ui,
                lang.pick("모두 끄기", "Disable All", "すべてオフ"),
                ButtonTone::Secondary,
                all_off,
                true,
            )
            .clicked()
            {
                commands.push(EditorUiCommand::SetObjectsVfxDisabled {
                    ids: vfx_ids,
                    vfx_disabled: true,
                });
            }
        });
    });
    ui.add_space(sp::S);
}

fn draw_multi_batch_dye_card(
    ui: &mut egui::Ui,
    can_edit: bool,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    commands: &mut Vec<EditorUiCommand>,
) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick("일괄 염색", "Batch Dye", "一括染色"),
            |_| {},
        );
        ui.add_space(sp::XS + 1.0);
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

fn format_u32_ascii(mut n: u32, buf: &mut [u8; 10]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("")
}

fn matches_item_id_query(
    name_folded: &str,
    alias_folded: &str,
    chosung: &str,
    id: u32,
    q: &str,
) -> bool {
    if q.is_empty() {
        return true;
    }
    let mut buf = [0u8; 10];
    let id_str = format_u32_ascii(id, &mut buf);
    matches_folded_query(name_folded, alias_folded, chosung, id_str, q)
}
