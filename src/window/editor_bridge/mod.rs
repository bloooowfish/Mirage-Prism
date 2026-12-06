mod commands;
mod context;
mod lifecycle;
mod overlay;
mod preset_import;
mod publication;
mod recovery;
mod shell_snap;
mod state;
mod viewport;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use glam::Vec3;
use windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext;

pub(super) use self::commands::CommandDispatchEnv;
#[cfg(test)]
pub(crate) use self::commands::{
    build_teamcraft_redirect_html, design_zone_mismatch_toast, format_delete_toast,
    furniture_zone_changed_toast, shopping_dialog_meta, shopping_fallback_item_name,
    shopping_fallback_raw_item_name, shopping_fallback_stain_name, trash_emptied_toast,
};
pub(crate) use self::lifecycle::format_save_toast;
pub(super) use self::overlay::format_missing_items_note;
#[cfg(test)]
pub(crate) use self::overlay::has_viewport_highlight_error;
pub(super) use self::publication::restoring_scene_title;
#[cfg(test)]
pub(super) use self::state::GhostHoverState;
use self::state::{
    CatalogAssetState, EditorViewFlags, PresetLibraryState, ViewportInteractionState,
};
pub(super) use self::viewport::ViewportEnv;
#[cfg(test)]
pub(crate) use self::viewport::{
    apply_shell_click_to_ui_state, classify_shell_click_hit, step_fly_speed,
};
pub(crate) use crate::editor::fixture_sync::{
    ensure_default_exterior_fixtures, prepare_preset_for_switch,
};

use super::arbitration::{EditTool, GhostState, InputArbitrator, InteractionState, WorkspaceMode};
use super::autosave::{AutosaveEvent, AutosaveJob, AutosaveTracker, AutosaveWorker};
use super::recovery_state::SceneRecovery;
use crate::assets::GameAssets;
use crate::catalog::{CatalogLoadState, CatalogLoader};
use crate::editor::EditorSession;
use crate::editor::designs::DesignRepository;
use crate::editor::document::PresetDocument;
use crate::editor::gizmo::GizmoBasis;
use crate::editor::repo::{PresetRepository, current_unix_seconds};
use crate::editor::selection_cache::SelectionSummaryCache;
use crate::editor::transforms::{CoordSpace, SnapToggleMemory, selection_centroid};
use crate::editor::validation::{ValidationReport, validate_preset};
use crate::editor_overlay::EditorOverlayRenderer;
use crate::housing_assets::HousingAssetTables;
use crate::housing_live::HousingLiveRuntime;
use crate::housing_scene::ids::ZoneScope;
#[cfg(test)]
use crate::renderer::RenderOptions;
use crate::renderer::camera::Camera;
use crate::settings::AppSettings;
use crate::ui::UiOverlay;
use crate::ui::editor::EditorUiState;
#[cfg(test)]
use crate::ui::editor::PendingUnsavedAction;
use crate::ui::icon_atlas::{ICON_SIZE, IconAtlasCache};
use crate::ui::icon_loader::AsyncIconDecoder;

const MAX_ICON_UPLOADS_PER_FRAME: usize = 6;
const ICON_UPLOAD_BUDGET_US: u64 = 1_500;

pub(super) struct EditorRuntime {
    pub(super) preview: crate::launch::PreviewOverrides,
    pub session: EditorSession,
    pub(in crate::window) recovery: Option<SceneRecovery>,
    pub library: PresetLibraryState,
    pub assets: CatalogAssetState,
    pub(in crate::window) live: HousingLiveRuntime,
    overlay: Option<EditorOverlayRenderer>,
    pub ui_state: EditorUiState,
    pub view_flags: EditorViewFlags,
    pub(in crate::window) cached_validation: ValidationReport,
    cached_validation_key: Option<(u64, ZoneScope, bool, usize)>,
    /// Selection slots for the gizmo origin and orbit pivot, reused until the selection or the
    /// document revision changes (transforms are still read live).
    selection_summary: std::cell::RefCell<SelectionSummaryCache>,
    pub frame_index: u64,
    start_instant: Instant,
    pub(in crate::window) toasts: crate::window::toasts::ToastQueue,
    pub viewport: ViewportInteractionState,
}

impl EditorRuntime {
    /// Test-harness constructor; the app passes preloaded tables via [`Self::new_with_tables`].
    #[cfg(test)]
    pub(super) fn new(
        assets: &GameAssets,
        repo: PresetRepository,
        initial_preset: PresetDocument,
        width: u32,
        height: u32,
        settings: &AppSettings,
    ) -> Self {
        Self::new_with_tables(
            assets,
            repo,
            initial_preset,
            (width, height),
            settings,
            None,
        )
    }

