use super::*;
use crate::keybinds::{KeyBindings, KeyCombo, ShortcutAction};
use crate::settings::WheelMode;
use crate::ui::editor::controls_sheet::{controls_sections, split_columns};

#[test]
fn controls_sheet_lists_each_bound_shortcut_once_and_skips_unbound() {
    let mut kb = KeyBindings::default();
    kb.clear_action(ShortcutAction::CaptureScreenshot);
    kb.assign(ShortcutAction::SavePreset, KeyCombo::ctrl(b'K' as u16));
    let lang = UiLanguage::En;
    let sections = controls_sections(&kb, WheelMode::FlySpeed, lang);
    let rows: Vec<_> = sections.iter().flat_map(|s| s.rows.iter()).collect();

    for action in ShortcutAction::ALL {
        let label = action.label(lang);
        let hits = rows.iter().filter(|r| r.action == label).count();
        if action == ShortcutAction::CaptureScreenshot {
            assert_eq!(hits, 0, "unbound {label} should not be listed");
        } else {
            assert_eq!(hits, 1, "{label} should be listed exactly once");
        }
    }
    let save = rows
        .iter()
        .find(|r| r.action == ShortcutAction::SavePreset.label(lang))
        .unwrap();
    assert_eq!(save.keys, KeyCombo::ctrl(b'K' as u16).display_label());
    assert!(
        rows.iter()
            .any(|r| r.action == ShortcutAction::ShowControls.label(lang) && r.keys == "F1"),
        "the cheat sheet should tell the user how to reopen it"
    );
}

#[test]
fn controls_sheet_wheel_row_follows_the_wheel_setting() {
    let kb = KeyBindings::default();
    let lang = UiLanguage::En;
    let wheel_action = |mode| {
        let sections = controls_sections(&kb, mode, lang);
        sections[0]
            .rows
            .iter()
            .find(|r| r.keys == lang.t("controls.input.wheel"))
            .map(|r| r.action.clone())
            .unwrap()
    };
    assert_eq!(
        wheel_action(WheelMode::FlySpeed),
        lang.t("controls.action.fly_speed")
    );
    assert_eq!(
        wheel_action(WheelMode::Dolly),
        lang.t("controls.action.dolly")
    );
}

#[test]
fn controls_sheet_columns_keep_order_and_balance_rows() {
    let sections = controls_sections(&KeyBindings::default(), WheelMode::FlySpeed, UiLanguage::Ko);
    let (left, right) = split_columns(&sections);
    let joined: Vec<usize> = left.iter().chain(right.iter()).copied().collect();
    assert_eq!(joined, (0..sections.len()).collect::<Vec<_>>());
    let rows = |idx: &[usize]| idx.iter().map(|&i| sections[i].rows.len()).sum::<usize>();
    let (l, r) = (rows(&left), rows(&right));
    let biggest = sections.iter().map(|s| s.rows.len()).max().unwrap();
    assert!(l.abs_diff(r) <= biggest, "columns too uneven: {l} vs {r}");
}

#[test]
fn esc_closes_the_controls_sheet_before_other_dialogs() {
    let mut state = EditorUiState::new();
    state.modals.controls_sheet_open = true;
    assert!(
        state.has_open_modal(),
        "the sheet must count as a dialog so Esc and Tab reach it"
    );
    state.modals.options_modal_open = true;
    assert!(state.dismiss_top_modal());
    assert!(!state.modals.controls_sheet_open);
    assert!(state.modals.options_modal_open);
}

#[test]
fn controls_sheet_subtitle_tracks_active_binding() {
    use crate::ui::editor::controls_sheet::controls_subtitle;

    let lang = UiLanguage::En;
    let mut kb = KeyBindings::default();
    let default_sub = controls_subtitle(&kb, lang);
    assert!(default_sub.contains("F1"), "{default_sub}");
    assert!(!default_sub.contains('{'));

    kb.assign(
        ShortcutAction::ShowControls,
        KeyCombo::bare(0x71), // VK_F2
    );
    let rebound_sub = controls_subtitle(&kb, lang);
    assert!(rebound_sub.contains("F2"), "{rebound_sub}");
    assert!(!rebound_sub.contains("F1"), "{rebound_sub}");

    kb.clear_action(ShortcutAction::ShowControls);
    assert_eq!(
        controls_subtitle(&kb, lang),
        lang.t("controls.subtitle_no_key")
    );
}
