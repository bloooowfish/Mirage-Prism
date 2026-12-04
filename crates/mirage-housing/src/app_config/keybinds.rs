use std::collections::BTreeMap;
use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
/// Win32 virtual-key codes as plain `u16` constants so the housing domain crate stays free
/// of `windows` bindings. Verified against `windows::Win32::UI::Input::KeyboardAndMouse` in
/// the shell test suite.
pub mod vk {
    pub const VK_BACK: u16 = 0x08;
    pub const VK_TAB: u16 = 0x09;
    pub const VK_RETURN: u16 = 0x0D;
    pub const VK_SHIFT: u16 = 0x10;
    pub const VK_CONTROL: u16 = 0x11;
    pub const VK_MENU: u16 = 0x12;
    pub const VK_ESCAPE: u16 = 0x1B;
    pub const VK_SPACE: u16 = 0x20;
    pub const VK_PRIOR: u16 = 0x21;
    pub const VK_NEXT: u16 = 0x22;
    pub const VK_END: u16 = 0x23;
    pub const VK_HOME: u16 = 0x24;
    pub const VK_LEFT: u16 = 0x25;
    pub const VK_UP: u16 = 0x26;
    pub const VK_RIGHT: u16 = 0x27;
    pub const VK_DOWN: u16 = 0x28;
    pub const VK_INSERT: u16 = 0x2D;
    pub const VK_DELETE: u16 = 0x2E;
    pub const VK_LWIN: u16 = 0x5B;
    pub const VK_RWIN: u16 = 0x5C;
    pub const VK_NUMPAD0: u16 = 0x60;
    pub const VK_NUMPAD9: u16 = 0x69;
    pub const VK_MULTIPLY: u16 = 0x6A;
    pub const VK_ADD: u16 = 0x6B;
    pub const VK_SUBTRACT: u16 = 0x6D;
    pub const VK_DIVIDE: u16 = 0x6F;
    pub const VK_F1: u16 = 0x70;
    pub const VK_F4: u16 = 0x73;
    pub const VK_F11: u16 = 0x7A;
    pub const VK_F12: u16 = 0x7B;
    pub const VK_LSHIFT: u16 = 0xA0;
    pub const VK_RSHIFT: u16 = 0xA1;
    pub const VK_LCONTROL: u16 = 0xA2;
    pub const VK_RCONTROL: u16 = 0xA3;
    pub const VK_LMENU: u16 = 0xA4;
    pub const VK_RMENU: u16 = 0xA5;
    pub const VK_OEM_1: u16 = 0xBA;
    pub const VK_OEM_PLUS: u16 = 0xBB;
    pub const VK_OEM_COMMA: u16 = 0xBC;
    pub const VK_OEM_MINUS: u16 = 0xBD;
    pub const VK_OEM_PERIOD: u16 = 0xBE;
    pub const VK_OEM_2: u16 = 0xBF;
    pub const VK_OEM_3: u16 = 0xC0;
    pub const VK_OEM_4: u16 = 0xDB;
    pub const VK_OEM_5: u16 = 0xDC;
    pub const VK_OEM_6: u16 = 0xDD;
    pub const VK_OEM_7: u16 = 0xDE;
}

use self::vk::*;

use crate::i18n::UiLanguage;

/// Single key chord stored as a Windows virtual-key code plus modifier flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl KeyCombo {
    pub const fn bare(vk: u16) -> Self {
        Self {
            vk,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    pub const fn ctrl(vk: u16) -> Self {
        Self {
            vk,
            ctrl: true,
            shift: false,
            alt: false,
        }
    }

    pub const fn shift(vk: u16) -> Self {
        Self {
            vk,
            ctrl: false,
            shift: true,
            alt: false,
        }
    }

    pub const fn ctrl_shift(vk: u16) -> Self {
        Self {
            vk,
            ctrl: true,
            shift: true,
            alt: false,
        }
    }

    pub const fn from_parts(vk: u16, modifiers: [bool; 3]) -> Self {
        Self {
            vk,
            ctrl: modifiers[1],
            shift: modifiers[0],
            alt: modifiers[2],
        }
    }

    pub const fn matches(self, vk: u16, modifiers: [bool; 3]) -> bool {
        self.vk == vk
            && self.shift == modifiers[0]
            && self.ctrl == modifiers[1]
            && self.alt == modifiers[2]
    }

    pub fn display_label(self) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        parts.push(vk_display_name(self.vk));
        parts.join("+")
    }

    pub fn parse_str(text: &str) -> Option<Self> {
        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut key_token = None;

        for raw in text.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                return None;
            }
            if token.eq_ignore_ascii_case("ctrl") || token.eq_ignore_ascii_case("control") {
                ctrl = true;
            } else if token.eq_ignore_ascii_case("shift") {
                shift = true;
            } else if token.eq_ignore_ascii_case("alt") {
                alt = true;
            } else if key_token.is_none() {
                key_token = Some(token);
            } else {
                return None;
            }
        }

        let vk = parse_vk_name(key_token?)?;
        let combo = Self {
            vk,
            ctrl,
            shift,
            alt,
        };
        is_valid_key_combo(combo).then_some(combo)
    }
}

