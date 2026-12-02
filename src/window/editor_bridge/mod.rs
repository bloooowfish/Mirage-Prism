use crate::editor::designs::PlacementTarget;
mod commands;
mod context;
mod preset_import;
mod publication;
mod recovery;
mod shell_snap;
mod viewport;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use glam::Vec3;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext;

pub(super) use self::commands::CommandDispatchEnv;
pub(super) use self::publication::restoring_scene_title;
pub(super) use self::viewport::ViewportEnv;
#[cfg(test)]
pub(crate) use self::viewport::{
    apply_shell_click_to_ui_state, classify_shell_click_hit, step_fly_speed,
};

use super::arbitration::{
    ArbitrationEvent, EditTool, GhostState, GizmoHandle, InputArbitrator, InteractionState,
    WorkspaceMode,
};
use super::autosave::{AutosaveEvent, AutosaveTracker};
use super::clipboard;
use super::drag::{DragState, End};
use super::recovery_state::SceneRecovery;
use crate::assets::pcb::PCB_MAT_WALL;
use crate::assets::tex::downscale_box_premul;
use crate::assets::{GameAssets, SqPackReaderPool};
use crate::catalog::types::PlacementCategory;
use crate::catalog::{CatalogLoadState, CatalogLoader, HousingCatalog};
use crate::editor::clipboard::{build_clipboard_payload, decode_clipboard_json};
use crate::editor::command::EditOp;
use crate::editor::delta::SceneDelta;
use crate::editor::designs::{DesignRepository, DesignSummary, instantiate_design_item_transform};
use crate::editor::document::{
    ExteriorSection, PlacedObject, PresetDocument, PresetSource, Transform3D,
};
use crate::editor::gizmo::GizmoBasis;
use crate::editor::picking::PickRay;
use crate::editor::repo::{PresetRepository, current_unix_seconds};
use crate::editor::transforms::{
    CoordSpace, SnapToggleMemory, WALL_AUTO_ATTACH_MAX_DIST, compute_nearby_wall_snap,
    selection_centroid,
};
use crate::editor::validation::{
    ValidationIssueKind, ValidationReport, ValidationSeverity, validate_preset,
    validate_single_candidate,
};
use crate::editor::{BudgetStatus, EditorSession};
use crate::editor_overlay::{
    EditorOverlayFrame, EditorOverlayRenderer, GhostPreviewSpec, GhostVisualStatus,
};
use crate::housing_assets::HousingAssetTables;
use crate::housing_live::HousingLiveRuntime;
use crate::housing_scene::ids::{ObjectId, SceneOwner, ZoneScope};
use crate::i18n::UiLanguage;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::settings::AppSettings;
use crate::ui::UiOverlay;
use crate::ui::editor::{
    EditorUiState, GizmoOverlayState, PendingUnsavedAction, RecoveryPromptState, RightDockTab,
};
use crate::ui::icon_atlas::{ICON_SIZE, IconAtlasCache};
use crate::ui::icon_loader::decode_icon_rgba8;

const MAX_ICON_UPLOADS_PER_FRAME: usize = 6;
const ICON_UPLOAD_BUDGET_US: u64 = 1_500;
const TOAST_TTL_SECS: u64 = 4;
const TOAST_WARNING_TTL_SECS: u64 = 7;

fn sync_live_deltas(
    live: &mut HousingLiveRuntime,
    preview: &crate::launch::PreviewOverrides,
    document: &PresetDocument,
    renderer: &mut Renderer,
    assets: &mut GameAssets,
    options: &mut RenderOptions,
    deltas: &[SceneDelta],
) -> Result<()> {
    if deltas.is_empty() {
        return Ok(());
    }
    let needs_rebuild = deltas
        .iter()
        .any(|d| matches!(d, SceneDelta::RebuildShell { .. }));
    let rebuild_input = needs_rebuild.then(|| preview.scene_input(document, true));
    let deltas = preview.live_deltas(
        deltas,
        document.shell.size.is_single_room(),
        renderer.weather_catalog(),
        renderer.default_weather_id(),
    );
    live.apply_scene_deltas(renderer, assets, &deltas, rebuild_input.as_ref())?;
    let pending = live.take_pending_atmosphere();
    if needs_rebuild {
        options.is_indoor = renderer.is_indoor_housing();
        preview.apply_atmosphere(
            document.atmosphere,
            renderer.weather_catalog(),
            renderer.default_weather_id(),
            options,
        );
    } else if let Some(atmo) = pending {
        options.light_level = atmo.light_level;
        options.enable_housing_ssao = atmo.enable_ssao;
        options.eorzea_hour = atmo.eorzea_hour;
        options.weather_id = atmo.weather_id.unwrap_or(renderer.default_weather_id());
    }
    Ok(())
}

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
pub(super) struct GhostHoverState {
    pub world_pos: Vec3,
    pub valid: bool,
}

pub(super) struct EditorRuntime {
    pub(super) preview: crate::launch::PreviewOverrides,
    pub session: EditorSession,
    pub(in crate::window) recovery: Option<SceneRecovery>,
    gesture_checkpoint: Option<EditorSession>,
    pub repo: PresetRepository,
    pub design_repo: DesignRepository,
    pub designs: Vec<DesignSummary>,
    designs_tab_was_open: bool,
    pub placement_target: Option<PlacementTarget>,
    pub catalog_loader: CatalogLoader,
    pub extra_sqpacks: Vec<(std::path::PathBuf, Arc<crate::assets::FastSqPack>)>,
    pub catalog: Option<Arc<HousingCatalog>>,
    pub(in crate::window) live: HousingLiveRuntime,
    overlay: Option<EditorOverlayRenderer>,
    pending_preset: Option<preset_import::PendingPreset>,
    excel_dropped: bool,
    pub arbitrator: InputArbitrator,
    pub ui_state: EditorUiState,
    pub icon_atlas: IconAtlasCache,
    icon_reader_pool: SqPackReaderPool,
    pub coord_space: CoordSpace,
    pub snap_memory: SnapToggleMemory,
    pub show_light_helpers: bool,
    pub show_snap_grid: bool,
    pub show_validation_highlights: bool,
    pub auto_attach_wall_mounted: bool,
    pub(in crate::window) cached_validation: ValidationReport,
    cached_validation_key: Option<(u64, ZoneScope, bool, usize)>,
    pub frame_index: u64,
    start_instant: Instant,
    pub last_mouse_px: [f32; 2],
    pub hovered_owner: Option<SceneOwner>,
    pub hovered_gizmo_handle: Option<GizmoHandle>,
    pub active_gizmo_drag: Option<GizmoDragSession>,
    pub active_marquee: Option<([f32; 2], [f32; 2])>,
    pub ghost_elev_y: f32,
    pub ghost_hover: Option<GhostHoverState>,
    pub ghost_hover_dirty: bool,
    status_toast: Option<(String, bool, Instant)>,
    autosave: AutosaveTracker,
    pub last_click_hits: Vec<ObjectId>,
    pub last_click_shell_hit: Option<SceneOwner>,
    pub last_viewport_size: [u32; 2],
    pub last_ui_ppp: f32,
    pub active_gesture_ids: Vec<ObjectId>,
    pub active_gesture_initial: Vec<(ObjectId, Transform3D)>,
    pub moved_ids_pending_wall_attach: HashSet<ObjectId>,
}