    /// Like [`Self::new`], reusing housing tables already loaded for the initial scene.
    pub(super) fn new_with_tables(
        assets: &GameAssets,
        repo: PresetRepository,
        initial_preset: PresetDocument,
        (width, height): (u32, u32),
        settings: &AppSettings,
        housing_tables: Option<HousingAssetTables>,
    ) -> Self {
        commands::cleanup_stale_teamcraft_redirect();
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
        ui_state.prefs.ui_lang = settings.resolved_ui_language();
        ui_state.set_font_size_px(settings.interface.font_size_px);
        ui_state.prefs.ui_scale_override = settings.interface.ui_scale_override;
        ui_state.set_panel_opacity(settings.interface.panel_opacity);
        ui_state.prefs.favorite_stains = settings.interface.favorite_stains.clone();
        ui_state.prefs.favorite_furniture = settings.interface.favorite_furniture.clone();
        ui_state.prefs.wheel_mode = settings.camera.wheel_mode;
        ui_state.prefs.look = settings.camera.look_feel();
        ui_state.prefs.show_controls_hint = !settings.interface.controls_hint_dismissed;
        ui_state.infra.verbose_logging = settings.interface.verbose_logging;
        ui_state.prefs.keybinds = settings.keybinds.clone();
        ui_state.infra.configured_game_dir = settings.game_dir.clone();
        ui_state.infra.extra_game_dirs = extra_ui;
        ui_state.set_recovery_prompt(recovery::prompt_for(&repo, &initial_preset.meta.id));
        let session = EditorSession::new(initial_preset);
        let design_repo = DesignRepository::open(repo.root());
        let designs = design_repo.list(Some(session.active_scope()));
        let mut autosave = AutosaveTracker::default();
        autosave.reset(session.history.current_revision());
        let housing_assets = housing_tables.unwrap_or_else(|| {
            HousingAssetTables::load(assets).unwrap_or_else(|err| {
                tracing::warn!(
                    target: "mirage_prism::catalog",
                    error_kind = crate::logging::error_kind(&err),
                    "Failed loading housing asset tables for editor runtime"
                );
                HousingAssetTables::default()
            })
        });
        let live = HousingLiveRuntime::from_tables_and_mounts(housing_assets, Vec::new());
        let mut arbitrator = InputArbitrator::new(WorkspaceMode::Edit);
        arbitrator.set_wheel_mode(settings.camera.wheel_mode);

        let mut runtime = Self {
            preview: Default::default(),
            session,
            recovery: None,
            library: PresetLibraryState {
                repo,
                design_repo,
                designs,
                designs_tab_was_open: false,
                autosave,
                autosave_worker: AutosaveWorker::new(),
                pending_preset: None,
            },
            assets: CatalogAssetState {
                catalog_loader,
                extra_sqpacks,
                catalog: None,
                icon_atlas: IconAtlasCache::new(),
                icon_decoder: None,
                excel_dropped: false,
            },
            live,
            overlay: None,
            ui_state,
            view_flags: EditorViewFlags {
                coord_space: CoordSpace::World,
                snap_memory: SnapToggleMemory::default(),
                show_light_helpers: false,
                show_snap_grid: false,
                show_validation_highlights: settings.interface.show_validation_highlights,
                auto_attach_wall_mounted: settings.interface.auto_attach_wall_mounted,
            },
            cached_validation: ValidationReport::default(),
            cached_validation_key: None,
            selection_summary: std::cell::RefCell::default(),
            frame_index: 0,
            start_instant: Instant::now(),
            toasts: crate::window::toasts::ToastQueue::default(),
            viewport: ViewportInteractionState {
                arbitrator,
                placement_target: None,
                last_mouse_px: [0.0, 0.0],
                idle_hover_dirty: false,
                hovered_owner: None,
                hovered_gizmo_handle: None,
                active_gizmo_drag: None,
                active_marquee: None,
                ghost_elev_y: 0.0,
                ghost_hover: None,
                ghost_hover_dirty: false,
                last_click_hits: Vec::new(),
                last_click_shell_hit: None,
                last_viewport_size: [width.max(1), height.max(1)],
                last_ui_ppp: 1.0,
                active_gesture_ids: Vec::new(),
                active_gesture_initial: Vec::new(),
                moved_ids_pending_wall_attach: HashSet::new(),
                cached_ghost_specs: None,
            },
        };
        runtime.refresh_detected_ffxiv_cfgs();
        let initial_lang = runtime.ui_state.prefs.ui_lang;
        if mirage_ui::ui_font_status().missing_for_language(initial_lang) {
            runtime.show_warning_toast(initial_lang.t("options.language.missing_font_toast"));
        }
        runtime
    }

