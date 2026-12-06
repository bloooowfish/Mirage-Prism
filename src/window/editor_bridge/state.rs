use std::collections::HashSet;
use std::sync::Arc;

use glam::Vec3;

use crate::catalog::{CatalogLoader, HousingCatalog};
use crate::editor::designs::{DesignRepository, DesignSummary, PlacementTarget};
use crate::editor::document::Transform3D;
use crate::editor::gizmo::GizmoBasis;
use crate::editor::repo::PresetRepository;
use crate::editor::transforms::{CoordSpace, SnapToggleMemory};
use crate::housing_scene::ids::{ObjectId, SceneOwner};
use crate::ui::icon_atlas::IconAtlasCache;
use crate::ui::icon_loader::AsyncIconDecoder;
use crate::window::arbitration::{GizmoHandle, InputArbitrator};
use crate::window::autosave::{AutosaveTracker, AutosaveWorker};

pub(super) struct GizmoDragSession {
    pub tx_id: u64,
    pub handle: GizmoHandle,
    pub basis: GizmoBasis,
    pub ids: Vec<ObjectId>,
    pub initial_transforms: Vec<(ObjectId, Transform3D)>,
    pub anchor_scalar: f32,
    pub anchor_plane_pt: Vec3,
    pub anchor_yaw_vec: Vec3,
    pub current_yaw_delta: Option<f32>,
    pub current_pos_delta: Option<[f32; 3]>,
}

#[derive(Clone, Copy)]
pub(in crate::window) struct GhostHoverState {
    pub world_pos: Vec3,
    pub valid: bool,
}

pub(in crate::window) struct EditorViewFlags {
    pub coord_space: CoordSpace,
    pub snap_memory: SnapToggleMemory,
    pub show_light_helpers: bool,
    pub show_snap_grid: bool,
    pub show_validation_highlights: bool,
    pub auto_attach_wall_mounted: bool,
}

pub(in crate::window) struct PresetLibraryState {
    pub repo: PresetRepository,
    pub design_repo: DesignRepository,
    pub designs: Vec<DesignSummary>,
    pub(super) designs_tab_was_open: bool,
    pub(super) autosave: AutosaveTracker,
    pub(super) autosave_worker: AutosaveWorker,
    pub(super) pending_preset: Option<super::preset_import::PendingPreset>,
}

pub(in crate::window) struct CatalogAssetState {
    pub catalog_loader: CatalogLoader,
    pub extra_sqpacks: Vec<(std::path::PathBuf, Arc<crate::assets::FastSqPack>)>,
    pub catalog: Option<Arc<HousingCatalog>>,
    pub icon_atlas: IconAtlasCache,
    pub(in crate::window) icon_decoder: Option<AsyncIconDecoder>,
    pub(super) excel_dropped: bool,
}

pub(in crate::window) struct ViewportInteractionState {
    pub arbitrator: InputArbitrator,
    pub placement_target: Option<PlacementTarget>,
    pub last_mouse_px: [f32; 2],
    pub idle_hover_dirty: bool,
    pub hovered_owner: Option<SceneOwner>,
    pub hovered_gizmo_handle: Option<GizmoHandle>,
    pub(super) active_gizmo_drag: Option<GizmoDragSession>,
    pub active_marquee: Option<([f32; 2], [f32; 2])>,
    pub ghost_elev_y: f32,
    pub(super) ghost_hover: Option<GhostHoverState>,
    pub ghost_hover_dirty: bool,
    pub last_click_hits: Vec<ObjectId>,
    pub last_click_shell_hit: Option<SceneOwner>,
    pub last_viewport_size: [u32; 2],
    pub last_ui_ppp: f32,
    pub active_gesture_ids: Vec<ObjectId>,
    pub active_gesture_initial: Vec<(ObjectId, Transform3D)>,
    pub moved_ids_pending_wall_attach: HashSet<ObjectId>,
    pub(super) cached_ghost_specs: Option<(
        super::overlay::GhostValidationCacheKey,
        Vec<crate::editor_overlay::GhostPreviewSpec>,
    )>,
}

impl ViewportInteractionState {
    pub(super) fn reset_for_context_change(&mut self) {
        self.active_gizmo_drag = None;
        self.active_gesture_ids.clear();
        self.active_gesture_initial.clear();
        self.active_marquee = None;
        self.hovered_owner = None;
        self.hovered_gizmo_handle = None;
        self.idle_hover_dirty = false;
        self.last_click_hits.clear();
        self.last_click_shell_hit = None;
        self.ghost_hover = None;
        self.ghost_hover_dirty = false;
        self.ghost_elev_y = 0.0;
        self.placement_target = None;
        self.moved_ids_pending_wall_attach.clear();
        self.cached_ghost_specs = None;
    }
}
