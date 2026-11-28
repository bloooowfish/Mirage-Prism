use std::collections::BTreeMap;
use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_ADD, VK_BACK, VK_CONTROL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F4,
    VK_F11, VK_F12, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MENU, VK_MULTIPLY, VK_NEXT, VK_NUMPAD0, VK_NUMPAD9, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4,
    VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR,
    VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE,
    VK_SUBTRACT, VK_TAB, VK_UP,
};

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

    pub const fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Camera => lang.pick("카메라 이동", "Camera Movement", "カメラ移動"),
            Self::FileHistory => lang.pick("파일 · 작업", "File & History", "ファイル・履歴"),
            Self::Panels => lang.pick("패널 열기/닫기", "Panels & Drawers", "パネル切替"),
            Self::ToolsSnap => lang.pick("편집 · 스냅", "Tools & Snap", "編集・スナップ"),
            Self::ViewSystem => lang.pick("보기 · 환경", "View & Atmosphere", "表示・環境"),
        }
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
}

impl ShortcutAction {
    pub const ALL: [Self; 42] = [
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
            | Self::TimeLater => ShortcutGroup::ViewSystem,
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
            Self::Redo => KeyCombo::ctrl(b'Y' as u16),
            Self::CopySelection => KeyCombo::ctrl(b'C' as u16),
            Self::PasteSelection => KeyCombo::ctrl(b'V' as u16),
            Self::SelectAll => KeyCombo::ctrl(b'A' as u16),
            Self::OpenSettings => KeyCombo::ctrl(VK_OEM_COMMA.0),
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
            Self::DeleteSelection => KeyCombo::bare(VK_DELETE.0),
            Self::ToggleUiMode => KeyCombo::bare(VK_TAB.0),
            Self::ToggleFullscreen => KeyCombo::bare(VK_F11.0),
            Self::CaptureScreenshot => KeyCombo::bare(VK_F12.0),
            Self::ToggleAtmosphereLights => KeyCombo::bare(b'L' as u16),
            Self::CycleTimePreset => KeyCombo::bare(b'T' as u16),
            Self::TimeEarlier => KeyCombo::bare(VK_OEM_4.0),
            Self::TimeLater => KeyCombo::bare(VK_OEM_6.0),
        }
    }

    pub const fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::CameraForward => lang.pick("앞으로 이동", "Move Forward", "前進"),
            Self::CameraBackward => lang.pick("뒤로 이동", "Move Backward", "後退"),
            Self::CameraLeft => lang.pick("왼쪽 이동", "Move Left", "左移動"),
            Self::CameraRight => lang.pick("오른쪽 이동", "Move Right", "右移動"),
            Self::CameraUp => lang.pick("위로 상승", "Move Up", "上昇"),
            Self::CameraDown => lang.pick("아래로 하강", "Move Down", "下降"),
            Self::NewPreset => lang.pick("새 프리셋", "New Preset", "新規プリセット"),
            Self::OpenPresets => lang.pick("프리셋 열기", "Open Presets", "プリセットを開く"),
            Self::SavePreset => lang.pick("프리셋 저장", "Save Preset", "プリセット保存"),
            Self::SavePresetAs => lang.pick("다른 이름으로 저장", "Save Preset As", "別名で保存"),
            Self::Undo => lang.pick("실행 취소", "Undo", "元に戻す"),
            Self::Redo => lang.pick("다시 실행", "Redo", "やり直す"),
            Self::CopySelection => lang.pick("선택 복사", "Copy Selection", "選択をコピー"),
            Self::PasteSelection => lang.pick("붙여넣기", "Paste", "貼り付け"),
            Self::SelectAll => lang.pick("전체 선택", "Select All", "すべて選択"),
            Self::OpenSettings => lang.pick("설정 열기", "Open Settings", "設定を開く"),
            Self::TogglePresetsDrawer => {
                lang.pick("프리셋 서랍", "Presets Drawer", "プリセット管理")
            }
            Self::ToggleCatalogDrawer => {
                lang.pick("가구 카탈로그", "Furniture Catalog", "家具カタログ")
            }
            Self::FocusCatalogSearch => lang.pick("카탈로그 검색", "Search Catalog", "家具検索"),
            Self::ToggleOutlinerDrawer => lang.pick("배치 목록", "Outliner", "配置リスト"),
            Self::ToggleFixturesDrawer => {
                lang.pick("내·외장재", "Fixtures & Renovation", "内装・外装")
            }
            Self::ToggleRenderDrawer => lang.pick(
                "씬 환경 · 조명",
                "Atmosphere & Lighting",
                "シーン環境・照明",
            ),
            Self::ToolToggleGizmo => {
                lang.pick("기즈모 표시/숨기기", "Toggle Gizmo", "ギズモ表示切替")
            }
            Self::ToolMove => lang.pick("이동 기즈모", "Move Gizmo", "移動ギズモ"),
            Self::ToolRotate => lang.pick("회전 기즈모", "Rotate Gizmo", "回転ギズモ"),
            Self::ToggleCoordSpace => lang.pick(
                "기즈모 이동 축 전환",
                "Gizmo Axis (World/Item)",
                "ギズモ移動軸切替",
            ),
            Self::ToggleGridSnap => lang.pick("격자 스냅 전환", "Toggle Grid Snap", "グリッド切替"),
            Self::ToggleAngleSnap => {
                lang.pick("각도 스냅 전환", "Toggle Angle Snap", "角度スナップ")
            }
            Self::ToggleFreeFloat => {
                lang.pick("표면스냅/자유부양", "Surface/Free Float", "表面/自由配置")
            }
            Self::RotateCw => lang.pick("각도 회전 스텝", "Rotate Step", "回転ステップ"),
            Self::FocusSelection => lang.pick("선택 가구 포커스", "Focus Selection", "選択へ移動"),
            Self::DuplicateSelection => lang.pick("선택 복제", "Duplicate Selection", "選択を複製"),
            Self::GroupSelection => lang.pick("그룹화", "Group Selection", "グループ化"),
            Self::UngroupSelection => lang.pick("그룹 해제", "Ungroup", "グループ解除"),
            Self::DeleteSelection => lang.pick("선택 삭제", "Delete Selection", "選択を削除"),
            Self::ToggleUiMode => lang.pick("UI 숨기기/편집", "Toggle Edit HUD", "UI表示切替"),
            Self::ToggleFullscreen => {
                lang.pick("전체화면 전환", "Toggle Fullscreen", "フルスクリーン")
            }
            Self::CaptureScreenshot => {
                lang.pick("스크린샷 촬영", "Take Screenshot", "スクリーンショット")
            }
            Self::ToggleAtmosphereLights => {
                lang.pick("실내 창문/조명 전환", "Toggle Room Lights", "室内照明切替")
            }
            Self::CycleTimePreset => lang.pick("시간대 전환", "Cycle Time of Day", "時間帯切替"),
            Self::TimeEarlier => lang.pick("시간 앞당기기", "Time Earlier", "時間を戻す"),
            Self::TimeLater => lang.pick("시간 늦추기", "Time Later", "時間を進める"),
        }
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
            allow_space_up: !self.uses_bare_vk(VK_SPACE.0, ShortcutAction::CameraUp),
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
        x if x == VK_SHIFT.0
            || x == VK_LSHIFT.0
            || x == VK_RSHIFT.0
            || x == VK_CONTROL.0
            || x == VK_LCONTROL.0
            || x == VK_RCONTROL.0
            || x == VK_MENU.0
            || x == VK_LMENU.0
            || x == VK_RMENU.0
            || x == VK_LWIN.0
            || x == VK_RWIN.0
    )
}