impl EditorRuntime {
    pub(super) fn new(
        assets: &GameAssets,
        repo: PresetRepository,
        initial_preset: PresetDocument,
        width: u32,
        height: u32,
        settings: &AppSettings,
    ) -> Self {
        let mut extra_sqpacks = Vec::new();
        let mut extra_ui = Vec::new();
        for (index, raw_dir) in settings.extra_game_dirs.iter().enumerate() {
            if let Ok(info) = crate::game_path::inspect_language_client_dir(raw_dir)
                && let Some(pack) = crate::game_path::open_fast_sqpack(&info.game_dir)
            {
                for lang in &info.languages {
                    tracing::info!(target: "mirage_prism::catalog", client_index = index, language = lang.code(), "Opened extra language pack");
                }
                extra_ui.push((info.game_dir.clone(), info.languages));
                extra_sqpacks.push((info.game_dir, pack));
            } else {
                tracing::warn!(target: "mirage_prism::catalog", client_index = index, "Skipped unavailable extra language pack");
            }
        }
        let extra_packs_only: Vec<_> = extra_sqpacks
            .iter()
            .map(|(_, pack)| Arc::clone(pack))
            .collect();
        let catalog_loader = CatalogLoader::spawn_with_extras(
            assets.fast_sqpack(),
            extra_packs_only,
            settings.interface.game_language,
        );
        let mut ui_state = EditorUiState::new();
        ui_state.ui_lang = settings.resolved_ui_language();
        ui_state.set_font_size_px(settings.interface.font_size_px);
        ui_state.ui_scale_override = settings.interface.ui_scale_override;
        ui_state.favorite_stains = settings.interface.favorite_stains.clone();
        ui_state.favorite_furniture = settings.interface.favorite_furniture.clone();
        ui_state.wheel_mode = settings.camera.wheel_mode;
        ui_state.verbose_logging = settings.interface.verbose_logging;
        ui_state.keybinds = settings.keybinds.clone();
        ui_state.configured_game_dir = settings.game_dir.clone();
        ui_state.extra_game_dirs = extra_ui;
        ui_state.set_recovery_prompt(recovery::prompt_for(&repo, &initial_preset.meta.id));
        let session = EditorSession::new(initial_preset);
        let design_repo = DesignRepository::open(repo.root());
        let designs = design_repo.list(Some(session.active_scope()));
        let mut autosave = AutosaveTracker::default();
        autosave.reset(session.history.current_revision());
        let housing_assets = HousingAssetTables::load(assets).unwrap_or_else(|err| {
            tracing::warn!(
                target: "mirage_prism::catalog",
                error_kind = crate::logging::error_kind(&err),
                "Failed loading housing asset tables for editor runtime"
            );
            HousingAssetTables::default()
        });
        let live = HousingLiveRuntime::from_tables_and_mounts(housing_assets, Vec::new());
        let mut arbitrator = InputArbitrator::new(WorkspaceMode::Edit);
        arbitrator.set_wheel_mode(settings.camera.wheel_mode);

        let mut runtime = Self {
            preview: Default::default(),
            session,
            recovery: None,
            gesture_checkpoint: None,
            repo,
            design_repo,
            designs,
            designs_tab_was_open: false,
            placement_target: None,
            catalog_loader,
            extra_sqpacks,
            catalog: None,
            live,
            overlay: None,
            pending_preset: None,
            excel_dropped: false,
            arbitrator,
            ui_state,
            icon_atlas: IconAtlasCache::new(),
            icon_reader_pool: SqPackReaderPool::default(),
            coord_space: CoordSpace::World,
            snap_memory: SnapToggleMemory::default(),
            show_light_helpers: false,
            show_snap_grid: false,
            show_validation_highlights: settings.interface.show_validation_highlights,
            auto_attach_wall_mounted: settings.interface.auto_attach_wall_mounted,
            cached_validation: ValidationReport::default(),
            cached_validation_key: None,
            frame_index: 0,
            start_instant: Instant::now(),
            last_mouse_px: [0.0, 0.0],
            hovered_owner: None,
            hovered_gizmo_handle: None,
            active_gizmo_drag: None,
            active_marquee: None,
            ghost_elev_y: 0.0,
            ghost_hover: None,
            ghost_hover_dirty: false,
            status_toast: None,
            autosave,
            last_click_hits: Vec::new(),
            last_click_shell_hit: None,
            last_viewport_size: [width.max(1), height.max(1)],
            last_ui_ppp: 1.0,
            active_gesture_ids: Vec::new(),
            active_gesture_initial: Vec::new(),
            moved_ids_pending_wall_attach: HashSet::new(),
        };
        runtime.refresh_detected_ffxiv_cfgs();
        runtime
    }

    pub(in crate::window) fn refresh_detected_ffxiv_cfgs(&mut self) {
        let mut game_dirs = Vec::new();
        if !self.ui_state.active_game_dir.as_os_str().is_empty() {
            game_dirs.push(self.ui_state.active_game_dir.clone());
        }
        if let Some(dir) = &self.ui_state.configured_game_dir {
            game_dirs.push(dir.clone());
        }
        for (dir, _) in &self.ui_state.extra_game_dirs {
            game_dirs.push(dir.clone());
        }
        self.ui_state.detected_ffxiv_cfgs =
            mirage_housing::ffxiv_cfg::discover_ffxiv_cfg_files_in(&[], &game_dirs);
    }