impl fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_label())
    }
}

impl Serialize for KeyCombo {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.display_label())
    }
}

impl<'de> Deserialize<'de> for KeyCombo {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse_str(&raw).ok_or_else(|| D::Error::custom(format!("invalid keybind: {raw}")))
    }
}

/// Logical category shown in the Controls shortcut editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShortcutGroup {
    Camera,
    FileHistory,
    Panels,
    ToolsSnap,
    ViewSystem,
}

impl ShortcutGroup {
    pub const ALL: [Self; 5] = [
        Self::Camera,
        Self::FileHistory,
        Self::Panels,
        Self::ToolsSnap,
        Self::ViewSystem,
    ];

    pub fn label(self, lang: UiLanguage) -> &'static str {
        let key = match self {
            Self::Camera => "shortcut.group.camera",
            Self::FileHistory => "shortcut.group.file_history",
            Self::Panels => "shortcut.group.panels",
            Self::ToolsSnap => "shortcut.group.tools_snap",
            Self::ViewSystem => "shortcut.group.view_system",
        };
        lang.t(key)
    }
}

/// All user-customizable keyboard actions across camera, file/history, panels, tools, and view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAction {
    CameraForward,
    CameraBackward,
    CameraLeft,
    CameraRight,
    CameraUp,
    CameraDown,
    NewPreset,
    OpenPresets,
    SavePreset,
    SavePresetAs,
    Undo,
    Redo,
    CopySelection,
    PasteSelection,
    SelectAll,
    OpenSettings,
    TogglePresetsDrawer,
    ToggleCatalogDrawer,
    FocusCatalogSearch,
    ToggleOutlinerDrawer,
    ToggleFixturesDrawer,
    ToggleRenderDrawer,
    ToolToggleGizmo,
    ToolMove,
    ToolRotate,
    ToggleCoordSpace,
    ToggleGridSnap,
    ToggleAngleSnap,
    ToggleFreeFloat,
    RotateCw,
    FocusSelection,
    DuplicateSelection,
    GroupSelection,
    UngroupSelection,
    DeleteSelection,
    ToggleUiMode,
    ToggleFullscreen,
    CaptureScreenshot,
    ToggleAtmosphereLights,
    CycleTimePreset,
    TimeEarlier,
    TimeLater,
    /// Opens the controls cheat sheet. Listed last so a key a user already
    /// bound elsewhere keeps working when this default is filled in.
    ShowControls,
}

impl ShortcutAction {
    pub const ALL: [Self; 43] = [
        Self::CameraForward,
        Self::CameraBackward,
        Self::CameraLeft,
        Self::CameraRight,
        Self::CameraUp,
        Self::CameraDown,
        Self::NewPreset,
        Self::OpenPresets,
        Self::SavePreset,
        Self::SavePresetAs,
        Self::Undo,
        Self::Redo,
        Self::CopySelection,
        Self::PasteSelection,
        Self::SelectAll,
        Self::OpenSettings,
        Self::TogglePresetsDrawer,
        Self::ToggleCatalogDrawer,
        Self::FocusCatalogSearch,
        Self::ToggleOutlinerDrawer,
        Self::ToggleFixturesDrawer,
        Self::ToggleRenderDrawer,
        Self::ToolToggleGizmo,
        Self::ToolMove,
        Self::ToolRotate,
        Self::ToggleCoordSpace,
        Self::ToggleGridSnap,
        Self::ToggleAngleSnap,
        Self::ToggleFreeFloat,
        Self::RotateCw,
        Self::FocusSelection,
        Self::DuplicateSelection,
        Self::GroupSelection,
        Self::UngroupSelection,
        Self::DeleteSelection,
        Self::ToggleUiMode,
        Self::ToggleFullscreen,
        Self::CaptureScreenshot,
        Self::ToggleAtmosphereLights,
        Self::CycleTimePreset,
        Self::TimeEarlier,
        Self::TimeLater,
        Self::ShowControls,
    ];