    pub(in crate::window) fn refresh_detected_ffxiv_cfgs(&mut self) {
        let mut game_dirs = Vec::new();
        if !self.ui_state.infra.active_game_dir.as_os_str().is_empty() {
            game_dirs.push(self.ui_state.infra.active_game_dir.clone());
        }
        if let Some(dir) = &self.ui_state.infra.configured_game_dir {
            game_dirs.push(dir.clone());
        }
        for (dir, _) in &self.ui_state.infra.extra_game_dirs {
            game_dirs.push(dir.clone());
        }
        self.ui_state.infra.detected_ffxiv_cfgs =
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
            .assets
            .extra_sqpacks
            .iter()
            .map(|(_, pack)| Arc::clone(pack))
            .collect();
        self.assets
            .catalog_loader
            .reload_with_extras(fast, extras, requested_lang);
    }

    pub(super) fn show_toast(&mut self, msg: impl Into<String>) {
        self.toasts.push(msg.into(), false, Instant::now());
    }

    pub(super) fn show_warning_toast(&mut self, msg: impl Into<String>) {
        self.toasts.push(msg.into(), true, Instant::now());
    }

    pub(super) fn active_toast(&self) -> Option<(&str, bool)> {
        self.toasts.active(Instant::now())
    }

    pub(super) fn active_toast_id(&self) -> Option<u64> {
        self.toasts.active_id(Instant::now())
    }

    pub(super) fn next_toast_remaining(&self) -> Option<Duration> {
        self.toasts.remaining(Instant::now())
    }

    pub(super) fn has_pending_async_work(&mut self) -> bool {
        self.assets.icon_atlas.pending_count() > 0
            || self
                .assets
                .icon_decoder
                .as_ref()
                .is_some_and(AsyncIconDecoder::has_work)
            || !matches!(
                self.assets.catalog_loader.poll(),
                CatalogLoadState::Ready(_)
            )
            || self.library.pending_preset.is_some()
            || self.library.autosave_worker.has_pending_manual_save()
            || self.viewport.active_gizmo_drag.is_some()
            || self.viewport.active_marquee.is_some()
            || self.active_ghost().is_some()
    }

    pub(super) fn active_ghost(&self) -> Option<GhostState> {
        match self.viewport.arbitrator.state() {
            InteractionState::PlacementGhost(g) => Some(g),
            _ => None,
        }
    }

    pub(super) fn mark_ghost_hover_dirty(&mut self) {
        self.viewport.ghost_hover_dirty = true;
    }

    pub(super) fn take_ghost_hover_dirty(&mut self) -> bool {
        std::mem::take(&mut self.viewport.ghost_hover_dirty)
    }

    fn tick_autosave(&mut self) {
        let now = Instant::now();
        if let Some((written_rev, res)) = self.library.autosave_worker.poll_result() {
            match self
                .library
                .autosave
                .on_write_result_kind(now, written_rev, res)
            {
                Some(AutosaveEvent::Failed(error_kind)) => {
                    tracing::warn!(target: "mirage_prism::editor::io", revision = written_rev, error_kind, retry_secs = 5, "Autosave failed");
                    let lang = self.ui_state.prefs.ui_lang;
                    self.show_warning_toast(lang.t("bridge.autosave_failed"));
                }
                Some(AutosaveEvent::Recovered {
                    failures,
                    suppressed,
                }) => {
                    tracing::info!(target: "mirage_prism::editor::io", revision = written_rev, failures, suppressed, "Autosave recovered");
                    let lang = self.ui_state.prefs.ui_lang;
                    self.show_toast(lang.t("bridge.autosave_recovered"));
                }
                None => {}
            }
        }
        self.ui_state.infra.autosave_failing = self.library.autosave.is_failing();
        if self.library.autosave_worker.is_busy() {
            return;
        }
        let session = &self.session;
        let revision = session.history.current_revision();
        if self.library.autosave.due_for_write(
            now,
            revision,
            session.is_dirty(),
            session.history.gesture_active(),
        ) {
            let (root, autosave_gen, saved_at) =
                self.library.repo.autosave_params(&session.document.meta.id);
            self.library.autosave_worker.enqueue(AutosaveJob {
                root,
                autosave_gen,
                saved_at,
                hold_existing: self.ui_state.modals.recovery_prompt.is_some(),
                doc: session.document.clone(),
                revision,
                now_unix: current_unix_seconds(),
            });
        }
    }

