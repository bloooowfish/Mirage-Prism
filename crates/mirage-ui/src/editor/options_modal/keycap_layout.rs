use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    TextStyle, UiBuilder, Vec2,
};

use crate::i18n::UiLanguage;
use crate::keybinds::ShortcutAction;
use crate::ui::UiActions;

use super::super::icons::IconKind;
use super::super::theme::{
    self, ButtonTone, GLASS_ACCENT, GLASS_ACCENT_TEXT, GLASS_ACCENT_TINT, GLASS_DISABLED,
    GLASS_FILL_HOVER, GLASS_FILL_SUBTLE, GLASS_HAIRLINE, GLASS_SECTION_BG, GLASS_TEXT, radius, sp,
};
use super::super::{EditorUiState, SettingsCmd};

struct KeycapLayout {
    galley: std::sync::Arc<egui::Galley>,
    fg: Color32,
    size: Vec2,
    is_capturing: bool,
    is_default: bool,
}

fn prepare_keycap_layout(
    ui: &egui::Ui,
    action: ShortcutAction,
    state: &EditorUiState,
) -> KeycapLayout {
    let lang = state.prefs.ui_lang;
    let is_capturing = state.prefs.capturing_keybind == Some(action);
    let current = state.prefs.keybinds.combo(action);
    let is_default = current == Some(action.default_combo());
    let key_text = if is_capturing {
        lang.t("options.keybinds.press_key").to_owned()
    } else {
        current.map_or_else(|| "-".to_owned(), |c| c.display_label())
    };

    let font = theme::text_style_font(ui, TextStyle::Monospace);
    let fg = if is_capturing {
        GLASS_ACCENT_TEXT
    } else if key_text == "-" {
        GLASS_DISABLED
    } else {
        GLASS_ACCENT
    };
    let galley = ui.painter().layout_no_wrap(key_text, font, fg);
    let min_w = 88.0;
    let size = Vec2::new(
        (galley.size().x + sp::XL).ceil().max(min_w),
        (galley.size().y + 6.0).round().max(theme::control_h(ui)),
    );
    KeycapLayout {
        galley,
        fg,
        size,
        is_capturing,
        is_default,
    }
}

pub(super) fn draw_keybind_row(
    ui: &mut egui::Ui,
    idx: usize,
    action: ShortcutAction,
    state: &mut EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let row_fill = if idx % 2 == 1 {
        GLASS_SECTION_BG.gamma_multiply(0.7)
    } else {
        Color32::TRANSPARENT
    };
    let label = action.label(lang);
    let label_font = theme::text_style_font(ui, TextStyle::Body);

    Frame::new()
        .fill(row_fill)
        .corner_radius(CornerRadius::same(radius::CTRL))
        .inner_margin(Margin::symmetric(sp::M as i8, sp::S as i8))
        .show(ui, |ui| {
            let row_w = ui.available_width().max(150.0);
            ui.set_width(row_w);
            let keycap = prepare_keycap_layout(ui, action, state);
            let ctrl_h = theme::control_h(ui).max(keycap.size.y);
            if row_w < 360.0 {
                ui.add(egui::Label::new(RichText::new(label).color(GLASS_TEXT)).wrap());
                ui.add_space(sp::XS);
                let (_, controls_rect) = ui.allocate_space(Vec2::new(row_w, ctrl_h));
                let mut ctrl_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("mp_kb_row", action))
                        .max_rect(controls_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                ctrl_ui.spacing_mut().item_spacing.x = sp::S;
                draw_keybind_row_controls(&mut ctrl_ui, action, keycap, state, actions);
            } else {
                let controls_w = (row_w * 0.48).clamp(156.0, 216.0).floor();
                let desc_w = (row_w - controls_w - sp::M).max(80.0);
                let label_galley =
                    ui.painter()
                        .layout(label.to_owned(), label_font, GLASS_TEXT, desc_w);
                let row_h = ctrl_h.max(label_galley.size().y).ceil();
                let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));
                let desc_rect = Rect::from_min_size(row_rect.min, Vec2::new(desc_w, row_h));
                let controls_rect = Rect::from_min_max(
                    Pos2::new(row_rect.right() - controls_w, row_rect.top()),
                    row_rect.max,
                );
                ui.painter().galley(
                    Pos2::new(
                        desc_rect.left(),
                        desc_rect.center().y - label_galley.size().y * 0.5,
                    ),
                    label_galley,
                    GLASS_TEXT,
                );
                let mut ctrl_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("mp_kb_row", action))
                        .max_rect(controls_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                ctrl_ui.spacing_mut().item_spacing.x = sp::S;
                draw_keybind_row_controls(&mut ctrl_ui, action, keycap, state, actions);
            }
        });
}

fn draw_keybind_row_controls(
    ui: &mut egui::Ui,
    action: ShortcutAction,
    keycap: KeycapLayout,
    state: &mut EditorUiState,
    actions: &mut UiActions,
) {
    let lang = state.prefs.ui_lang;
    let (rect, resp) = ui.allocate_exact_size(keycap.size, Sense::click());
    let cr = CornerRadius::same(radius::CTRL);
    let (fill, stroke) = if keycap.is_capturing {
        (GLASS_ACCENT_TINT, Stroke::new(1.5, GLASS_ACCENT))
    } else if resp.hovered() {
        (GLASS_FILL_HOVER, Stroke::new(1.0, GLASS_HAIRLINE))
    } else {
        (GLASS_FILL_SUBTLE, Stroke::new(1.0, GLASS_HAIRLINE))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, cr, fill);
    painter.rect_stroke(rect, cr, stroke, egui::StrokeKind::Inside);
    painter.galley(
        Pos2::new(
            rect.center().x - keycap.galley.size().x * 0.5,
            rect.center().y - keycap.galley.size().y * 0.5,
        ),
        keycap.galley,
        keycap.fg,
    );

    if resp.clicked() {
        state.prefs.capturing_keybind = if keycap.is_capturing {
            None
        } else {
            Some(action)
        };
    } else if resp.secondary_clicked() {
        state.prefs.capturing_keybind = None;
        actions
            .editor_commands
            .push(SettingsCmd::ClearKeyBinding(action).into());
    }

    if !keycap.is_default
        && theme::icon_btn(
            ui,
            IconKind::Undo,
            ButtonTone::Ghost,
            true,
            lang.t("options.keybinds.reset_one_tip"),
        )
        .clicked()
    {
        state.prefs.capturing_keybind = None;
        actions
            .editor_commands
            .push(SettingsCmd::ResetKeyBinding(action).into());
    }
}