    pub const fn group(self) -> ShortcutGroup {
        match self {
            Self::CameraForward
            | Self::CameraBackward
            | Self::CameraLeft
            | Self::CameraRight
            | Self::CameraUp
            | Self::CameraDown => ShortcutGroup::Camera,
            Self::NewPreset
            | Self::OpenPresets
            | Self::SavePreset
            | Self::SavePresetAs
            | Self::Undo
            | Self::Redo
            | Self::CopySelection
            | Self::PasteSelection
            | Self::SelectAll
            | Self::OpenSettings => ShortcutGroup::FileHistory,
            Self::TogglePresetsDrawer
            | Self::ToggleCatalogDrawer
            | Self::FocusCatalogSearch
            | Self::ToggleOutlinerDrawer
            | Self::ToggleFixturesDrawer
            | Self::ToggleRenderDrawer => ShortcutGroup::Panels,
            Self::ToolToggleGizmo
            | Self::ToolMove
            | Self::ToolRotate
            | Self::ToggleCoordSpace
            | Self::ToggleGridSnap
            | Self::ToggleAngleSnap
            | Self::ToggleFreeFloat
            | Self::RotateCw
            | Self::FocusSelection
            | Self::DuplicateSelection
            | Self::GroupSelection
            | Self::UngroupSelection
            | Self::DeleteSelection => ShortcutGroup::ToolsSnap,
            Self::ToggleUiMode
            | Self::ToggleFullscreen
            | Self::CaptureScreenshot
            | Self::ToggleAtmosphereLights
            | Self::CycleTimePreset
            | Self::TimeEarlier
            | Self::TimeLater
            | Self::ShowControls => ShortcutGroup::ViewSystem,
        }
    }

    /// Movement keys are held continuously (including with Shift for sprint), so they bind a bare VK.
    pub const fn allows_modifiers(self) -> bool {
        !matches!(
            self,
            Self::CameraForward
                | Self::CameraBackward
                | Self::CameraLeft
                | Self::CameraRight
                | Self::CameraUp
                | Self::CameraDown
        )
    }

