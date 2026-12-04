use crate::assets::exd_fast::ExhLang;
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorSurroundings, GroupId, HouseSize, HousingDistrict, ObjectId,
    ZoneScope,
};
use crate::i18n::UiLanguage;
use crate::model::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::settings::WheelMode;
use mirage_housing::editor::document::{PresetId, Transform3D};
use mirage_housing::editor::modes::{EditTool, WorkspaceMode};
use mirage_housing::editor::selection::SelectionMode;
use mirage_housing::editor::transforms::{
    AlignMode, Axis, CoordSpace, RotationPivot, SnapSettings,
};

use super::{PendingUnsavedAction, ShoppingListFormat};

#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceCmd {
    SetWorkspaceMode(WorkspaceMode),
    SetTool(EditTool),
    SetCoordSpace(CoordSpace),
    SetSnapSettings(SnapSettings),
    SetActiveScope(ZoneScope),
    SetShowLightHelpers(bool),
    SetShowSnapGrid(bool),
    SetShowValidationHighlights(bool),
    SetAutoAttachWallMounted(bool),
    Undo,
    Redo,
    UndoSteps(usize),
    RedoSteps(usize),
    /// Close the status toast on screen (next queued one shows).
    DismissToast,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingsCmd {
    SetUiScale(Option<f32>),
    SetUiLanguage(UiLanguage),
    SetWheelMode(WheelMode),
    /// The first-run controls card was closed; remember it.
    DismissControlsHint,
    SetKeyBinding(crate::keybinds::ShortcutAction, crate::keybinds::KeyCombo),
    ResetKeyBinding(crate::keybinds::ShortcutAction),
    ClearKeyBinding(crate::keybinds::ShortcutAction),
    ResetAllKeyBindings,
    PickGameInstallDir,
    PickExtraGameDir,
    RemoveExtraGameDir(std::path::PathBuf),
    PreviewFfxivCfgPath(std::path::PathBuf),
    PickFfxivCfgFile,
    ApplyFfxivCfgImport {
        include_display: bool,
    },
    CancelFfxivCfgImport,
    OpenLogsFolder,
    OpenShaderCacheFolder,
    OpenFontsFolder,
    OpenFontDownloadPage(UiLanguage),
    OpenFeedbackPage,
    ClearShaderCache,
    SetVerboseLogging(bool),
    RestartApp,
    ResetAppSettings,
    RequestExitApp,
    ConfirmQuitApp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetCmd {
    CreateBlankPreset {
        name: String,
        size: HouseSize,
        district: HousingDistrict,
        renovation_row_id: u16,
    },
    OpenPreset(PresetId),
    SavePreset,
    SavePresetAs {
        new_name: String,
    },
    DuplicatePreset(PresetId),
    RenamePreset {
        id: PresetId,
        new_name: String,
    },
    SoftDeletePreset(PresetId),
    RestoreTrashEntry {
        size: HouseSize,
        file_name: String,
    },
    PurgeTrashEntry {
        size: HouseSize,
        file_name: String,
    },
    EmptyTrash,
    ImportJsonFile,
    ExportJsonFile {
        preset_id: Option<PresetId>,
    },
    ExportShoppingList {
        format: ShoppingListFormat,
    },
    ResolveUnsaved {
        action: PendingUnsavedAction,
        save_first: bool,
    },
    RestoreRecovery(PresetId),
    DiscardRecovery(PresetId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogCmd {
    SetCatalogLanguage(ExhLang),
    RetryCatalogLoad,
    ArmPlacementGhost {
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
    },
    CancelPlacementGhost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesignCmd {
    SaveCustomDesign { name: String },
    ImportCustomDesigns,
    OverwriteCustomDesign(PresetId),
    RenameCustomDesign { id: PresetId, new_name: String },
    DeleteCustomDesign(PresetId),
    ArmDesignGhost(PresetId),
    OpenDesignTrashFolder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionCmd {
    SelectObjects {
        ids: Vec<ObjectId>,
        mode: SelectionMode,
        drill_down: bool,
    },
    ClearSelection,
    FocusSelected,
    FocusObject(ObjectId),
    ToggleObjectHidden {
        id: ObjectId,
        hidden: bool,
    },
    SetObjectsHidden {
        ids: Vec<ObjectId>,
        hidden: bool,
    },
    ToggleObjectLocked {
        id: ObjectId,
        locked: bool,
    },
    SetObjectsLocked {
        ids: Vec<ObjectId>,
        locked: bool,
    },
    UnhideAll,
    DeleteObjects(Vec<ObjectId>),
    DeleteSelected,
    DuplicateSelected,
    GroupSelected {
        name: String,
    },
    UngroupSelected,
    UngroupGroup(GroupId),
    ToggleGroupCollapsed {
        id: GroupId,
        collapsed: bool,
    },
    ToggleGroupHidden {
        id: GroupId,
        hidden: bool,
    },
    ToggleGroupLocked {
        id: GroupId,
        locked: bool,
    },
    SetObjectsVfxDisabled {
        ids: Vec<ObjectId>,
        vfx_disabled: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransformCmd {
    BeginTransformGesture {
        label: String,
    },
    PreviewTransformGesture {
        entries: Vec<(ObjectId, Transform3D)>,
    },
    CommitTransformGesture,
    CancelTransformGesture,
    SetObjectTransform {
        id: ObjectId,
        transform: Transform3D,
    },
    SetSelectedAxis {
        axis: Axis,
        value: f32,
    },
    SetSelectedYaw {
        yaw_rad: f32,
    },
    TranslateSelected {
        delta: [f32; 3],
        space: CoordSpace,
        merge: bool,
    },
    RotateSelected {
        delta_rad: f32,
        pivot: RotationPivot,
    },
    DropSelectedToFloor,
    AlignSelected {
        axis: Axis,
        mode: AlignMode,
    },
    DistributeSelected {
        axis: Axis,
    },
    MirrorSelected {
        axis: Axis,
        mirror_rotation: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum AppearanceCmd {
    DyeSelected {
        stain: u8,
    },
    SetObjectCustomData {
        id: ObjectId,
        material_item_key: u16,
        sgb_state: u8,
        object_data: Box<FurnitureObjectData>,
    },
    SetRenovation {
        renovation_row_id: u16,
    },
    SetShellSizeDistrict {
        size: HouseSize,
        district: HousingDistrict,
    },
    ConfirmHouseSizeReset {
        size: HouseSize,
        district: HousingDistrict,
    },
    SetInteriorFixtures {
        fixtures: Box<StoredHouseInterior>,
    },
    SetExteriorFixtures {
        fixtures: Box<StoredHouseExterior>,
    },
    SetExteriorEntrance {
        entrance: ExteriorEntrance,
    },
    SetExteriorSurroundings(ExteriorSurroundings),
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditorUiCommand {
    Workspace(WorkspaceCmd),
    Settings(SettingsCmd),
    Preset(PresetCmd),
    Catalog(CatalogCmd),
    Design(DesignCmd),
    Selection(SelectionCmd),
    Transform(TransformCmd),
    Appearance(AppearanceCmd),
}

impl EditorUiCommand {
    pub fn allowed_before_scene_ready(&self) -> bool {
        matches!(
            self,
            Self::Settings(
                SettingsCmd::RequestExitApp
                    | SettingsCmd::ConfirmQuitApp
                    | SettingsCmd::PickGameInstallDir
                    | SettingsCmd::PickExtraGameDir
                    | SettingsCmd::RemoveExtraGameDir(_)
                    | SettingsCmd::RestartApp
                    | SettingsCmd::OpenLogsFolder
                    | SettingsCmd::OpenShaderCacheFolder
                    | SettingsCmd::OpenFontsFolder
                    | SettingsCmd::OpenFontDownloadPage(_)
                    | SettingsCmd::OpenFeedbackPage
                    | SettingsCmd::ClearShaderCache
                    | SettingsCmd::SetVerboseLogging(_)
            ) | Self::Preset(
                PresetCmd::ResolveUnsaved {
                    action: PendingUnsavedAction::CloseApp,
                    ..
                } | PresetCmd::SavePreset
            )
        )
    }
}

impl From<WorkspaceCmd> for EditorUiCommand {
    fn from(cmd: WorkspaceCmd) -> Self {
        Self::Workspace(cmd)
    }
}

impl From<SettingsCmd> for EditorUiCommand {
    fn from(cmd: SettingsCmd) -> Self {
        Self::Settings(cmd)
    }
}

impl From<PresetCmd> for EditorUiCommand {
    fn from(cmd: PresetCmd) -> Self {
        Self::Preset(cmd)
    }
}

impl From<CatalogCmd> for EditorUiCommand {
    fn from(cmd: CatalogCmd) -> Self {
        Self::Catalog(cmd)
    }
}

impl From<DesignCmd> for EditorUiCommand {
    fn from(cmd: DesignCmd) -> Self {
        Self::Design(cmd)
    }
}

impl From<SelectionCmd> for EditorUiCommand {
    fn from(cmd: SelectionCmd) -> Self {
        Self::Selection(cmd)
    }
}

impl From<TransformCmd> for EditorUiCommand {
    fn from(cmd: TransformCmd) -> Self {
        Self::Transform(cmd)
    }
}

impl From<AppearanceCmd> for EditorUiCommand {
    fn from(cmd: AppearanceCmd) -> Self {
        Self::Appearance(cmd)
    }
}