    pub(super) fn now_ms(&self) -> u64 {
        self.start_instant.elapsed().as_millis() as u64
    }

    pub(super) fn reload_catalog(
        &mut self,
        fast: Arc<crate::assets::FastSqPack>,
        requested_lang: Option<crate::assets::exd_fast::ExhLang>,
    ) {
        let extras: Vec<_> = self
            .extra_sqpacks
            .iter()
            .map(|(_, pack)| Arc::clone(pack))
            .collect();
        self.catalog_loader
            .reload_with_extras(fast, extras, requested_lang);
    }

    pub(super) fn show_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), false, Instant::now()));
    }

    pub(super) fn show_warning_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), true, Instant::now()));
    }

    pub(super) fn active_toast(&self) -> Option<(&str, bool)> {
        let (msg, is_warning, at) = self.status_toast.as_ref()?;
        let ttl = if *is_warning {
            TOAST_WARNING_TTL_SECS
        } else {
            TOAST_TTL_SECS
        };
        (at.elapsed() < Duration::from_secs(ttl)).then_some((msg.as_str(), *is_warning))
    }

    pub(super) fn active_ghost(&self) -> Option<GhostState> {
        match self.arbitrator.state() {
            InteractionState::PlacementGhost(g) => Some(g),
            _ => None,
        }
    }

    pub(super) fn mark_ghost_hover_dirty(&mut self) {
        self.ghost_hover_dirty = true;
    }

    pub(super) fn take_ghost_hover_dirty(&mut self) -> bool {
        std::mem::take(&mut self.ghost_hover_dirty)
    }

    fn tick_autosave(&mut self) {
        let session = self.gesture_checkpoint.as_ref().unwrap_or(&self.session);
        let revision = session.history.current_revision();
        let event = self.autosave.tick(
            Instant::now(),
            revision,
            session.is_dirty(),
            session.history.gesture_active(),
            || {
                if self.ui_state.recovery_prompt.is_some() {
                    self.repo.hold_recovery(&session.document.meta.id)?;
                }
                self.repo
                    .write_autosave(&session.document, current_unix_seconds())?;
                Ok(())
            },
        );
        match event {
            Some(AutosaveEvent::Failed(error_kind)) => {
                tracing::warn!(target: "mirage_prism::editor::io", revision, error_kind, retry_secs = 5, "Autosave failed");
            }
            Some(AutosaveEvent::Recovered {
                failures,
                suppressed,
            }) => {
                tracing::info!(target: "mirage_prism::editor::io", revision, failures, suppressed, "Autosave recovered");
            }
            None => {}
        }
    }

    pub(super) fn tick(&mut self, assets: &mut GameAssets) {
        self.frame_index = self.frame_index.wrapping_add(1);
        if let CatalogLoadState::Ready(cat) = self.catalog_loader.poll()
            && self
                .catalog
                .as_ref()
                .is_none_or(|prev| !Arc::ptr_eq(prev, cat))
        {
            self.ui_state
                .favorite_furniture
                .resolve_legacy(|scope, id| cat.furniture_by_catalog(scope, id).is_some());
            self.catalog = Some(Arc::clone(cat));
            self.refresh_designs();
            if !self.excel_dropped {
                assets.drop_excel_reader();
                self.excel_dropped = true;
            }
        }
        let designs_open = self.ui_state.bottom_dock_open
            && self.ui_state.bottom_tab == crate::ui::editor::BottomDockTab::Designs;
        if designs_open && !self.designs_tab_was_open {
            self.refresh_designs();
        }
        self.designs_tab_was_open = designs_open;
        self.tick_autosave();
    }

    pub(super) fn pump_icon_atlas(
        &mut self,
        assets: &GameAssets,
        ui: &UiOverlay,
        ctx: &ID3D11DeviceContext,
    ) -> Result<()> {
        if self.icon_atlas.pending_count() == 0 {
            return Ok(());
        }
        let fast = assets.fast_sqpack();
        let start = Instant::now();
        let budget = Duration::from_micros(ICON_UPLOAD_BUDGET_US);
        for idx in 0..MAX_ICON_UPLOADS_PER_FRAME {
            if idx > 0 && start.elapsed() >= budget {
                break;
            }
            let ops = self.icon_atlas.plan_uploads(1);
            let Some(op) = ops.into_iter().next() else {
                break;
            };
            if let Some(decoded) = decode_icon_rgba8(&fast, &mut self.icon_reader_pool, op.icon_id)
            {
                let fitted = if decoded.width == ICON_SIZE && decoded.height == ICON_SIZE {
                    decoded
                } else {
                    downscale_box_premul(&decoded, ICON_SIZE, ICON_SIZE)
                };
                ui.upload_icon_atlas_cell(
                    ctx,
                    op.dst_px,
                    [ICON_SIZE, ICON_SIZE],
                    &fitted.premul_rgba,
                )?;
                self.icon_atlas
                    .mark_uploaded(op.icon_id, op.slot, self.frame_index);
            } else {
                self.icon_atlas.mark_missing(op.icon_id);
            }
        }
        Ok(())
    }

    pub(super) fn compute_gizmo_basis(
        &self,
        camera: &Camera,
        show_furniture: bool,
    ) -> Option<GizmoBasis> {
        if !show_furniture || self.arbitrator.mode() != WorkspaceMode::Edit {
            return None;
        }
        if !matches!(self.arbitrator.tool(), EditTool::Move | EditTool::Rotate) {
            return None;
        }
        let scope = self.session.active_scope();
        let origin = selection_centroid(
            &self.session.document,
            scope,
            self.session.selection.ordered_ids(),
        )?;
        let local_yaw = match self.coord_space {
            CoordSpace::World => None,
            CoordSpace::Local => self.session.selection.primary().and_then(|pid| {
                self.session
                    .document
                    .scope_objects(scope)
                    .iter()
                    .find(|o| o.id == pid)
                    .map(|o| o.transform.rotation_rad)
            }),
        };
        Some(GizmoBasis::new(
            Vec3::from_array(origin),
            local_yaw,
            camera.pos,
            camera.fov_y_rad,
        ))
    }

    pub(super) fn build_gizmo_overlay_state(
        &self,
        camera: &Camera,
        show_furniture: bool,
    ) -> Option<GizmoOverlayState> {
        let basis = self.compute_gizmo_basis(camera, show_furniture)?;
        let (vp, _, _) = self.viewport_matrices(camera);
        let drag = self.active_gizmo_drag.as_ref();
        Some(GizmoOverlayState {
            basis,
            vp,
            camera_pos: camera.pos,
            tool: self.arbitrator.tool(),
            hovered: self.hovered_gizmo_handle,
            active: drag.map(|d| d.handle),
            rotate_delta_rad: drag.and_then(|d| d.current_yaw_delta),
            pos_delta: drag.and_then(|d| d.current_pos_delta),
        })
    }

    pub(in crate::window) fn refresh_validation(&mut self, renderer: &Renderer) {
        let scope = self.session.active_scope();
        let rev = self.session.history.current_revision();
        let has_catalog = self.catalog.is_some();
        let tri_count = renderer.shell_collision().triangles.len();
        let key = (rev, scope, has_catalog, tri_count);
        if self.cached_validation_key == Some(key) {
            return;
        }
        self.cached_validation = validate_preset(
            &self.session.document,
            scope,
            self.catalog.as_deref(),
            Some(renderer.shell_collision()),
        );
        self.cached_validation_key = Some(key);
    }

    pub(super) fn build_overlay_frame(
        &self,
        camera: &Camera,
        renderer: &Renderer,
        show_furniture: bool,
    ) -> EditorOverlayFrame {
        if self.arbitrator.mode() != WorkspaceMode::Edit {
            return EditorOverlayFrame::default();
        }
        let gizmo_basis = self.compute_gizmo_basis(camera, show_furniture);
        let selected_owners: Vec<SceneOwner> = if show_furniture {
            self.session
                .selection
                .ordered_ids()
                .iter()
                .copied()
                .map(SceneOwner::Placed)
                .collect()
        } else {
            Vec::new()
        };
        let mut error_owners = Vec::new();
        if show_furniture && self.show_validation_highlights {
            for (&id, val) in &self.cached_validation.per_object {
                let owner = SceneOwner::Placed(id);
                if selected_owners.contains(&owner) {
                    continue;
                }
                if has_viewport_highlight_error(val) {
                    error_owners.push(owner);
                }
            }
        }
        let ghosts = self.build_ghost_overlay_specs(renderer, show_furniture);
        let show_grid = self.show_snap_grid
            || (show_furniture && self.active_gizmo_drag.is_some())
            || !ghosts.is_empty();
        let grid_y = show_grid.then_some(if let Some(h) = self.ghost_hover {
            h.world_pos.y
        } else if let Some(b) = gizmo_basis {
            b.origin.y
        } else {
            0.0
        });
        EditorOverlayFrame {
            active: true,
            show_furniture,
            selected_owners,
            hovered_owner: self
                .hovered_owner
                .filter(|owner| show_furniture || !matches!(owner, SceneOwner::Placed(_))),
            error_owners,
            grid_y,
            grid_step: self.session.snap.grid_step.unwrap_or(0.25),
            ghosts,
            show_light_helpers: self.show_light_helpers,
            marquee_rect_px: self.active_marquee,
        }
    }

    fn validate_placement_row(
        &self,
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
    ) -> Result<()> {
        let expected = self
            .live
            .housing_assets()
            .housing_item_id(scope, catalog_id)
            .or_else(|| {
                self.catalog
                    .as_ref()?
                    .furniture_by_catalog(scope, catalog_id)
                    .map(|f| f.item_id)
            });
        anyhow::ensure!(
            expected.is_some(),
            "No {scope:?} catalogue entry #{catalog_id} (item {item_id})"
        );
        if let Some(expected) = expected.filter(|id| *id != 0 && item_id != 0 && *id != item_id) {
            anyhow::bail!(
                "{scope:?} catalogue #{catalog_id} is item {expected}, but the source specifies item {item_id}"
            );
        }
        Ok(())
    }

    pub(super) fn refresh_designs(&mut self) {
        self.designs = self
            .design_repo
            .list_with_catalog(Some(self.session.active_scope()), self.catalog.as_deref());
    }

    fn build_ghost_overlay_specs(
        &self,
        renderer: &Renderer,
        show_furniture: bool,
    ) -> Vec<GhostPreviewSpec> {
        let mut drag_ghosts = if show_furniture {
            self.build_drag_collision_ghosts(renderer)
        } else {
            Vec::new()
        };
        let Some(ghost) = self.active_ghost() else {
            return drag_ghosts;
        };
        let Some(hover) = self.ghost_hover else {
            return drag_ghosts;
        };
        let scope = self.session.active_scope();
        let budget = self.session.budget_status(scope);
        let existing = self.session.document.scope_objects(scope);
        let size = self.session.document.shell.size;
        let shell_col = Some(renderer.shell_collision());
        let sentinel_id = ObjectId::new(u64::MAX).expect("u64::MAX is non-zero");

        if let Some(PlacementTarget::Design(design)) = &self.placement_target {
            let over_limit = budget.used.saturating_add(design.items.len()) > budget.limit;
            let anchor = hover.world_pos.to_array();
            drag_ghosts.extend(design.items.iter().map(|item| {
                let tf = instantiate_design_item_transform(item, anchor, ghost.yaw_rad);
                let shell_colliding = self
                    .check_object_shell_collision(renderer, scope, item.catalog_id, tf)
                    .is_colliding();
                let status = if !hover.valid || shell_colliding {
                    GhostVisualStatus::Invalid
                } else {
                    let candidate = PlacedObject {
                        id: sentinel_id,
                        catalog_id: item.catalog_id,
                        item_id: item.item_id,
                        transform: tf,
                        ..PlacedObject::default()
                    };
                    let val = validate_single_candidate(
                        &candidate,
                        existing,
                        scope,
                        size,
                        self.catalog.as_deref(),
                        shell_col,
                    );
                    ghost_status_from_validation(&val, over_limit)
                };
                GhostPreviewSpec {
                    catalog_id: item.catalog_id,
                    scope,
                    world: tf.to_mat4(),
                    status,
                    overlay_existing: false,
                }
            }));
            return drag_ghosts;
        }

        let Some(PlacementTarget::Furniture {
            scope: target_scope,
            catalog_id,
            item_id,
        }) = self.placement_target
        else {
            return drag_ghosts;
        };
        if target_scope != scope {
            return drag_ghosts;
        }
        let tf = Transform3D {
            pos: hover.world_pos.to_array(),
            rotation_rad: ghost.yaw_rad,
        };
        let shell_colliding = self
            .check_object_shell_collision(renderer, scope, catalog_id, tf)
            .is_colliding();
        let status = if !hover.valid || shell_colliding {
            GhostVisualStatus::Invalid
        } else {
            let candidate = PlacedObject {
                id: sentinel_id,
                catalog_id,
                item_id,
                transform: tf,
                ..PlacedObject::default()
            };
            let val = validate_single_candidate(
                &candidate,
                existing,
                scope,
                size,
                self.catalog.as_deref(),
                shell_col,
            );
            ghost_status_from_validation(&val, budget.over_limit)
        };
        drag_ghosts.push(GhostPreviewSpec {
            catalog_id,
            scope,
            world: tf.to_mat4(),
            status,
            overlay_existing: false,
        });
        drag_ghosts
    }

    pub(in crate::window) fn resize_overlay(
        &mut self,
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<()> {
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.resize(device, width, height)?;
        }
        Ok(())
    }

    pub(in crate::window) fn render_overlay(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        camera: &Camera,
        frame: &EditorOverlayFrame,
    ) -> Result<()> {
        crate::editor_overlay::render_editor_overlay(
            &mut self.overlay,
            renderer,
            self.live.housing_assets(),
            assets,
            camera,
            frame,
        )
    }

    pub(in crate::window) fn reset_graphics_for_new_device(&mut self, scene: &crate::scene::Scene) {
        self.overlay = None;
        self.live
            .set_fixture_mounts(crate::housing_scene::fixture_mounts(scene));
    }

    fn sync_scene_deltas(
        &mut self,
        document: &PresetDocument,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        deltas: &[SceneDelta],
    ) -> Result<()> {
        sync_live_deltas(
            &mut self.live,
            &self.preview,
            document,
            renderer,
            assets,
            options,
            deltas,
        )
    }

    fn sync_session_deltas(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        deltas: &[SceneDelta],
    ) -> Result<()> {
        sync_live_deltas(
            &mut self.live,
            &self.preview,
            &self.session.document,
            renderer,
            assets,
            options,
            deltas,
        )
    }

    pub(super) fn set_workspace_mode(&mut self, next: WorkspaceMode, ctx: &mut ViewportEnv<'_>) {
        self.handle_arbitration_event(ArbitrationEvent::SetMode(next), None, None, ctx);
        ctx.ui.visible = true;
        if next == WorkspaceMode::View {
            if ctx.ui.cancel_input(false) {
                self.cancel_inspector_drag(ctx.renderer, ctx.assets, ctx.options);
            }
            self.hovered_owner = None;
            self.hovered_gizmo_handle = None;
            self.active_marquee = None;
            self.ghost_hover = None;
            self.ghost_hover_dirty = false;
            self.placement_target = None;
            let lang = self.ui_state.ui_lang;
            let ui_key = self
                .ui_state
                .keybinds
                .label(crate::keybinds::ShortcutAction::ToggleUiMode);
            let msg = if ui_key.is_empty() {
                lang.t("bridge.hud_hidden_esc").to_owned()
            } else {
                lang.tf("bridge.hud_hidden_key_or_esc", &[("key", &ui_key)])
            };
            self.show_toast(msg);
        } else {
            self.status_toast = None;
        }
    }

    pub(in crate::window) fn prompt_exit_app(&mut self) {
        if self.session.is_dirty() {
            self.ui_state.prompt_unsaved(PendingUnsavedAction::CloseApp);
        } else {
            self.ui_state.quit_confirm_open = true;
        }
    }

    pub(super) fn request_close_or_quit(
        &mut self,
        ui: &mut UiOverlay,
        quit: &mut bool,
        hwnd: HWND,
        drag: &DragState,
    ) {
        if !self.session.is_dirty() {
            *quit = true;
            return;
        }
        if self.arbitrator.mode() == WorkspaceMode::View {
            let _ = self
                .arbitrator
                .handle(ArbitrationEvent::SetMode(WorkspaceMode::Edit));
            drag.end(hwnd, End::Cancelled);
            ui.visible = true;
        }
        self.ui_state.prompt_unsaved(PendingUnsavedAction::CloseApp);
    }

    pub(super) fn switch_to_scene_tab_on_selection(&mut self) {
        if !self.session.selection.is_empty() && self.ui_state.right_tab == RightDockTab::Atmosphere
        {
            self.ui_state.right_tab = RightDockTab::Scene;
            self.ui_state.right_dock_open = true;
        }
    }

    pub(super) fn auto_attach_deselected_wall_items(
        &mut self,
        prev_selected: &[ObjectId],
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
    ) {
        if !self.auto_attach_wall_mounted
            || self.session.active_scope() != ZoneScope::Interior
            || prev_selected.is_empty()
        {
            return;
        }
        // Keep relative layout of multi-item selections intact instead of re-snapping members to walls.
        if prev_selected.len() > 1 {
            for &id in prev_selected {
                if !self.session.selection.contains(id) {
                    self.moved_ids_pending_wall_attach.remove(&id);
                }
            }
            return;
        }
        let Some(catalog) = self.catalog.as_ref() else {
            return;
        };
        let mut entries = Vec::new();
        let mut processed = Vec::new();
        for &id in prev_selected {
            if self.session.selection.contains(id) {
                continue;
            }
            if !self.moved_ids_pending_wall_attach.contains(&id) {
                continue;
            }
            processed.push(id);
            let Some((obj_pos, obj_rot, obj_catalog_id)) = self
                .session
                .document
                .scope_objects(ZoneScope::Interior)
                .iter()
                .find(|o| o.id == id && !o.locked && o.group_id.is_none())
                .map(|o| (o.transform.pos, o.transform.rotation_rad, o.catalog_id))
            else {
                continue;
            };
            let is_wall = catalog
                .furniture_by_catalog(ZoneScope::Interior, obj_catalog_id)
                .is_some_and(|e| e.category == PlacementCategory::WallMounted);
            if !is_wall {
                continue;
            }
            let exclude = [SceneOwner::Placed(id)];
            let pos = Vec3::from_array(obj_pos);
            let snapped =
                compute_nearby_wall_snap(pos, obj_rot, WALL_AUTO_ATTACH_MAX_DIST, |origin, dir| {
                    let shell_hit = renderer
                        .shell_collision()
                        .raycast_front_face(origin, dir, WALL_AUTO_ATTACH_MAX_DIST, PCB_MAT_WALL)
                        .map(|h| (h.point, h.normal, h.distance));
                    let mesh_hit = self
                        .live
                        .surface_raycast_front_face(
                            renderer,
                            assets,
                            &PickRay { origin, dir },
                            &exclude,
                            options.show_furniture,
                        )
                        .filter(|h| {
                            h.t <= WALL_AUTO_ATTACH_MAX_DIST && h.world_normal.y.abs() < 0.25
                        })
                        .map(|h| (h.world_pos, h.world_normal, h.t));
                    match (shell_hit, mesh_hit) {
                        (Some(a), Some(b)) => Some(if a.2 <= b.2 { a } else { b }),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    }
                });
            if let Some(next_tf) = snapped
                && !self
                    .check_object_shell_collision(
                        renderer,
                        ZoneScope::Interior,
                        obj_catalog_id,
                        next_tf,
                    )
                    .is_colliding()
            {
                entries.push((id, next_tf));
            }
        }
        if !entries.is_empty() {
            let now = self.now_ms();
            if !self.edit_scene(renderer, assets, options, |session| {
                session.history.execute(
                    &mut session.document,
                    &session.selection,
                    "Auto-attach to wall",
                    None,
                    now,
                    vec![EditOp::SetTransforms {
                        scope: ZoneScope::Interior,
                        entries,
                        teleport: false,
                    }],
                )
            }) {
                return;
            }
        }
        for id in processed {
            self.moved_ids_pending_wall_attach.remove(&id);
        }
    }

    pub(super) fn save_active_preset(&mut self) {
        let lang = self.ui_state.ui_lang;
        if self.ui_state.recovery_prompt.is_some()
            && let Err(err) = self.repo.hold_recovery(&self.session.document.meta.id)
        {
            tracing::warn!(target: "mirage_prism::editor::io", error_kind = crate::logging::error_kind(&err), "Failed to preserve recovery before saving");
            self.show_warning_toast(lang.t("bridge.save_cancelled_recovery_preserve"));
            return;
        }
        let now_unix = current_unix_seconds();
        let confirmed = self
            .gesture_checkpoint
            .as_mut()
            .unwrap_or(&mut self.session);
        match self.repo.save_with_catalog(
            &mut confirmed.document,
            self.catalog.as_deref(),
            now_unix,
        ) {
            Ok(_) => {
                confirmed.mark_saved();
                if let Some(checkpoint) = &self.gesture_checkpoint {
                    self.session.document.meta = checkpoint.document.meta.clone();
                    self.session.mark_saved();
                }
                self.autosave.reset(self.session.history.current_revision());
                if self.report_index_warning(true) {
                    return;
                }
                let name = self.session.document.meta.name.clone();
                let interior = self.session.budget_status(ZoneScope::Interior);
                let exterior = self.session.budget_status(ZoneScope::Exterior);
                let (msg, is_warning) = format_save_toast(lang, false, &name, interior, exterior);
                if is_warning {
                    self.show_warning_toast(msg);
                } else {
                    self.show_toast(msg);
                }
            }
            Err(err) => {
                tracing::warn!(target: "mirage_prism::editor::io", error_kind = crate::logging::error_kind(&err), "Preset save failed");
                self.show_warning_toast(
                    lang.tf("bridge.save_failed", &[("error", &err.to_string())]),
                );
            }
        }
    }

    pub(super) fn switch_active_preset(
        &mut self,
        doc: PresetDocument,
        mark_clean: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) -> bool {
        self.activate_preset(doc, mark_clean, None, env)
    }

    fn activate_preset(
        &mut self,
        mut doc: PresetDocument,
        mark_clean: bool,
        import_at: Option<u64>,
        env: &mut CommandDispatchEnv<'_>,
    ) -> bool {
        if !self.scene_ready() || self.session.history.gesture_active() {
            return false;
        }
        self.pending_preset = None;
        let prev_scope = self.session.active_scope();
        let previous = self.session.document.shell.clone();
        let original_scope = doc.shell.active_scope;
        prepare_preset_for_switch(prev_scope, &mut doc, self.catalog.as_deref());
        let next_scope = doc.shell.active_scope;
        let input = self.preview.scene_input(&doc, true);
        if let Err(err) = self.live.rebuild_shell(env.renderer, env.assets, &input) {
            self.reject_scene_edit(err);
            return false;
        }
        if let Some(now) = import_at {
            doc.shell.active_scope = original_scope;
            if let Err(err) = self
                .repo
                .commit_import(&mut doc, self.catalog.as_deref(), now)
            {
                self.restore_scene_after_failed_preset(env, err);
                return false;
            }
            doc.shell.active_scope = next_scope;
        }
        env.options.is_indoor = env.renderer.is_indoor_housing();
        self.preview.apply_atmosphere(
            doc.atmosphere,
            env.renderer.weather_catalog(),
            env.renderer.default_weather_id(),
            env.options,
        );
        let recovery = if mark_clean {
            recovery::prompt_for(&self.repo, &doc.meta.id)
        } else {
            None
        };
        let is_external =
            doc.meta.source == Some(PresetSource::ImportedFile) || import_at.is_some();
        let name = doc.meta.name.clone();
        self.session = if mark_clean {
            EditorSession::new(doc)
        } else {
            EditorSession::from_recovery(doc)
        };
        self.autosave.reset(self.session.history.current_revision());
        self.finish_context_change(&previous, true, env);
        self.refresh_validation(env.renderer);
        let missing_count = self
            .session
            .document
            .interior
            .furniture
            .iter()
            .filter(|obj| {
                self.live
                    .housing_assets()
                    .housing_item_id(ZoneScope::Interior, obj.catalog_id)
                    .is_none()
            })
            .count()
            + self.session.document.exterior.as_ref().map_or(0, |ext| {
                ext.furniture
                    .iter()
                    .filter(|obj| {
                        self.live
                            .housing_assets()
                            .housing_item_id(ZoneScope::Exterior, obj.catalog_id)
                            .is_none()
                    })
                    .count()
            });
        self.ui_state.set_recovery_prompt(recovery);
        if self.cached_validation.has_errors() {
            let count = self.cached_validation.summary_violation_count();
            let mut msg = format_opened_with_violations_toast(
                self.ui_state.ui_lang,
                &name,
                count,
                is_external,
            );
            if missing_count > 0 {
                msg.push_str(&format_missing_items_note(
                    self.ui_state.ui_lang,
                    missing_count,
                ));
            }
            self.show_warning_toast(msg);
        } else if missing_count > 0 {
            let mut msg = self
                .ui_state
                .ui_lang
                .tf("bridge.preset_opened", &[("name", &name)]);
            msg.push_str(&format_missing_items_note(
                self.ui_state.ui_lang,
                missing_count,
            ));
            self.show_warning_toast(msg);
        } else {
            self.show_toast(
                self.ui_state
                    .ui_lang
                    .tf("bridge.preset_opened", &[("name", &name)]),
            );
        }
        true
    }

    fn restore_scene_after_failed_preset(
        &mut self,
        env: &mut CommandDispatchEnv<'_>,
        error: anyhow::Error,
    ) {
        self.restore_confirmed_scene(env.renderer, env.assets, error);
    }

    pub(super) fn copy_selected_to_clipboard(&mut self, hwnd: HWND) {
        let scope = self.session.active_scope();
        let Some(payload) = build_clipboard_payload(
            &self.session.document,
            scope,
            self.session.selection.ordered_ids(),
        ) else {
            return;
        };
        if let Ok(json) = serde_json::to_string(&payload)
            && clipboard::copy_text(hwnd, &json).is_ok()
        {
            let count = payload.objects.len().to_string();
            let msg = self
                .ui_state
                .ui_lang
                .tf("bridge.clipboard_copied", &[("count", &count)]);
            self.show_toast(msg);
        }
    }

    pub(super) fn paste_from_clipboard(
        &mut self,
        hwnd: HWND,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
    ) {
        let Ok(Some(text)) = clipboard::read_text(hwnd) else {
            return;
        };
        let payload = match decode_clipboard_json(&text) {
            Ok(payload) => payload,
            Err(err) => {
                crate::logging::report_input_error("clipboard_decode", &err);
                return;
            }
        };
        if let Err(err) = payload.objects.iter().try_for_each(|obj| {
            self.validate_placement_row(payload.source_scope, obj.catalog_id, obj.item_id)
        }) {
            crate::logging::report_input_error("clipboard_paste", &err);
            self.show_warning_toast(self.ui_state.ui_lang.t("bridge.clipboard_paste_invalid"));
            return;
        }
        let now_ms = self.now_ms();
        let lang = self.ui_state.ui_lang;
        if self.edit_scene(renderer, assets, options, |session| {
            session.paste_payload(&payload, [0.25, 0.0, 0.25], now_ms)
        }) {
            let count = payload.objects.len().to_string();
            let msg = lang.tf("bridge.clipboard_pasted", &[("count", &count)]);
            self.show_toast(msg);
        }
    }

    pub(super) fn frame_objects(&self, ids: &[ObjectId], renderer: &Renderer, camera: &mut Camera) {
        if ids.is_empty() {
            return;
        }
        let scope = self.session.active_scope();
        let mut bmin = Vec3::splat(f32::INFINITY);
        let mut bmax = Vec3::splat(f32::NEG_INFINITY);
        let mut found = false;
        for &id in ids {
            if let Some((mn, mx)) = renderer.owner_world_aabb(SceneOwner::Placed(id).to_owner_tag())
            {
                bmin = bmin.min(mn);
                bmax = bmax.max(mx);
                found = true;
            } else if let Some(obj) = self
                .session
                .document
                .scope_objects(scope)
                .iter()
                .find(|o| o.id == id)
            {
                let p = Vec3::from_array(obj.transform.pos);
                bmin = bmin.min(p - Vec3::splat(0.5));
                bmax = bmax.max(p + Vec3::splat(0.5));
                found = true;
            }
        }
        if !found {
            return;
        }
        let center = 0.5 * (bmin + bmax);
        let radius = (0.5 * (bmax - bmin)).length().max(0.6);
        let half_sin = (camera.fov_y_rad * 0.5).sin().max(0.2);
        let dist = (radius / half_sin * 1.35).clamp(1.2, 40.0);
        camera.pos = center - camera.forward() * dist;
    }
}