    pub const fn default_combo(self) -> KeyCombo {
        match self {
            Self::CameraForward => KeyCombo::bare(b'W' as u16),
            Self::CameraBackward => KeyCombo::bare(b'S' as u16),
            Self::CameraLeft => KeyCombo::bare(b'A' as u16),
            Self::CameraRight => KeyCombo::bare(b'D' as u16),
            Self::CameraUp => KeyCombo::bare(b'E' as u16),
            Self::CameraDown => KeyCombo::bare(b'Q' as u16),
            Self::NewPreset => KeyCombo::ctrl(b'N' as u16),
            Self::OpenPresets => KeyCombo::ctrl(b'O' as u16),
            Self::SavePreset => KeyCombo::ctrl(b'S' as u16),
            Self::SavePresetAs => KeyCombo::ctrl_shift(b'S' as u16),
            Self::Undo => KeyCombo::ctrl(b'Z' as u16),
            Self::Redo => KeyCombo::ctrl_shift(b'Z' as u16),
            Self::CopySelection => KeyCombo::ctrl(b'C' as u16),
            Self::PasteSelection => KeyCombo::ctrl(b'V' as u16),
            Self::SelectAll => KeyCombo::ctrl(b'A' as u16),
            Self::OpenSettings => KeyCombo::ctrl(VK_OEM_COMMA),
            Self::TogglePresetsDrawer => KeyCombo::ctrl(b'1' as u16),
            Self::ToggleCatalogDrawer => KeyCombo::ctrl(b'2' as u16),
            Self::FocusCatalogSearch => KeyCombo::ctrl(b'F' as u16),
            Self::ToggleOutlinerDrawer => KeyCombo::ctrl(b'3' as u16),
            Self::ToggleFixturesDrawer => KeyCombo::ctrl(b'4' as u16),
            Self::ToggleRenderDrawer => KeyCombo::ctrl(b'5' as u16),
            Self::ToolToggleGizmo => KeyCombo::bare(b'1' as u16),
            Self::ToolMove => KeyCombo::bare(b'2' as u16),
            Self::ToolRotate => KeyCombo::bare(b'3' as u16),
            Self::ToggleCoordSpace => KeyCombo::bare(b'X' as u16),
            Self::ToggleGridSnap => KeyCombo::bare(b'G' as u16),
            Self::ToggleAngleSnap => KeyCombo::shift(b'G' as u16),
            Self::ToggleFreeFloat => KeyCombo::bare(b'V' as u16),
            Self::RotateCw => KeyCombo::bare(b'R' as u16),
            Self::FocusSelection => KeyCombo::bare(b'F' as u16),
            Self::DuplicateSelection => KeyCombo::ctrl(b'D' as u16),
            Self::GroupSelection => KeyCombo::ctrl(b'G' as u16),
            Self::UngroupSelection => KeyCombo::ctrl_shift(b'G' as u16),
            Self::DeleteSelection => KeyCombo::bare(VK_DELETE),
            Self::ToggleUiMode => KeyCombo::bare(VK_TAB),
            Self::ToggleFullscreen => KeyCombo::bare(VK_F11),
            Self::CaptureScreenshot => KeyCombo::bare(VK_F12),
            Self::ToggleAtmosphereLights => KeyCombo::bare(b'L' as u16),
            Self::CycleTimePreset => KeyCombo::bare(b'T' as u16),
            Self::TimeEarlier => KeyCombo::bare(VK_OEM_4),
            Self::TimeLater => KeyCombo::bare(VK_OEM_6),
            Self::ShowControls => KeyCombo::bare(VK_F1),
        }
    }

    pub fn label(self, lang: UiLanguage) -> &'static str {
        let key = match self {
            Self::CameraForward => "shortcut.action.camera_forward",
            Self::CameraBackward => "shortcut.action.camera_backward",
            Self::CameraLeft => "shortcut.action.camera_left",
            Self::CameraRight => "shortcut.action.camera_right",
            Self::CameraUp => "shortcut.action.camera_up",
            Self::CameraDown => "shortcut.action.camera_down",
            Self::NewPreset => "shortcut.action.new_preset",
            Self::OpenPresets => "shortcut.action.open_presets",
            Self::SavePreset => "shortcut.action.save_preset",
            Self::SavePresetAs => "shortcut.action.save_preset_as",
            Self::Undo => "shortcut.action.undo",
            Self::Redo => "shortcut.action.redo",
            Self::CopySelection => "shortcut.action.copy_selection",
            Self::PasteSelection => "shortcut.action.paste_selection",
            Self::SelectAll => "shortcut.action.select_all",
            Self::OpenSettings => "shortcut.action.open_settings",
            Self::TogglePresetsDrawer => "shortcut.action.toggle_presets_drawer",
            Self::ToggleCatalogDrawer => "shortcut.action.toggle_catalog_drawer",
            Self::FocusCatalogSearch => "shortcut.action.focus_catalog_search",
            Self::ToggleOutlinerDrawer => "shortcut.action.toggle_outliner_drawer",
            Self::ToggleFixturesDrawer => "shortcut.action.toggle_fixtures_drawer",
            Self::ToggleRenderDrawer => "shortcut.action.toggle_render_drawer",
            Self::ToolToggleGizmo => "shortcut.action.tool_toggle_gizmo",
            Self::ToolMove => "shortcut.action.tool_move",
            Self::ToolRotate => "shortcut.action.tool_rotate",
            Self::ToggleCoordSpace => "shortcut.action.toggle_coord_space",
            Self::ToggleGridSnap => "shortcut.action.toggle_grid_snap",
            Self::ToggleAngleSnap => "shortcut.action.toggle_angle_snap",
            Self::ToggleFreeFloat => "shortcut.action.toggle_free_float",
            Self::RotateCw => "shortcut.action.rotate_cw",
            Self::FocusSelection => "shortcut.action.focus_selection",
            Self::DuplicateSelection => "shortcut.action.duplicate_selection",
            Self::GroupSelection => "shortcut.action.group_selection",
            Self::UngroupSelection => "shortcut.action.ungroup_selection",
            Self::DeleteSelection => "shortcut.action.delete_selection",
            Self::ToggleUiMode => "shortcut.action.toggle_ui_mode",
            Self::ToggleFullscreen => "shortcut.action.toggle_fullscreen",
            Self::CaptureScreenshot => "shortcut.action.capture_screenshot",
            Self::ToggleAtmosphereLights => "shortcut.action.toggle_atmosphere_lights",
            Self::CycleTimePreset => "shortcut.action.cycle_time_preset",
            Self::TimeEarlier => "shortcut.action.time_earlier",
            Self::TimeLater => "shortcut.action.time_later",
            Self::ShowControls => "shortcut.action.show_controls",
        };
        lang.t(key)
    }
}