    pub(super) fn tick(&mut self, assets: &mut GameAssets) -> bool {
        self.frame_index = self.frame_index.wrapping_add(1);
        let mut updated = false;
        if let CatalogLoadState::Ready(cat) = self.assets.catalog_loader.poll()
            && self
                .assets
                .catalog
                .as_ref()
                .is_none_or(|prev| !Arc::ptr_eq(prev, cat))
        {
            self.ui_state
                .prefs
                .favorite_furniture
                .resolve_legacy(|scope, id| cat.furniture_by_catalog(scope, id).is_some());
            self.assets.catalog = Some(Arc::clone(cat));
            self.refresh_designs();
            if !self.assets.excel_dropped {
                assets.drop_excel_reader();
                self.assets.excel_dropped = true;
            }
            updated = true;
        }
        let designs_open = self.ui_state.dock.bottom_dock_open
            && self.ui_state.dock.bottom_tab == crate::ui::editor::BottomDockTab::Designs;
        if designs_open && !self.library.designs_tab_was_open {
            self.refresh_designs();
            updated = true;
        }
        self.library.designs_tab_was_open = designs_open;
        if self.poll_manual_save_result() {
            updated = true;
        }
        self.tick_autosave();
        updated
    }

    pub(super) fn pump_icon_atlas(
        &mut self,
        assets: &GameAssets,
        ui: &UiOverlay,
        ctx: &ID3D11DeviceContext,
    ) -> Result<()> {
        const MAX_IN_FLIGHT_ICONS: usize = 16;
        if self.assets.icon_atlas.pending_count() == 0
            && self
                .assets
                .icon_decoder
                .as_ref()
                .is_none_or(|d| !d.has_work())
        {
            return Ok(());
        }
        let decoder = self
            .assets
            .icon_decoder
            .get_or_insert_with(|| AsyncIconDecoder::new(assets.fast_sqpack()));
        let start = Instant::now();
        let budget = Duration::from_micros(ICON_UPLOAD_BUDGET_US);
        for idx in 0..MAX_ICON_UPLOADS_PER_FRAME {
            if idx > 0 && start.elapsed() >= budget {
                break;
            }
            let Some(cell) = decoder.pop_ready() else {
                break;
            };
            if let Some(rgba) = cell.premul_rgba {
                ui.upload_icon_atlas_cell(ctx, cell.op.dst_px, [ICON_SIZE, ICON_SIZE], &rgba)?;
                self.assets.icon_atlas.mark_uploaded(
                    cell.op.icon_id,
                    cell.op.slot,
                    self.frame_index,
                );
            } else {
                self.assets.icon_atlas.mark_missing(cell.op.icon_id);
            }
        }
        let queued = decoder.in_flight_count();
        if queued < MAX_IN_FLIGHT_ICONS && self.assets.icon_atlas.pending_count() > 0 {
            let ops = self
                .assets
                .icon_atlas
                .plan_uploads(MAX_IN_FLIGHT_ICONS - queued);
            decoder.submit(&ops);
        }
        Ok(())
    }

    pub(super) fn compute_gizmo_basis(
        &self,
        camera: &Camera,
        show_furniture: bool,
    ) -> Option<GizmoBasis> {
        if !show_furniture || self.viewport.arbitrator.mode() != WorkspaceMode::Edit {
            return None;
        }
        if !matches!(
            self.viewport.arbitrator.tool(),
            EditTool::Move | EditTool::Rotate
        ) {
            return None;
        }
        let scope = self.session.active_scope();
        let origin = self.selection_centroid_cached()?;
        let local_yaw = match self.view_flags.coord_space {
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

    /// [`selection_centroid`] of the current selection through the per-selection slot cache.
    pub(super) fn selection_centroid_cached(&self) -> Option<[f32; 3]> {
        let scope = self.session.active_scope();
        let objects = self.session.document.scope_objects(scope);
        let mut cache = self.selection_summary.borrow_mut();
        match cache.get(&self.session).centroid(objects) {
            Some(centroid) => centroid,
            None => selection_centroid(
                &self.session.document,
                scope,
                self.session.selection.ordered_ids(),
            ),
        }
    }

    pub(in crate::window) fn refresh_validation(&mut self) {
        let scope = self.session.active_scope();
        let rev = self.session.history.current_revision();
        let has_catalog = self.assets.catalog.is_some();
        let tri_count = self.live.shell_collision().triangles.len();
        let key = (rev, scope, has_catalog, tri_count);
        if self.cached_validation_key == Some(key) {
            return;
        }
        self.cached_validation = validate_preset(
            &self.session.document,
            scope,
            self.assets.catalog.as_deref(),
            Some(self.live.shell_collision()),
        );
        self.cached_validation_key = Some(key);
    }

    pub(super) fn refresh_designs(&mut self) {
        self.library.designs = self.library.design_repo.list_with_catalog(
            Some(self.session.active_scope()),
            self.assets.catalog.as_deref(),
        );
    }

    pub(in crate::window) fn reset_graphics_for_new_device(&mut self, scene: &crate::scene::Scene) {
        self.overlay = None;
        self.live.sync_from_scene(scene);
    }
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
}

#[cfg(test)]
#[path = "../../tests/sqpack/editor_publication/mod.rs"]
mod publication_tests;