/// Exclude slot-limit overflow from 3D viewport red boxes; HUD/Outliner/Inspector still report it.
pub(crate) fn has_viewport_highlight_error(
    val: &crate::editor::validation::ObjectValidation,
) -> bool {
    val.issues.iter().any(|issue| {
        issue.severity == ValidationSeverity::Error
            && !matches!(
                issue.kind,
                ValidationIssueKind::TotalSlotLimitExceeded { .. }
            )
    })
}

fn ghost_status_from_validation(
    val: &crate::editor::validation::ObjectValidation,
    budget_over_limit: bool,
) -> GhostVisualStatus {
    if has_viewport_highlight_error(val) {
        return GhostVisualStatus::Invalid;
    }
    let over_limit = budget_over_limit
        || val.issues.iter().any(|issue| {
            matches!(
                issue.kind,
                ValidationIssueKind::TotalSlotLimitExceeded { .. }
            )
        });
    if over_limit {
        GhostVisualStatus::OverLimit
    } else {
        GhostVisualStatus::Valid
    }
}

pub(crate) fn format_missing_items_note(lang: UiLanguage, count: usize) -> String {
    let count = count.to_string();
    format!(
        " {}",
        lang.tf("bridge.missing_items_note", &[("count", &count)])
    )
}

pub(crate) fn format_opened_with_violations_toast(
    lang: UiLanguage,
    name: &str,
    count: usize,
    is_external: bool,
) -> String {
    let count = count.to_string();
    let key = if is_external {
        "bridge.opened_external_violations"
    } else {
        "bridge.opened_violations"
    };
    lang.tf(key, &[("name", name), ("count", &count)])
}