/// Camera movement VK set derived from active [`KeyBindings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraKeySet {
    pub forward: Option<u16>,
    pub backward: Option<u16>,
    pub left: Option<u16>,
    pub right: Option<u16>,
    pub up: Option<u16>,
    pub down: Option<u16>,
    pub allow_space_up: bool,
    pub allow_c_down: bool,
}

/// Outcome of binding a new [`KeyCombo`] to a target [`ShortcutAction`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebindOutcome {
    Bound {
        combo: KeyCombo,
        moved_from: Option<ShortcutAction>,
        swapped: bool,
    },
    RejectedModifierRequired,
    RejectedReserved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct KeyBindings {
    pub bindings: BTreeMap<ShortcutAction, Option<KeyCombo>>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        let mut bindings = BTreeMap::new();
        for action in ShortcutAction::ALL {
            bindings.insert(action, Some(action.default_combo()));
        }
        Self { bindings }
    }
}

impl<'de> Deserialize<'de> for KeyBindings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct RawKeyBindings {
            #[serde(default)]
            bindings: BTreeMap<ShortcutAction, Option<KeyCombo>>,
        }

        let raw = RawKeyBindings::deserialize(deserializer)?;
        Ok(Self {
            bindings: raw.bindings,
        }
        .sanitized())
    }
}

impl KeyBindings {
    pub fn combo(&self, action: ShortcutAction) -> Option<KeyCombo> {
        self.bindings
            .get(&action)
            .copied()
            .unwrap_or_else(|| Some(action.default_combo()))
    }

    pub fn label(&self, action: ShortcutAction) -> String {
        self.combo(action)
            .map(|c| c.display_label())
            .unwrap_or_default()
    }

    /// Formats `label (Key)` when bound, or just `label` when unbound.
    pub fn hint_suffix(&self, action: ShortcutAction, label: &str) -> String {
        let key = self.label(action);
        if key.is_empty() {
            label.to_string()
        } else {
            format!("{label} ({key})")
        }
    }

    /// Formats `action_a` and `action_b` as `KeyA / KeyB` (omitting unbound entries).
    pub fn joined_pair(&self, a: ShortcutAction, b: ShortcutAction) -> String {
        match (self.combo(a), self.combo(b)) {
            (Some(ka), Some(kb)) if ka != kb => {
                format!("{} / {}", ka.display_label(), kb.display_label())
            }
            (Some(ka), _) => ka.display_label(),
            (_, Some(kb)) => kb.display_label(),
            (None, None) => String::new(),
        }
    }

    pub fn matches(&self, action: ShortcutAction, vk: u16, modifiers: [bool; 3]) -> bool {
        self.combo(action)
            .is_some_and(|combo| combo.matches(vk, modifiers))
    }

    /// Matches actions triggered while Shift modifies direction (e.g., RotateCw / RotateCcw).
    pub fn matches_ignoring_shift(
        &self,
        action: ShortcutAction,
        vk: u16,
        modifiers: [bool; 3],
    ) -> bool {
        self.combo(action).is_some_and(|combo| {
            combo.vk == vk && combo.ctrl == modifiers[1] && combo.alt == modifiers[2]
        })
    }