pub fn is_valid_key_combo(combo: KeyCombo) -> bool {
    if is_modifier_vk(combo.vk) || combo.vk == 0 {
        return false;
    }
    if combo.vk == VK_ESCAPE.0 && !combo.ctrl && !combo.shift && !combo.alt {
        return false;
    }
    if combo.alt && (combo.vk == VK_RETURN.0 || combo.vk == VK_F4.0) {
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
    (VK_SPACE.0, "Space"),
    (VK_TAB.0, "Tab"),
    (VK_RETURN.0, "Enter"),
    (VK_BACK.0, "Backspace"),
    (VK_INSERT.0, "Ins"),
    (VK_DELETE.0, "Del"),
    (VK_HOME.0, "Home"),
    (VK_END.0, "End"),
    (VK_PRIOR.0, "PgUp"),
    (VK_NEXT.0, "PgDn"),
    (VK_LEFT.0, "Left"),
    (VK_UP.0, "Up"),
    (VK_RIGHT.0, "Right"),
    (VK_DOWN.0, "Down"),
    (VK_ESCAPE.0, "Esc"),
    (VK_OEM_PLUS.0, "="),
    (VK_OEM_COMMA.0, ","),
    (VK_OEM_MINUS.0, "-"),
    (VK_OEM_PERIOD.0, "."),
    (VK_OEM_1.0, ";"),
    (VK_OEM_2.0, "/"),
    (VK_OEM_3.0, "`"),
    (VK_OEM_4.0, "["),
    (VK_OEM_5.0, "\\"),
    (VK_OEM_6.0, "]"),
    (VK_OEM_7.0, "'"),
    (VK_ADD.0, "Num+"),
    (VK_SUBTRACT.0, "Num-"),
    (VK_MULTIPLY.0, "Num*"),
    (VK_DIVIDE.0, "Num/"),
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
    if (VK_F1.0..=VK_F12.0).contains(&vk) {
        const FKEYS: [&str; 12] = [
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        ];
        return Some(FKEYS[(vk - VK_F1.0) as usize]);
    }
    if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&vk) {
        const NUMS: [&str; 10] = [
            "Num0", "Num1", "Num2", "Num3", "Num4", "Num5", "Num6", "Num7", "Num8", "Num9",
        ];
        return Some(NUMS[(vk - VK_NUMPAD0.0) as usize]);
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
        return Some(VK_F1.0 + n - 1);
    }
    if let Some(rest) = name
        .strip_prefix("Num")
        .or_else(|| name.strip_prefix("num"))
        && rest.len() == 1
    {
        let ch = rest.as_bytes()[0];
        if ch.is_ascii_digit() {
            return Some(VK_NUMPAD0.0 + (ch - b'0') as u16);
        }
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "space" => VK_SPACE.0,
        "tab" => VK_TAB.0,
        "enter" | "return" => VK_RETURN.0,
        "backspace" | "back" => VK_BACK.0,
        "ins" | "insert" => VK_INSERT.0,
        "del" | "delete" => VK_DELETE.0,
        "home" => VK_HOME.0,
        "end" => VK_END.0,
        "pgup" | "pageup" => VK_PRIOR.0,
        "pgdn" | "pagedown" => VK_NEXT.0,
        "left" => VK_LEFT.0,
        "up" => VK_UP.0,
        "right" => VK_RIGHT.0,
        "down" => VK_DOWN.0,
        "esc" | "escape" => VK_ESCAPE.0,
        "=" | "plus" | "equal" => VK_OEM_PLUS.0,
        "," | "comma" => VK_OEM_COMMA.0,
        "-" | "minus" => VK_OEM_MINUS.0,
        "." | "period" => VK_OEM_PERIOD.0,
        ";" | "semicolon" => VK_OEM_1.0,
        "/" | "slash" => VK_OEM_2.0,
        "`" | "grave" => VK_OEM_3.0,
        "[" | "lbracket" => VK_OEM_4.0,
        "\\" | "backslash" => VK_OEM_5.0,
        "]" | "rbracket" => VK_OEM_6.0,
        "'" | "quote" => VK_OEM_7.0,
        "num+" => VK_ADD.0,
        "num-" => VK_SUBTRACT.0,
        "num*" => VK_MULTIPLY.0,
        "num/" => VK_DIVIDE.0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_combo_roundtrip_and_display_covers_oem_and_modifiers() {
        for combo in [
            KeyCombo::ctrl(VK_OEM_COMMA.0),
            KeyCombo::ctrl_shift(b'S' as u16),
            KeyCombo::shift(b'G' as u16),
            KeyCombo::bare(VK_DELETE.0),
            KeyCombo::bare(VK_OEM_4.0),
            KeyCombo::bare(VK_F11.0),
        ] {
            let formatted = combo.display_label();
            let parsed = KeyCombo::parse_str(&formatted).expect("formatted keycombo must parse");
            assert_eq!(parsed, combo);
        }
        assert_eq!(KeyCombo::ctrl(VK_OEM_COMMA.0).display_label(), "Ctrl+,");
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
            kb.assign(ShortcutAction::SavePreset, KeyCombo::bare(VK_ESCAPE.0)),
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
    }
}