pub(crate) fn format_save_toast(
    lang: UiLanguage,
    is_save_as: bool,
    name: &str,
    interior: BudgetStatus,
    exterior: BudgetStatus,
) -> (String, bool) {
    let base_key = if is_save_as {
        "bridge.saved_as"
    } else {
        "bridge.saved"
    };
    let base = lang.tf(base_key, &[("name", name)]);
    let mut parts: Vec<String> = Vec::new();
    if interior.over_limit {
        let used = interior.used.to_string();
        let limit = interior.limit.to_string();
        parts.push(lang.tf(
            "bridge.budget_interior_usage",
            &[("used", &used), ("limit", &limit)],
        ));
    }
    if exterior.over_limit {
        let used = exterior.used.to_string();
        let limit = exterior.limit.to_string();
        parts.push(lang.tf(
            "bridge.budget_exterior_usage",
            &[("used", &used), ("limit", &limit)],
        ));
    }
    if parts.is_empty() {
        (base, false)
    } else {
        let joined = parts.join(", ");
        (
            lang.tf(
                "bridge.saved_over_limit_warning",
                &[("base", &base), ("details", &joined)],
            ),
            true,
        )
    }
}

pub(crate) fn ensure_default_exterior_fixtures(
    doc: &mut PresetDocument,
    catalog: Option<&HousingCatalog>,
) {
    if doc.shell.size.is_single_room() {
        return;
    }
    if doc.shell.active_scope == ZoneScope::Exterior && doc.exterior.is_none() {
        doc.exterior = Some(ExteriorSection::default());
    }
    let Some(ext) = &mut doc.exterior else {
        return;
    };
    let Some(cat) = catalog else {
        return;
    };
    if cat
        .active_united_exterior(&ext.fixtures, doc.shell.size)
        .is_some()
    {
        return;
    }
    let fix = &mut ext.fixtures;
    if fix.roof_id != 0 && fix.walls_id != 0 && fix.windows_id != 0 && fix.door_id != 0 {
        return;
    }
    let def = cat.default_exterior_for(doc.shell.district, doc.shell.size);
    if fix.roof_id == 0 {
        fix.roof_id = def.roof_id;
    }
    if fix.walls_id == 0 {
        fix.walls_id = def.walls_id;
    }
    if fix.windows_id == 0 {
        fix.windows_id = def.windows_id;
    }
    if fix.door_id == 0 {
        fix.door_id = def.door_id;
    }
}