    pub fn camera_keys(&self) -> CameraKeySet {
        CameraKeySet {
            forward: self.combo(ShortcutAction::CameraForward).map(|c| c.vk),
            backward: self.combo(ShortcutAction::CameraBackward).map(|c| c.vk),
            left: self.combo(ShortcutAction::CameraLeft).map(|c| c.vk),
            right: self.combo(ShortcutAction::CameraRight).map(|c| c.vk),
            up: self.combo(ShortcutAction::CameraUp).map(|c| c.vk),
            down: self.combo(ShortcutAction::CameraDown).map(|c| c.vk),
            allow_space_up: !self.uses_bare_vk(VK_SPACE, ShortcutAction::CameraUp),
            allow_c_down: !self.uses_bare_vk(b'C' as u16, ShortcutAction::CameraDown),
        }
    }

    fn uses_bare_vk(&self, vk: u16, ignored_action: ShortcutAction) -> bool {
        let bare = KeyCombo::bare(vk);
        ShortcutAction::ALL
            .into_iter()
            .any(|action| action != ignored_action && self.combo(action) == Some(bare))
    }

    pub fn assign(&mut self, action: ShortcutAction, raw_combo: KeyCombo) -> RebindOutcome {
        let combo = if action.allows_modifiers() {
            raw_combo
        } else {
            if raw_combo.ctrl || raw_combo.shift || raw_combo.alt {
                return RebindOutcome::RejectedModifierRequired;
            }
            KeyCombo::bare(raw_combo.vk)
        };

        if !is_valid_key_combo(combo) {
            return RebindOutcome::RejectedReserved;
        }

        let previous = self.combo(action);
        if previous == Some(combo) {
            return RebindOutcome::Bound {
                combo,
                moved_from: None,
                swapped: false,
            };
        }

        let conflict = self.find_conflict(action, combo);
        let mut swapped = false;
        if let Some(other) = conflict {
            if let Some(prev) = previous
                && (other.allows_modifiers() || (!prev.ctrl && !prev.shift && !prev.alt))
            {
                self.bindings.insert(other, Some(prev));
                swapped = true;
            } else {
                self.bindings.insert(other, None);
            }
        }
        self.bindings.insert(action, Some(combo));
        RebindOutcome::Bound {
            combo,
            moved_from: conflict,
            swapped,
        }
    }

    pub fn reset_action(&mut self, action: ShortcutAction) -> KeyCombo {
        let default_combo = action.default_combo();
        let _ = self.assign(action, default_combo);
        default_combo
    }

