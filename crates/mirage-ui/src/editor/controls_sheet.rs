//! Controls cheat sheet (F1 or the HUD help button): every mouse gesture and
//! the user's current keyboard bindings on one page.

use egui::{Color32, RichText, Vec2};

use crate::i18n::UiLanguage;
use crate::keybinds::{KeyBindings, ShortcutAction, ShortcutGroup};
use crate::settings::WheelMode;

use super::state::{EditorUiState, OptionsTab};
use super::theme::{self, ButtonTone, GLASS_MUTED, GLASS_TEXT, GLASS_TEXT_DIM, sp};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlsRow {
    pub keys: String,
    pub action: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlsSection {
    pub title: String,
    pub rows: Vec<ControlsRow>,
}

/// Mouse and modifier gestures that are not rebindable, as
/// `(input locale key, action locale key)`.
fn mouse_rows(wheel_mode: WheelMode) -> [(&'static str, &'static str); 10] {
    let wheel_action = match wheel_mode {
        WheelMode::FlySpeed => "controls.action.fly_speed",
        WheelMode::Dolly => "controls.action.dolly",
    };
    [
        ("controls.input.click", "controls.action.select"),
        (
            "controls.input.click_again",
            "controls.action.select_behind",
        ),
        (
            "controls.input.shift_click",
            "controls.action.add_to_selection",
        ),
        (
            "controls.input.ctrl_click",
            "controls.action.toggle_selection",
        ),
        ("controls.input.right_drag", "controls.action.look"),
        ("controls.input.middle_drag", "controls.action.pan"),
        ("controls.input.alt_left_drag", "controls.action.orbit"),
        ("controls.input.wheel", wheel_action),
        ("controls.input.alt_wheel", "controls.action.dolly"),
        ("controls.input.hold_shift", "controls.action.sprint"),
    ]
}

const PLACEMENT_ROWS: [(&str, &str); 4] = [
    ("controls.input.click", "controls.action.place"),
    ("controls.input.shift_click", "controls.action.keep_placing"),
    ("controls.input.alt_wheel", "controls.action.ghost_height"),
    ("controls.input.esc", "controls.action.cancel_placing"),
];

fn localized_rows(lang: UiLanguage, rows: &[(&'static str, &'static str)]) -> Vec<ControlsRow> {
    rows.iter()
        .map(|(keys, action)| ControlsRow {
            keys: lang.t(keys).to_owned(),
            action: lang.t(action).to_owned(),
        })
        .collect()
}

/// Everything the cheat sheet lists, in display order. Keyboard sections
/// follow the user's bindings; unbound actions are left out and empty groups
/// are dropped.
pub fn controls_sections(
    keybinds: &KeyBindings,
    wheel_mode: WheelMode,
    lang: UiLanguage,
) -> Vec<ControlsSection> {
    let mut sections = vec![
        ControlsSection {
            title: lang.t("controls.section.mouse").to_owned(),
            rows: localized_rows(lang, &mouse_rows(wheel_mode)),
        },
        ControlsSection {
            title: lang.t("controls.section.placing").to_owned(),
            rows: localized_rows(lang, &PLACEMENT_ROWS),
        },
    ];
    for group in ShortcutGroup::ALL {
        let rows: Vec<ControlsRow> = ShortcutAction::ALL
            .into_iter()
            .filter(|action| action.group() == group)
            .filter_map(|action| {
                let keys = keybinds.label(action);
                (!keys.is_empty()).then(|| ControlsRow {
                    keys,
                    action: action.label(lang).to_owned(),
                })
            })
            .collect();
        if !rows.is_empty() {
            sections.push(ControlsSection {
                title: group.label(lang).to_owned(),
                rows,
            });
        }
    }
    sections
}

/// Splits sections into two columns with roughly equal row counts, keeping
/// the original order inside each column.
pub fn split_columns(sections: &[ControlsSection]) -> (Vec<usize>, Vec<usize>) {
    let weight = |s: &ControlsSection| s.rows.len() + 2;
    let total: usize = sections.iter().map(weight).sum();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut acc = 0;
    for (idx, section) in sections.iter().enumerate() {
        if acc * 2 < total {
            acc += weight(section);
            left.push(idx);
        } else {
            right.push(idx);
        }
    }
    (left, right)
}

/// Subtitle showing the active `ShowControls` binding when bound.
pub fn controls_subtitle(keybinds: &KeyBindings, lang: UiLanguage) -> String {
    let key = keybinds.label(ShortcutAction::ShowControls);
    if key.is_empty() {
        lang.t("controls.subtitle_no_key").to_owned()
    } else {
        lang.tf("controls.subtitle", &[("key", &key)])
    }
}

pub fn draw_controls_sheet(ctx: &egui::Context, state: &mut EditorUiState) {
    if !state.modals.controls_sheet_open {
        return;
    }
    let lang = state.prefs.ui_lang;
    let sections = controls_sections(&state.prefs.keybinds, state.prefs.wheel_mode, lang);
    let (left, right) = split_columns(&sections);
    let font_px = state.prefs.font_size_px;
    let screen = ctx.screen_rect();
    let width = (screen.width() - 80.0).clamp(320.0, 760.0);
    let max_h = (screen.height() - 160.0).max(200.0);
    let mut close = false;
    let mut open_keybinds = false;

    let modal = egui::Modal::new(egui::Id::new("mp_controls_sheet"))
        .frame(theme::modal_frame())
        .backdrop_color(Color32::from_black_alpha(110))
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), font_px);
            ui.set_width(width);
            ui.label(
                RichText::new(lang.t("controls.title"))
                    .strong()
                    .color(GLASS_TEXT),
            );
            ui.label(
                RichText::new(controls_subtitle(&state.prefs.keybinds, lang))
                    .small()
                    .color(GLASS_MUTED),
            );
            ui.add_space(sp::M);
            theme::VScroll::new("mp_controls_sheet_scroll")
                .max_height(max_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.columns(2, |cols| {
                        draw_column(&mut cols[0], &sections, &left);
                        draw_column(&mut cols[1], &sections, &right);
                    });
                });
            ui.add_space(sp::M);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(sp::M, 0.0);
                if theme::toned_button(
                    ui,
                    lang.t("controls.customize"),
                    ButtonTone::Secondary,
                    false,
                    true,
                )
                .clicked()
                {
                    open_keybinds = true;
                }
                if theme::toned_button(
                    ui,
                    lang.t("controls.close"),
                    ButtonTone::Primary,
                    false,
                    true,
                )
                .clicked()
                {
                    close = true;
                }
            });
        });

    if modal.should_close() {
        close = true;
    }
    if open_keybinds {
        state.modals.options_tab = OptionsTab::CameraControls;
        state.modals.options_modal_open = true;
        close = true;
    }
    if close {
        state.modals.controls_sheet_open = false;
    }
}

fn draw_column(ui: &mut egui::Ui, sections: &[ControlsSection], indices: &[usize]) {
    for &idx in indices {
        let section = &sections[idx];
        ui.label(
            RichText::new(&section.title)
                .small()
                .strong()
                .color(GLASS_MUTED),
        );
        ui.add_space(sp::S);
        egui::Grid::new(("mp_controls_grid", idx))
            .num_columns(2)
            .spacing(Vec2::new(sp::L, sp::S))
            .show(ui, |ui| {
                for row in &section.rows {
                    ui.label(RichText::new(&row.keys).strong().color(GLASS_TEXT));
                    ui.add(
                        egui::Label::new(RichText::new(&row.action).color(GLASS_TEXT_DIM)).wrap(),
                    );
                    ui.end_row();
                }
            });
        ui.add_space(sp::L);
    }
}