pub(crate) fn sync_united_interior_window_door(
    doc: &mut PresetDocument,
    catalog: Option<&HousingCatalog>,
) {
    if doc.shell.size.is_single_room() {
        return;
    }
    let (Some(cat), Some(ext)) = (catalog, doc.exterior.as_ref()) else {
        return;
    };
    if cat
        .active_united_exterior(&ext.fixtures, doc.shell.size)
        .is_some()
    {
        doc.interior.fixtures.window_style = ext.fixtures.windows_id as u16;
        doc.interior.fixtures.window_stain = ext.fixtures.windows_stain;
        doc.interior.fixtures.door_style = ext.fixtures.door_id as u16;
        doc.interior.fixtures.door_stain = ext.fixtures.door_stain;
    }
}

pub(crate) fn prepare_preset_for_switch(
    prev_scope: ZoneScope,
    doc: &mut PresetDocument,
    catalog: Option<&HousingCatalog>,
) {
    doc.shell.active_scope =
        if prev_scope == ZoneScope::Exterior && !doc.shell.size.is_single_room() {
            ZoneScope::Exterior
        } else {
            ZoneScope::Interior
        };
    ensure_default_exterior_fixtures(doc, catalog);
    sync_united_interior_window_door(doc, catalog);
}

#[cfg(test)]
#[path = "../../tests/sqpack/recovery.rs"]
mod recovery_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::document::PresetId;
    use crate::housing_scene::ids::{HouseSize, HousingDistrict};

    #[test]
    fn prepare_preset_for_switch_preserves_exterior_unless_single_room() {
        let mut med = PresetDocument::new_blank(
            PresetId::new("med").unwrap(),
            "Med".to_owned(),
            HouseSize::Medium,
            HousingDistrict::Mist,
            0,
        );
        assert_eq!(med.shell.active_scope, ZoneScope::Interior);
        assert!(med.exterior.is_none());

        prepare_preset_for_switch(ZoneScope::Exterior, &mut med, None);
        assert_eq!(med.shell.active_scope, ZoneScope::Exterior);
        assert!(med.exterior.is_some());

        let mut apt = PresetDocument::new_blank(
            PresetId::new("apt").unwrap(),
            "Apt".to_owned(),
            HouseSize::Apartment,
            HousingDistrict::Mist,
            0,
        );
        prepare_preset_for_switch(ZoneScope::Exterior, &mut apt, None);
        assert_eq!(apt.shell.active_scope, ZoneScope::Interior);
        assert!(apt.exterior.is_none());

        let mut stay_int = PresetDocument::new_blank(
            PresetId::new("stay-int").unwrap(),
            "StayInt".to_owned(),
            HouseSize::Large,
            HousingDistrict::Mist,
            0,
        );
        stay_int.shell.active_scope = ZoneScope::Exterior;
        prepare_preset_for_switch(ZoneScope::Interior, &mut stay_int, None);
        assert_eq!(stay_int.shell.active_scope, ZoneScope::Interior);
    }

    #[test]
    fn format_opened_with_violations_toast_covers_external_and_saved_across_languages() {
        for lang in UiLanguage::ALL {
            let ext_msg = format_opened_with_violations_toast(lang, "RMP", 3, true);
            let saved_msg = format_opened_with_violations_toast(lang, "Saved", 2, false);
            assert!(ext_msg.contains("RMP") && ext_msg.contains('3'));
            assert!(saved_msg.contains("Saved") && saved_msg.contains('2'));
            assert_ne!(ext_msg, saved_msg);
        }
        assert!(
            format_opened_with_violations_toast(UiLanguage::Ko, "X", 1, true)
                .contains("자동 보정 없음")
        );
        assert!(
            format_opened_with_violations_toast(UiLanguage::En, "X", 1, true)
                .contains("no auto-snap")
        );
        assert!(
            format_opened_with_violations_toast(UiLanguage::Ja, "X", 1, true)
                .contains("自動補正なし")
        );
    }
}

#[cfg(test)]
#[path = "../../tests/sqpack/editor_publication.rs"]
mod publication_tests;