    pub fn clear_action(&mut self, action: ShortcutAction) {
        self.bindings.insert(action, None);
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    pub fn sanitized(mut self) -> Self {
        let mut normalized = BTreeMap::new();
        for action in ShortcutAction::ALL {
            let entry = match self.bindings.remove(&action) {
                Some(Some(mut combo)) => {
                    if !action.allows_modifiers() {
                        combo.ctrl = false;
                        combo.shift = false;
                        combo.alt = false;
                    }
                    is_valid_key_combo(combo).then_some(combo)
                }
                Some(None) => None,
                None => Some(action.default_combo()),
            };
            normalized.insert(action, entry);
        }

        let mut seen = Vec::<(ShortcutAction, KeyCombo)>::new();
        for action in ShortcutAction::ALL {
            let Some(combo) = normalized.get(&action).copied().flatten() else {
                continue;
            };
            if seen.iter().any(|(_, existing)| *existing == combo) {
                normalized.insert(action, None);
            } else {
                seen.push((action, combo));
            }
        }

        Self {
            bindings: normalized,
        }
    }

    fn find_conflict(&self, target: ShortcutAction, combo: KeyCombo) -> Option<ShortcutAction> {
        ShortcutAction::ALL
            .into_iter()
            .find(|&other| other != target && self.combo(other) == Some(combo))
    }
}

pub fn is_modifier_vk(vk: u16) -> bool {
    matches!(
        vk,
        x if x == VK_SHIFT
            || x == VK_LSHIFT
            || x == VK_RSHIFT
            || x == VK_CONTROL
            || x == VK_LCONTROL
            || x == VK_RCONTROL
            || x == VK_MENU
            || x == VK_LMENU
            || x == VK_RMENU
            || x == VK_LWIN
            || x == VK_RWIN
    )
}

pub fn is_valid_key_combo(combo: KeyCombo) -> bool {
    if is_modifier_vk(combo.vk) || combo.vk == 0 {
        return false;
    }
    if combo.vk == VK_ESCAPE && !combo.ctrl && !combo.shift && !combo.alt {
        return false;
    }
    if combo.alt && (combo.vk == VK_RETURN || combo.vk == VK_F4) {
        return false;
    }
    vk_display_name_opt(combo.vk).is_some()
}

pub fn vk_display_name(vk: u16) -> String {
    vk_display_name_opt(vk)
        .map(str::to_string)
        .unwrap_or_else(|| format!("0x{vk:02X}"))
}

const NAMED_VK_LABELS: [(u16, &str); 30] = [
    (VK_SPACE, "Space"),
    (VK_TAB, "Tab"),
    (VK_RETURN, "Enter"),
    (VK_BACK, "Backspace"),
    (VK_INSERT, "Ins"),
    (VK_DELETE, "Del"),
    (VK_HOME, "Home"),
    (VK_END, "End"),
    (VK_PRIOR, "PgUp"),
    (VK_NEXT, "PgDn"),
    (VK_LEFT, "Left"),
    (VK_UP, "Up"),
    (VK_RIGHT, "Right"),
    (VK_DOWN, "Down"),
    (VK_ESCAPE, "Esc"),
    (VK_OEM_PLUS, "="),
    (VK_OEM_COMMA, ","),
    (VK_OEM_MINUS, "-"),
    (VK_OEM_PERIOD, "."),
    (VK_OEM_1, ";"),
    (VK_OEM_2, "/"),
    (VK_OEM_3, "`"),
    (VK_OEM_4, "["),
    (VK_OEM_5, "\\"),
    (VK_OEM_6, "]"),
    (VK_OEM_7, "'"),
    (VK_ADD, "Num+"),
    (VK_SUBTRACT, "Num-"),
    (VK_MULTIPLY, "Num*"),
    (VK_DIVIDE, "Num/"),
];

fn vk_display_name_opt(vk: u16) -> Option<&'static str> {
    if (b'A' as u16..=b'Z' as u16).contains(&vk) {
        const LETTERS: [&str; 26] = [
            "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q",
            "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
        ];
        return Some(LETTERS[(vk - b'A' as u16) as usize]);
    }
    if (b'0' as u16..=b'9' as u16).contains(&vk) {
        const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        return Some(DIGITS[(vk - b'0' as u16) as usize]);
    }
    if (VK_F1..=VK_F12).contains(&vk) {
        const FKEYS: [&str; 12] = [
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        ];
        return Some(FKEYS[(vk - VK_F1) as usize]);
    }
    if (VK_NUMPAD0..=VK_NUMPAD9).contains(&vk) {
        const NUMS: [&str; 10] = [
            "Num0", "Num1", "Num2", "Num3", "Num4", "Num5", "Num6", "Num7", "Num8", "Num9",
        ];
        return Some(NUMS[(vk - VK_NUMPAD0) as usize]);
    }
    NAMED_VK_LABELS
        .iter()
        .find_map(|&(code, label)| (code == vk).then_some(label))
}

fn parse_vk_name(name: &str) -> Option<u16> {
    if name.len() == 1 {
        let ch = name.as_bytes()[0];
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_uppercase() as u16);
        }
        if ch.is_ascii_digit() {
            return Some(ch as u16);
        }
    }
    if let Some(rest) = name.strip_prefix('F').or_else(|| name.strip_prefix('f'))
        && let Ok(n) = rest.parse::<u16>()
        && (1..=12).contains(&n)
    {
        return Some(VK_F1 + n - 1);
    }
    if let Some(rest) = name
        .strip_prefix("Num")
        .or_else(|| name.strip_prefix("num"))
        && rest.len() == 1
    {
        let ch = rest.as_bytes()[0];
        if ch.is_ascii_digit() {
            return Some(VK_NUMPAD0 + (ch - b'0') as u16);
        }
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "space" => VK_SPACE,
        "tab" => VK_TAB,
        "enter" | "return" => VK_RETURN,
        "backspace" | "back" => VK_BACK,
        "ins" | "insert" => VK_INSERT,
        "del" | "delete" => VK_DELETE,
        "home" => VK_HOME,
        "end" => VK_END,
        "pgup" | "pageup" => VK_PRIOR,
        "pgdn" | "pagedown" => VK_NEXT,
        "left" => VK_LEFT,
        "up" => VK_UP,
        "right" => VK_RIGHT,
        "down" => VK_DOWN,
        "esc" | "escape" => VK_ESCAPE,
        "=" | "plus" | "equal" => VK_OEM_PLUS,
        "," | "comma" => VK_OEM_COMMA,
        "-" | "minus" => VK_OEM_MINUS,
        "." | "period" => VK_OEM_PERIOD,
        ";" | "semicolon" => VK_OEM_1,
        "/" | "slash" => VK_OEM_2,
        "`" | "grave" => VK_OEM_3,
        "[" | "lbracket" => VK_OEM_4,
        "\\" | "backslash" => VK_OEM_5,
        "]" | "rbracket" => VK_OEM_6,
        "'" | "quote" => VK_OEM_7,
        "num+" => VK_ADD,
        "num-" => VK_SUBTRACT,
        "num*" => VK_MULTIPLY,
        "num/" => VK_DIVIDE,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_combo_roundtrip_and_display_covers_oem_and_modifiers() {
        for combo in [
            KeyCombo::ctrl(VK_OEM_COMMA),
            KeyCombo::ctrl_shift(b'S' as u16),
            KeyCombo::shift(b'G' as u16),
            KeyCombo::bare(VK_DELETE),
            KeyCombo::bare(VK_OEM_4),
            KeyCombo::bare(VK_F11),
        ] {
            let formatted = combo.display_label();
            let parsed = KeyCombo::parse_str(&formatted).expect("formatted keycombo must parse");
            assert_eq!(parsed, combo);
        }
        assert_eq!(KeyCombo::ctrl(VK_OEM_COMMA).display_label(), "Ctrl+,");
        assert_eq!(KeyCombo::shift(b'G' as u16).display_label(), "Shift+G");
    }

    #[test]
    fn assign_swaps_conflicting_binding_and_rejects_reserved() {
        let mut kb = KeyBindings::default();
        let outcome = kb.assign(ShortcutAction::ToggleFreeFloat, KeyCombo::bare(b'R' as u16));
        assert_eq!(
            outcome,
            RebindOutcome::Bound {
                combo: KeyCombo::bare(b'R' as u16),
                moved_from: Some(ShortcutAction::RotateCw),
                swapped: true,
            }
        );
        assert_eq!(
            kb.combo(ShortcutAction::ToggleFreeFloat),
            Some(KeyCombo::bare(b'R' as u16))
        );
        assert_eq!(
            kb.combo(ShortcutAction::RotateCw),
            Some(KeyCombo::bare(b'V' as u16))
        );

        assert_eq!(
            kb.assign(ShortcutAction::CameraForward, KeyCombo::ctrl(b'W' as u16)),
            RebindOutcome::RejectedModifierRequired
        );
        assert_eq!(
            kb.assign(ShortcutAction::SavePreset, KeyCombo::bare(VK_ESCAPE)),
            RebindOutcome::RejectedReserved
        );
    }

    #[test]
    fn deserialize_missing_or_partial_keybinds_fills_defaults() {
        let empty: KeyBindings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, KeyBindings::default());

        let partial: KeyBindings =
            serde_json::from_str(r#"{"bindings":{"save_preset":"Ctrl+K","undo":null}}"#).unwrap();
        assert_eq!(
            partial.combo(ShortcutAction::SavePreset),
            Some(KeyCombo::ctrl(b'K' as u16))
        );
        assert_eq!(partial.combo(ShortcutAction::Undo), None);
        assert_eq!(
            partial.combo(ShortcutAction::OpenPresets),
            Some(KeyCombo::ctrl(b'O' as u16))
        );
        assert_eq!(
            ShortcutAction::Undo.default_combo(),
            KeyCombo::ctrl(b'Z' as u16)
        );
        assert_eq!(
            ShortcutAction::Redo.default_combo(),
            KeyCombo::ctrl_shift(b'Z' as u16)
        );
    }
}
