use crate::editor::designs::PlacementTarget;
use std::collections::{HashMap, HashSet};

use glam::Vec3;
use windows::Win32::Foundation::HWND;

use super::{EditorRuntime, ViewportEnv};
use crate::assets::GameAssets;
use crate::assets::pcb::{PCB_MAT_FLOOR, PCB_MAT_TABLETOP};
use crate::editor::EditorSession;
use crate::editor::command::{EditOp, MergeKey, ObjectFlagsPatch};
use crate::editor::delta::SceneDelta;
use crate::editor::designs::build_design_from_objects;
use crate::editor::document::{PlacedObject, PresetDocument, PresetId, group_subtree_ids};
use crate::editor::interchange::{
    build_shopping_list, export_shopping_csv_for_lang, export_shopping_markdown_for_lang,
};
use crate::editor::picking::PickRay;
use crate::editor::repo::current_unix_seconds;
use crate::housing_scene::ids::{
    ExteriorSurroundings, GroupId, HouseSize, HousingDistrict, ObjectId, SceneOwner, ZoneScope,
};
use crate::i18n::UiLanguage;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::settings::{AppSettings, DisplayModeSetting};
use crate::ui::editor::{EditorUiCommand, PendingUnsavedAction, ShoppingListFormat};
use crate::ui::{UiOverlay, WindowCommand};
use crate::window::arbitration::{ArbitrationEvent, GhostState};
use crate::window::drag::DragState;
use crate::window::file_dialog::{
    FileFilter, open_file_dialog, open_files_dialog, pick_folder_dialog, save_file_dialog,
};

pub(in crate::window) struct CommandDispatchEnv<'a> {
    pub hwnd: HWND,
    pub drag: &'a DragState,
    pub renderer: &'a mut Renderer,
    pub assets: &'a mut GameAssets,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub cli_render: &'a mut crate::launch::LaunchRenderOverrides,
    pub limit_inactive_fps: &'a mut bool,
    pub settings: &'a mut AppSettings,
    pub settings_save_now: &'a mut bool,
    pub pending_window_cmd: &'a mut Option<WindowCommand>,
    pub ui: &'a mut UiOverlay,
    pub quit: &'a mut bool,
}

impl EditorRuntime {
    pub(in crate::window) fn dispatch_ui_commands(
        &mut self,
        commands: Vec<EditorUiCommand>,
        mut env: CommandDispatchEnv<'_>,
    ) {
        for cmd in commands {
            self.dispatch_one_command(cmd, &mut env);
            if *env.quit {
                break;
            }
        }
        if !*env.quit {
            self.poll_pending_preset(&mut env);
        }
        self.report_index_warning(false);
    }

    fn dispatch_one_command(&mut self, cmd: EditorUiCommand, env: &mut CommandDispatchEnv<'_>) {
        if !self.scene_ready()
            && !matches!(
                cmd,
                EditorUiCommand::RequestExitApp
                    | EditorUiCommand::ConfirmQuitApp
                    | EditorUiCommand::PickGameInstallDir
                    | EditorUiCommand::PickExtraGameDir
                    | EditorUiCommand::RemoveExtraGameDir(_)
                    | EditorUiCommand::RestartApp
                    | EditorUiCommand::OpenLogsFolder
                    | EditorUiCommand::SetVerboseLogging(_)
                    | EditorUiCommand::ResolveUnsaved {
                        action: PendingUnsavedAction::CloseApp,
                        ..
                    }
                    | EditorUiCommand::SavePreset
            )
        {
            return;
        }
        match cmd {
            EditorUiCommand::SetWorkspaceMode(_)
            | EditorUiCommand::SetTool(_)
            | EditorUiCommand::SetCoordSpace(_)
            | EditorUiCommand::SetSnapSettings(_)
            | EditorUiCommand::SetActiveScope(_)
            | EditorUiCommand::SetShowLightHelpers(_)
            | EditorUiCommand::SetShowSnapGrid(_)
            | EditorUiCommand::SetShowValidationHighlights(_)
            | EditorUiCommand::SetAutoAttachWallMounted(_)
            | EditorUiCommand::SetUiScale(_)
            | EditorUiCommand::SetUiLanguage(_)
            | EditorUiCommand::SetWheelMode(_)
            | EditorUiCommand::SetKeyBinding(..)
            | EditorUiCommand::ResetKeyBinding(_)
            | EditorUiCommand::ClearKeyBinding(_)
            | EditorUiCommand::ResetAllKeyBindings
            | EditorUiCommand::PickGameInstallDir
            | EditorUiCommand::PickExtraGameDir
            | EditorUiCommand::RemoveExtraGameDir(_)
            | EditorUiCommand::OpenLogsFolder
            | EditorUiCommand::SetVerboseLogging(_)
            | EditorUiCommand::RestartApp
            | EditorUiCommand::ResetAppSettings
            | EditorUiCommand::RequestExitApp
            | EditorUiCommand::ConfirmQuitApp
            | EditorUiCommand::Undo
            | EditorUiCommand::Redo
            | EditorUiCommand::UndoSteps(_)
            | EditorUiCommand::RedoSteps(_)
            | EditorUiCommand::SetCatalogLanguage(_)
            | EditorUiCommand::RetryCatalogLoad
            | EditorUiCommand::ArmPlacementGhost { .. }
            | EditorUiCommand::CancelPlacementGhost => {
                self.handle_workspace_and_catalog_cmd(cmd, env);
            }
            EditorUiCommand::SaveCustomDesign { .. }
            | EditorUiCommand::ImportCustomDesigns
            | EditorUiCommand::OverwriteCustomDesign(_)
            | EditorUiCommand::RenameCustomDesign { .. }
            | EditorUiCommand::DeleteCustomDesign(_)
            | EditorUiCommand::ArmDesignGhost(_) => {
                self.handle_custom_design_cmd(cmd, env);
            }
            EditorUiCommand::CreateBlankPreset { .. }
            | EditorUiCommand::OpenPreset(_)
            | EditorUiCommand::SavePreset
            | EditorUiCommand::SavePresetAs { .. }
            | EditorUiCommand::DuplicatePreset(_)
            | EditorUiCommand::RenamePreset { .. }
            | EditorUiCommand::SoftDeletePreset(_)
            | EditorUiCommand::RestoreTrashEntry { .. }
            | EditorUiCommand::PurgeTrashEntry { .. }
            | EditorUiCommand::EmptyTrash
            | EditorUiCommand::ImportJsonFile
            | EditorUiCommand::ExportJsonFile { .. }
            | EditorUiCommand::ExportShoppingList { .. }
            | EditorUiCommand::ResolveUnsaved { .. }
            | EditorUiCommand::RestoreRecovery(_)
            | EditorUiCommand::DiscardRecovery(_) => {
                self.handle_preset_io_cmd(cmd, env);
            }
            EditorUiCommand::SelectObjects { .. }
            | EditorUiCommand::ClearSelection
            | EditorUiCommand::FocusSelected
            | EditorUiCommand::FocusObject(_)
            | EditorUiCommand::ToggleObjectHidden { .. }
            | EditorUiCommand::SetObjectsHidden { .. }
            | EditorUiCommand::ToggleObjectLocked { .. }
            | EditorUiCommand::SetObjectsLocked { .. }
            | EditorUiCommand::UnhideAll
            | EditorUiCommand::DeleteObjects(_)
            | EditorUiCommand::DeleteSelected
            | EditorUiCommand::DuplicateSelected
            | EditorUiCommand::GroupSelected { .. }
            | EditorUiCommand::UngroupSelected
            | EditorUiCommand::UngroupGroup(_)
            | EditorUiCommand::ToggleGroupCollapsed { .. }
            | EditorUiCommand::ToggleGroupHidden { .. }
            | EditorUiCommand::ToggleGroupLocked { .. } => {
                self.handle_selection_outliner_cmd(cmd, env);
            }
            EditorUiCommand::SetObjectsVfxDisabled { ids, vfx_disabled } => {
                self.apply_objects_vfx_disabled(ids, vfx_disabled, env);
            }
            _ => self.handle_transform_and_appearance_cmd(cmd, env),
        }
    }

    fn handle_workspace_and_catalog_cmd(
        &mut self,
        cmd: EditorUiCommand,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        match cmd {
            EditorUiCommand::SetWorkspaceMode(mode) => {
                let mut vp = ViewportEnv {
                    hwnd: env.hwnd,
                    drag: env.drag,
                    renderer: env.renderer,
                    assets: env.assets,
                    camera: env.camera,
                    options: env.options,
                    ui: env.ui,
                    camera_locked: false,
                };
                self.set_workspace_mode(mode, &mut vp);
            }
            EditorUiCommand::SetTool(tool) => {
                let _ = self.arbitrator.handle(ArbitrationEvent::SetTool(tool));
            }
            EditorUiCommand::SetCoordSpace(space) => self.coord_space = space,
            EditorUiCommand::SetSnapSettings(snap) => {
                self.snap_memory.remember(snap);
                self.session.snap = snap;
                if let Some(mut g) = self.active_ghost() {
                    g.surface_snap = !snap.free_float;
                    let _ = self.arbitrator.handle(ArbitrationEvent::ArmGhost(g));
                }
            }
            EditorUiCommand::SetActiveScope(scope) => self.switch_active_scope(scope, env),
            EditorUiCommand::SetShowLightHelpers(v) => self.show_light_helpers = v,
            EditorUiCommand::SetShowSnapGrid(v) => self.show_snap_grid = v,
            EditorUiCommand::SetShowValidationHighlights(v) => {
                self.show_validation_highlights = v;
                env.settings.interface.show_validation_highlights = v;
                *env.settings_save_now = true;
            }
            EditorUiCommand::SetAutoAttachWallMounted(v) => {
                self.auto_attach_wall_mounted = v;
                env.settings.interface.auto_attach_wall_mounted = v;
                *env.settings_save_now = true;
            }
            EditorUiCommand::SetUiScale(scale) => {
                self.ui_state.ui_scale_override = scale;
                env.ui.set_ui_scale_override(scale);
                env.settings.interface.ui_scale_override = scale;
                *env.settings_save_now = true;
            }
            EditorUiCommand::SetUiLanguage(lang) => {
                self.ui_state.ui_lang = lang;
                env.settings.interface.ui_language = Some(lang);
                *env.settings_save_now = true;
            }
            EditorUiCommand::SetWheelMode(mode) => {
                self.arbitrator.set_wheel_mode(mode);
                self.ui_state.wheel_mode = mode;
                env.settings.camera.wheel_mode = mode;
                *env.settings_save_now = true;
            }
            EditorUiCommand::SetKeyBinding(action, combo) => {
                self.apply_set_key_binding(action, combo, env);
            }
            EditorUiCommand::ResetKeyBinding(action) => {
                let restored = env.settings.keybinds.reset_action(action);
                self.ui_state.keybinds = env.settings.keybinds.clone();
                *env.settings_save_now = true;
                let lang = self.ui_state.ui_lang;
                let name = action.label(lang);
                let key = restored.display_label();
                self.show_toast(lang.tf("cmd.keybind_reset", &[("name", name), ("key", &key)]));
            }
            EditorUiCommand::ClearKeyBinding(action) => {
                env.settings.keybinds.clear_action(action);
                self.ui_state.keybinds = env.settings.keybinds.clone();
                *env.settings_save_now = true;
                let lang = self.ui_state.ui_lang;
                let name = action.label(lang);
                self.show_toast(lang.tf("cmd.keybind_cleared", &[("name", name)]));
            }
            EditorUiCommand::ResetAllKeyBindings => {
                env.settings.keybinds.reset_all();
                self.ui_state.keybinds = env.settings.keybinds.clone();
                *env.settings_save_now = true;
                self.show_toast(self.ui_state.ui_lang.t("cmd.keybind_reset_all"));
            }
            EditorUiCommand::PickGameInstallDir => self.pick_game_install_dir(env),
            EditorUiCommand::PickExtraGameDir => self.pick_extra_game_dir(env),
            EditorUiCommand::RemoveExtraGameDir(path) => self.remove_extra_game_dir(&path, env),
            EditorUiCommand::PreviewFfxivCfgPath(path) => self.preview_ffxiv_cfg(&path, env),
            EditorUiCommand::PickFfxivCfgFile => self.pick_ffxiv_cfg_file(env),
            EditorUiCommand::ApplyFfxivCfgImport { include_display } => {
                self.apply_ffxiv_cfg_import(include_display, env)
            }
            EditorUiCommand::CancelFfxivCfgImport => {
                self.ui_state.ffxiv_cfg_import = None;
            }
            EditorUiCommand::OpenLogsFolder => self.open_logs_folder(env.hwnd),
            EditorUiCommand::SetVerboseLogging(verbose) => {
                self.ui_state.verbose_logging = verbose;
                env.settings.interface.verbose_logging = verbose;
                *env.settings_save_now = true;
            }
            EditorUiCommand::RestartApp => self.restart_app(env),
            EditorUiCommand::ResetAppSettings => self.reset_app_settings(env),
            EditorUiCommand::RequestExitApp => self.prompt_exit_app(),
            EditorUiCommand::ConfirmQuitApp => {
                self.ui_state.quit_confirm_open = false;
                *env.quit = true;
            }
            EditorUiCommand::Undo => self.step_history(true, 1, env),
            EditorUiCommand::Redo => self.step_history(false, 1, env),
            EditorUiCommand::UndoSteps(steps) => self.step_history(true, steps, env),
            EditorUiCommand::RedoSteps(steps) => self.step_history(false, steps, env),
            EditorUiCommand::SetCatalogLanguage(lang) => {
                self.reload_catalog(env.assets.fast_sqpack(), Some(lang));
                tracing::info!(target: "mirage_prism::editor::commands", operation = "catalog_language", language = ?lang, "Catalog language changed");
                env.settings.interface.game_language = Some(lang);
                *env.settings_save_now = true;
            }
            EditorUiCommand::RetryCatalogLoad => {
                self.reload_catalog(
                    env.assets.fast_sqpack(),
                    env.settings.interface.game_language,
                );
            }
            EditorUiCommand::ArmPlacementGhost {
                scope,
                catalog_id,
                item_id,
            } => self.arm_placement_ghost(scope, catalog_id, item_id, env),
            EditorUiCommand::CancelPlacementGhost => self.cancel_placement_ghost(env),
            _ => {}
        }
    }

    fn step_history(&mut self, undo: bool, steps: usize, env: &mut CommandDispatchEnv<'_>) {
        for _ in 0..steps {
            let can_step = if undo {
                self.session.history.can_undo()
            } else {
                self.session.history.can_redo()
            };
            if !can_step {
                break;
            }
            let ok = if undo {
                self.transition_session(env, EditorSession::undo)
            } else {
                self.transition_session(env, EditorSession::redo)
            };
            if !ok {
                break;
            }
        }
    }

    fn reset_app_settings(&mut self, env: &mut CommandDispatchEnv<'_>) {
        let fav_stains = env.settings.interface.favorite_stains.clone();
        let fav_furniture = env.settings.interface.favorite_furniture.clone();
        let mut defaults = AppSettings::default();
        defaults.interface.favorite_stains = fav_stains;
        defaults.interface.favorite_furniture = fav_furniture;

        self.preview
            .reset_graphics_housing_ssao(defaults.graphics.enable_housing_ssao);
        defaults.graphics.apply_to_render_options(env.options);
        env.options.max_fps = defaults.display.max_fps;
        *env.limit_inactive_fps = defaults.display.limit_inactive_fps;
        env.cli_render.apply_to_options(env.options, true);
        self.preview.apply_atmosphere(
            self.session.document.atmosphere,
            env.renderer.weather_catalog(),
            env.renderer.default_weather_id(),
            env.options,
        );

        env.camera.move_speed = defaults.camera.move_speed;
        if let Some(fov) = env.cli_render.fov_deg {
            env.camera.set_hfov_deg(fov);
        } else {
            env.camera.reset_retail_fov();
        }
        self.arbitrator.set_wheel_mode(defaults.camera.wheel_mode);

        let resolved_lang = defaults.resolved_ui_language();
        self.ui_state.ui_lang = resolved_lang;
        self.ui_state.verbose_logging = defaults.interface.verbose_logging;
        self.ui_state
            .set_font_size_px(defaults.interface.font_size_px);
        self.ui_state.ui_scale_override = defaults.interface.ui_scale_override;
        self.ui_state.wheel_mode = defaults.camera.wheel_mode;
        self.ui_state.keybinds = defaults.keybinds.clone();
        self.ui_state.capturing_keybind = None;
        self.ui_state.ffxiv_cfg_import = None;
        self.show_validation_highlights = defaults.interface.show_validation_highlights;
        self.auto_attach_wall_mounted = defaults.interface.auto_attach_wall_mounted;
        env.ui
            .set_ui_scale_override(defaults.interface.ui_scale_override);

        self.reload_catalog(env.assets.fast_sqpack(), None);
        *env.pending_window_cmd = Some(WindowCommand::SetBorderlessFullscreen(
            defaults.display.mode == DisplayModeSetting::BorderlessWindowed,
        ));
        *env.settings = defaults;
        *env.settings_save_now = true;
        self.show_toast(resolved_lang.t("cmd.settings_reset"));
    }

    fn pick_game_install_dir(&mut self, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.ui_lang;
        let initial = self
            .ui_state
            .configured_game_dir
            .as_deref()
            .filter(|p| p.is_dir())
            .or_else(|| {
                (!self.ui_state.active_game_dir.as_os_str().is_empty()
                    && self.ui_state.active_game_dir.is_dir())
                .then_some(self.ui_state.active_game_dir.as_path())
            });
        let title = lang.t("cmd.game_dir_dialog_title");
        let Some(picked) = pick_folder_dialog(Some(env.hwnd), title, initial) else {
            return;
        };
        match crate::game_path::inspect_game_dir(&picked) {
            Ok(info) => {
                env.settings.game_dir = Some(info.game_dir.clone());
                env.settings.onboarding_completed = true;
                self.ui_state.configured_game_dir = Some(info.game_dir);
                self.refresh_detected_ffxiv_cfgs();
                *env.settings_save_now = true;
                self.show_toast(lang.t("cmd.game_dir_saved"));
            }
            Err(crate::game_path::GameDirError::PreDawntrail { version }) => {
                let ver = version.as_deref().unwrap_or("unknown");
                self.show_warning_toast(lang.tf("cmd.game_dir_pre_dawntrail", &[("ver", ver)]));
            }
            Err(_) => {
                self.show_warning_toast(lang.t("cmd.game_dir_sqpack_missing"));
            }
        }
    }

    fn preview_ffxiv_cfg(&mut self, path: &std::path::Path, env: &CommandDispatchEnv<'_>) {
        use mirage_housing::ffxiv_cfg::{
            FfxivCfgEdition, build_ffxiv_cfg_import_plan, load_ffxiv_cfg,
        };
        let lang = self.ui_state.ui_lang;
        match load_ffxiv_cfg(path) {
            Ok(raw) => {
                let edition = FfxivCfgEdition::from_path(path);
                let plan = build_ffxiv_cfg_import_plan(
                    path,
                    edition,
                    &raw,
                    env.settings.display,
                    env.settings.graphics,
                    lang,
                );
                self.ui_state.ffxiv_cfg_import = Some(crate::ui::editor::FfxivCfgImportUiState {
                    plan,
                    include_display: true,
                });
            }
            Err(err) => {
                crate::logging::report_input_error("ffxiv_cfg_read", &err);
                let err_str = err.to_string();
                self.show_warning_toast(
                    lang.tf("cmd.ffxiv_cfg_load_failed", &[("error", err_str.as_str())]),
                );
            }
        }
    }

    fn pick_ffxiv_cfg_file(&mut self, env: &CommandDispatchEnv<'_>) {
        let lang = self.ui_state.ui_lang;
        let filters = [FileFilter {
            label: lang.t("cmd.ffxiv_cfg_filter"),
            pattern: "*.cfg",
        }];
        let title = lang.t("cmd.ffxiv_cfg_dialog_title");
        let initial_dir = self
            .ui_state
            .detected_ffxiv_cfgs
            .first()
            .and_then(|d| d.path.parent());
        if let Some(picked) = open_file_dialog(Some(env.hwnd), title, &filters, initial_dir) {
            self.preview_ffxiv_cfg(&picked, env);
        }
    }

    fn apply_ffxiv_cfg_import(&mut self, include_display: bool, env: &mut CommandDispatchEnv<'_>) {
        let Some(import_state) = self.ui_state.ffxiv_cfg_import.take() else {
            return;
        };
        let lang = self.ui_state.ui_lang;
        let before = *env.options;
        let target_graphics = import_state.plan.target_graphics.sanitized();
        let prev_housing_ssao = env.settings.graphics.enable_housing_ssao;
        env.settings.graphics = target_graphics;
        env.settings.graphics.apply_to_render_options(env.options);
        if env.settings.graphics.enable_housing_ssao != prev_housing_ssao {
            self.preview
                .set_graphics_housing_ssao(env.settings.graphics.enable_housing_ssao);
        }
        self.preview.apply_atmosphere(
            self.session.document.atmosphere,
            env.renderer.weather_catalog(),
            env.renderer.default_weather_id(),
            env.options,
        );

        let mut applied_count = import_state.plan.graphics_changes.len();
        if include_display {
            let target_display = import_state.plan.target_display.sanitized();
            env.settings.display = target_display;
            env.options.max_fps = target_display.max_fps;
            *env.limit_inactive_fps = target_display.limit_inactive_fps;
            *env.pending_window_cmd = Some(match target_display.mode {
                DisplayModeSetting::BorderlessWindowed => {
                    WindowCommand::SetBorderlessFullscreen(true)
                }
                DisplayModeSetting::Windowed => WindowCommand::SetWindowedResolution(
                    target_display.windowed_width,
                    target_display.windowed_height,
                ),
            });
            applied_count += import_state.plan.display_changes.len();
        }

        env.cli_render.release_edited_options(before, *env.options);
        *env.settings_save_now = true;
        let count_str = applied_count.to_string();
        self.show_toast(lang.tf("cmd.ffxiv_cfg_applied", &[("count", count_str.as_str())]));
    }

    fn pick_extra_game_dir(&mut self, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.ui_lang;
        let title = lang.t("cmd.extra_game_dir_dialog_title");
        let Some(picked) = pick_folder_dialog(Some(env.hwnd), title, None) else {
            return;
        };
        let info = match crate::game_path::inspect_language_client_dir(&picked) {
            Ok(info) => info,
            Err(_) => {
                self.show_warning_toast(lang.t("cmd.game_dir_sqpack_missing"));
                return;
            }
        };
        if info.languages.is_empty() {
            self.show_warning_toast(lang.t("cmd.extra_game_dir_no_exd"));
            return;
        }
        let same_as_primary = !self.ui_state.active_game_dir.as_os_str().is_empty()
            && crate::game_path::paths_same(&self.ui_state.active_game_dir, &info.game_dir);
        if same_as_primary
            || self
                .extra_sqpacks
                .iter()
                .any(|(p, _)| crate::game_path::paths_same(p, &info.game_dir))
        {
            self.show_warning_toast(lang.t("cmd.extra_game_dir_duplicate"));
            return;
        }
        let Some(pack) = crate::game_path::open_fast_sqpack(&info.game_dir) else {
            self.show_warning_toast(lang.t("cmd.extra_game_dir_open_failed"));
            return;
        };
        let langs_summary = crate::game_path::format_languages_summary(&info.languages);
        self.extra_sqpacks.push((info.game_dir.clone(), pack));
        self.ui_state
            .extra_game_dirs
            .push((info.game_dir.clone(), info.languages));
        env.settings.extra_game_dirs.push(info.game_dir);
        self.refresh_detected_ffxiv_cfgs();
        *env.settings_save_now = true;
        self.reload_catalog(
            env.assets.fast_sqpack(),
            env.settings.interface.game_language,
        );
        self.show_toast(lang.tf("cmd.extra_game_dir_added", &[("langs", &langs_summary)]));
    }

    fn remove_extra_game_dir(&mut self, path: &std::path::Path, env: &mut CommandDispatchEnv<'_>) {
        self.extra_sqpacks
            .retain(|(p, _)| !crate::game_path::paths_same(p, path));
        self.ui_state
            .extra_game_dirs
            .retain(|(p, _)| !crate::game_path::paths_same(p, path));
        env.settings
            .extra_game_dirs
            .retain(|p| !crate::game_path::paths_same(p, path));
        self.refresh_detected_ffxiv_cfgs();
        *env.settings_save_now = true;
        self.reload_catalog(
            env.assets.fast_sqpack(),
            env.settings.interface.game_language,
        );
        self.show_toast(self.ui_state.ui_lang.t("cmd.extra_game_dir_removed"));
    }

    fn open_logs_folder(&mut self, hwnd: HWND) {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, w};

        let Some(directory) = crate::logging::log_dir() else {
            return;
        };
        let path = HSTRING::from(directory.as_os_str());
        let opened =
            // SAFETY: hwnd belongs to this window; the verb and folder path live throughout the call.
            unsafe { ShellExecuteW(Some(hwnd), w!("open"), &path, None, None, SW_SHOWNORMAL) };
        if opened.0 as isize <= 32 {
            tracing::warn!(target: "mirage_prism::editor::commands", operation = "open_log_folder",
                shell_code = opened.0 as isize, "Could not open log folder");
            self.show_warning_toast(self.ui_state.ui_lang.t("cmd.open_logs_failed"));
        }
    }

    fn restart_app(&mut self, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.ui_lang;
        if self.session.is_dirty() {
            self.show_warning_toast(lang.t("cmd.restart_unsaved"));
            return;
        }
        if let Err(err) = crate::settings::save_settings(self.repo.root(), env.settings) {
            tracing::error!(target: "mirage_prism::editor::commands", operation = "settings_save_before_restart", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
            self.show_warning_toast(lang.t("cmd.restart_save_settings_failed"));
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            self.show_warning_toast(lang.t("cmd.restart_exe_not_found"));
            return;
        };
        if let Err(err) = std::process::Command::new(exe).spawn() {
            tracing::error!(target: "mirage_prism::editor::commands", operation = "restart_spawn", os_error = err.raw_os_error(), "Editor operation failed");
            self.show_warning_toast(lang.t("cmd.restart_spawn_failed"));
            return;
        }
        tracing::info!(target: "mirage_prism::editor::commands", operation = "restart_spawn", "Application restarting");
        *env.quit = true;
    }

    fn apply_set_key_binding(
        &mut self,
        action: crate::keybinds::ShortcutAction,
        combo: crate::keybinds::KeyCombo,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let lang = self.ui_state.ui_lang;
        match env.settings.keybinds.assign(action, combo) {
            crate::keybinds::RebindOutcome::RejectedModifierRequired => {
                self.show_warning_toast(lang.t("cmd.keybind_camera_single_key"));
            }
            crate::keybinds::RebindOutcome::RejectedReserved => {
                self.show_warning_toast(lang.t("cmd.keybind_reserved"));
            }
            crate::keybinds::RebindOutcome::Bound {
                combo: bound,
                moved_from,
                swapped,
            } => {
                self.ui_state.keybinds = env.settings.keybinds.clone();
                *env.settings_save_now = true;
                let target_name = action.label(lang);
                let key = bound.display_label();
                let msg = match moved_from {
                    Some(other) => {
                        let other_name = other.label(lang);
                        let template = if swapped {
                            "cmd.keybind_bound_swapped"
                        } else {
                            "cmd.keybind_bound_unbound"
                        };
                        lang.tf(
                            template,
                            &[
                                ("target", target_name),
                                ("key", &key),
                                ("other", other_name),
                            ],
                        )
                    }
                    None => lang.tf(
                        "cmd.keybind_bound",
                        &[("target", target_name), ("key", &key)],
                    ),
                };
                self.show_toast(msg);
            }
        }
    }

    fn arm_placement_ghost(
        &mut self,
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let lang = self.ui_state.ui_lang;
        if scope != self.session.active_scope() {
            self.show_warning_toast(furniture_zone_changed_toast(lang));
            return;
        }
        if let Err(err) = self.validate_placement_row(scope, catalog_id, item_id) {
            tracing::error!(target: "mirage_prism::editor::commands", operation = "placement_validate", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
            self.show_warning_toast(lang.t("cmd.placement_invalid_furniture"));
            return;
        }
        self.placement_target = Some(PlacementTarget::Furniture {
            scope,
            catalog_id,
            item_id,
        });
        self.ghost_elev_y = 0.0;
        self.prewarm_catalog_radius(env.renderer, env.assets, scope, catalog_id);
        let ghost = GhostState {
            yaw_rad: 0.0,
            elev_y: 0.0,
            surface_snap: !self.session.snap.free_float,
        };
        let mut vp = ViewportEnv {
            hwnd: env.hwnd,
            drag: env.drag,
            renderer: env.renderer,
            assets: env.assets,
            camera: env.camera,
            options: env.options,
            ui: env.ui,
            camera_locked: false,
        };
        self.handle_arbitration_event(ArbitrationEvent::ArmGhost(ghost), None, None, &mut vp);
    }

    fn cancel_placement_ghost(&mut self, env: &mut CommandDispatchEnv<'_>) {
        self.ghost_hover = None;
        self.placement_target = None;
        if self.active_ghost().is_none() {
            return;
        }
        let mut vp = ViewportEnv {
            hwnd: env.hwnd,
            drag: env.drag,
            renderer: env.renderer,
            assets: env.assets,
            camera: env.camera,
            options: env.options,
            ui: env.ui,
            camera_locked: false,
        };
        self.handle_arbitration_event(
            ArbitrationEvent::Escape {
                ui_wants_keyboard: false,
                has_selection: false,
            },
            None,
            None,
            &mut vp,
        );
    }

    fn selected_objects_in_scope(&self) -> Vec<PlacedObject> {
        let scope = self.session.active_scope();
        let objs = self.session.document.scope_objects(scope);
        self.session
            .selection
            .ordered_ids()
            .iter()
            .filter_map(|&id| objs.iter().find(|o| o.id == id).cloned())
            .collect()
    }

    fn handle_custom_design_cmd(&mut self, cmd: EditorUiCommand, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.ui_lang;
        let now_unix = current_unix_seconds();
        let now_ms = now_unix.saturating_mul(1000);
        match cmd {
            EditorUiCommand::SaveCustomDesign { name } => self.save_custom_design(name, now_ms),
            EditorUiCommand::ImportCustomDesigns => self.import_custom_designs(now_ms, env.hwnd),
            EditorUiCommand::OverwriteCustomDesign(id) => self.overwrite_custom_design(id, now_ms),
            EditorUiCommand::RenameCustomDesign { id, new_name } => {
                match self.design_repo.rename_with_catalog(
                    &id,
                    &new_name,
                    self.catalog.as_deref(),
                    now_unix,
                ) {
                    Ok(updated) => {
                        if let Some(armed) = self
                            .placement_target
                            .as_mut()
                            .and_then(PlacementTarget::design_mut)
                            && armed.id == id
                        {
                            armed.name = updated.name.clone();
                        }
                        self.refresh_designs();
                        self.show_toast(lang.tf("cmd.design_renamed", &[("name", &updated.name)]));
                    }
                    Err(err) => {
                        self.show_toast(
                            lang.tf("cmd.design_rename_failed", &[("error", &err.to_string())]),
                        );
                    }
                }
            }
            EditorUiCommand::DeleteCustomDesign(id) => match self.design_repo.delete(&id) {
                Ok(()) => {
                    if self
                        .placement_target
                        .as_ref()
                        .is_some_and(|t| t.is_design(&id))
                    {
                        self.cancel_placement_ghost(env);
                    }
                    self.refresh_designs();
                    self.show_toast(lang.t("cmd.design_deleted"));
                }
                Err(err) => {
                    self.show_toast(
                        lang.tf("cmd.design_delete_failed", &[("error", &err.to_string())]),
                    );
                }
            },
            EditorUiCommand::ArmDesignGhost(id) => self.arm_design_ghost(id, env),
            _ => {}
        }
    }

    fn import_custom_designs(&mut self, now_ms: u64, hwnd: HWND) {
        let lang = self.ui_state.ui_lang;
        let Some(catalog) = self.catalog.as_deref() else {
            self.show_warning_toast(lang.t("cmd.design_import_catalog_loading"));
            return;
        };
        let filters = [FileFilter {
            label: lang.t("cmd.design_import_filter"),
            pattern: "*.json",
        }];
        let title = lang.t("cmd.design_import_title");
        let paths = open_files_dialog(Some(hwnd), title, &filters, None);
        if paths.is_empty() {
            return;
        }
        let mut imported = 0usize;
        let mut failed = 0usize;
        let mut last_design = None;
        for path in &paths {
            match self.design_repo.import_design_file(path, catalog, now_ms) {
                Ok(design) => {
                    imported += 1;
                    last_design = Some(design);
                }
                Err(err) => {
                    failed += 1;
                    crate::logging::report_input_error("custom_design_import", &err);
                }
            }
        }
        if imported > 0 {
            self.refresh_designs();
        }
        if imported == 1
            && failed == 0
            && let Some(design) = last_design
        {
            let count = design.items.len().to_string();
            self.show_toast(lang.tf(
                "cmd.design_imported_one",
                &[("name", &design.name), ("count", &count)],
            ));
        } else if imported > 0 && failed == 0 {
            let count = imported.to_string();
            self.show_toast(lang.tf("cmd.design_imported_many", &[("count", &count)]));
        } else if imported > 0 {
            let imp_str = imported.to_string();
            let fail_str = failed.to_string();
            self.show_warning_toast(lang.tf(
                "cmd.design_imported_partial",
                &[("imported", &imp_str), ("failed", &fail_str)],
            ));
        } else {
            self.show_warning_toast(lang.t("cmd.design_import_failed"));
        }
    }

    fn save_custom_design(&mut self, name: String, now_ms: u64) {
        let lang = self.ui_state.ui_lang;
        let objects = self.selected_objects_in_scope();
        if objects.is_empty() {
            self.show_toast(lang.t("cmd.design_select_to_save"));
            return;
        }
        let trimmed = name.trim();
        let clean_name = if trimmed.is_empty() {
            lang.t("cmd.design_default_name").to_owned()
        } else {
            trimmed.to_owned()
        };
        let id = self.design_repo.allocate_unique_id(&clean_name);
        let scope = self.session.active_scope();
        match build_design_from_objects(id, clean_name, scope, &objects, now_ms)
            .and_then(|design| self.design_repo.save(&design).map(|_| design))
        {
            Ok(saved) => {
                self.refresh_designs();
                let count = saved.items.len().to_string();
                self.show_toast(lang.tf(
                    "cmd.design_saved",
                    &[("name", &saved.name), ("count", &count)],
                ));
            }
            Err(err) => {
                self.show_toast(lang.tf("cmd.design_save_failed", &[("error", &err.to_string())]));
            }
        }
    }

    fn overwrite_custom_design(&mut self, id: PresetId, now_ms: u64) {
        let lang = self.ui_state.ui_lang;
        let objects = self.selected_objects_in_scope();
        if objects.is_empty() {
            self.show_toast(lang.t("cmd.design_select_to_overwrite"));
            return;
        }
        match self.design_repo.overwrite_items_with_catalog(
            &id,
            self.session.active_scope(),
            &objects,
            self.catalog.as_deref(),
            now_ms,
        ) {
            Ok(updated) => {
                if self
                    .placement_target
                    .as_ref()
                    .is_some_and(|t| t.is_design(&id))
                {
                    self.placement_target =
                        Some(PlacementTarget::Design(Box::new(updated.clone())));
                }
                self.refresh_designs();
                let count = updated.items.len().to_string();
                self.show_toast(lang.tf(
                    "cmd.design_overwritten",
                    &[("name", &updated.name), ("count", &count)],
                ));
            }
            Err(err) => {
                self.show_toast(lang.tf(
                    "cmd.design_overwrite_failed",
                    &[("error", &err.to_string())],
                ));
            }
        }
    }

    fn arm_design_ghost(&mut self, id: PresetId, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.ui_lang;
        match self
            .design_repo
            .load_with_catalog(&id, self.catalog.as_deref())
        {
            Ok(design) => {
                let scope = self.session.active_scope();
                if let Err(err) = design.require_scope(scope).and_then(|()| {
                    design.items.iter().try_for_each(|item| {
                        self.validate_placement_row(scope, item.catalog_id, item.item_id)
                    })
                }) {
                    tracing::error!(target: "mirage_prism::editor::commands", operation = "design_validate", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                    self.show_warning_toast(design_zone_mismatch_toast(lang));
                    return;
                }
                self.prewarm_radii_for_design(env.renderer, env.assets, scope, &design);
                self.placement_target = Some(PlacementTarget::Design(Box::new(design)));
                self.ghost_elev_y = 0.0;
                let ghost = GhostState {
                    yaw_rad: 0.0,
                    elev_y: 0.0,
                    surface_snap: !self.session.snap.free_float,
                };
                let mut vp = ViewportEnv {
                    hwnd: env.hwnd,
                    drag: env.drag,
                    renderer: env.renderer,
                    assets: env.assets,
                    camera: env.camera,
                    options: env.options,
                    ui: env.ui,
                    camera_locked: false,
                };
                self.handle_arbitration_event(
                    ArbitrationEvent::ArmGhost(ghost),
                    None,
                    None,
                    &mut vp,
                );
            }
            Err(err) => {
                self.show_toast(lang.tf("cmd.design_load_failed", &[("error", &err.to_string())]));
            }
        }
    }

    fn handle_preset_io_cmd(&mut self, cmd: EditorUiCommand, env: &mut CommandDispatchEnv<'_>) {
        let now_unix = current_unix_seconds();
        if matches!(
            cmd,
            EditorUiCommand::OpenPreset(_)
                | EditorUiCommand::ImportJsonFile
                | EditorUiCommand::CreateBlankPreset { .. }
                | EditorUiCommand::RestoreRecovery(_)
        ) {
            self.pending_preset = None;
        }
        match cmd {
            EditorUiCommand::CreateBlankPreset {
                name,
                size,
                district,
                renovation_row_id,
            } => self.create_and_open_blank(name, size, district, renovation_row_id, now_unix, env),
            EditorUiCommand::OpenPreset(id) => {
                if self.session.is_dirty() {
                    self.ui_state
                        .prompt_unsaved(PendingUnsavedAction::OpenPreset(id));
                } else {
                    self.open_preset_now(&id, env);
                }
            }
            EditorUiCommand::SavePreset => self.save_active_preset(),
            EditorUiCommand::SavePresetAs { new_name } => self.save_preset_as(new_name, now_unix),
            EditorUiCommand::DuplicatePreset(id) => self.duplicate_preset_now(&id, now_unix),
            EditorUiCommand::RenamePreset { id, new_name } => {
                self.rename_preset_now(&id, new_name, now_unix);
            }
            EditorUiCommand::SoftDeletePreset(id) => self.soft_delete_preset_now(&id, now_unix),
            EditorUiCommand::RestoreTrashEntry { size, file_name } => {
                self.restore_trash_entry_now(size, &file_name, now_unix);
            }
            EditorUiCommand::PurgeTrashEntry { size, file_name } => {
                self.purge_trash_entry_now(size, &file_name);
            }
            EditorUiCommand::EmptyTrash => self.empty_trash_now(),
            EditorUiCommand::ImportJsonFile => {
                if self.session.is_dirty() {
                    self.ui_state
                        .prompt_unsaved(PendingUnsavedAction::ImportJson);
                } else {
                    self.import_json_now(now_unix, env);
                }
            }
            EditorUiCommand::ExportJsonFile { preset_id } => {
                self.export_json_file(preset_id.as_ref(), env.hwnd);
            }
            EditorUiCommand::ExportShoppingList { format } => {
                self.export_shopping_list(format, env.hwnd);
            }
            EditorUiCommand::ResolveUnsaved { action, save_first } => {
                self.resolve_unsaved(action, save_first, now_unix, env);
            }
            EditorUiCommand::RestoreRecovery(id) => {
                if self.session.is_dirty() {
                    self.ui_state
                        .prompt_unsaved(PendingUnsavedAction::RestoreRecovery(id));
                } else {
                    self.restore_recovery(&id, env);
                }
            }
            EditorUiCommand::DiscardRecovery(id) => self.discard_recovery_now(&id),
            _ => {}
        }
    }

    fn save_preset_as(&mut self, new_name: String, now_unix: u64) {
        let lang = self.ui_state.ui_lang;
        let mut cloned = self
            .gesture_checkpoint
            .as_ref()
            .unwrap_or(&self.session)
            .document
            .clone();
        cloned.meta.id = self.repo.allocate_unique_id(&new_name);
        cloned.meta.name = new_name;
        cloned.meta.created_at_unix = now_unix;
        match self
            .repo
            .save_with_catalog(&mut cloned, self.catalog.as_deref(), now_unix)
        {
            Ok(_) => {
                if let Some(checkpoint) = &mut self.gesture_checkpoint {
                    checkpoint.document.meta = cloned.meta.clone();
                    checkpoint.mark_saved();
                }
                self.session.document.meta = cloned.meta;
                self.session.mark_saved();
                let name = self.session.document.meta.name.clone();
                let interior = self.session.budget_status(ZoneScope::Interior);
                let exterior = self.session.budget_status(ZoneScope::Exterior);
                let (msg, is_warning) =
                    super::format_save_toast(lang, true, &name, interior, exterior);
                if is_warning {
                    self.show_warning_toast(msg);
                } else {
                    self.show_toast(msg);
                }
            }
            Err(err) => {
                self.show_warning_toast(
                    lang.tf("cmd.preset_save_failed", &[("error", &err.to_string())]),
                );
            }
        }
    }

    fn duplicate_preset_now(&mut self, id: &PresetId, now_unix: u64) {
        let lang = self.ui_state.ui_lang;
        match self
            .repo
            .duplicate_with_catalog(id, None, self.catalog.as_deref(), now_unix)
        {
            Ok(dup) => {
                self.show_toast(lang.tf("cmd.preset_duplicated", &[("name", &dup.meta.name)]));
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "preset_duplicate", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(lang.t("cmd.preset_duplicate_failed"));
            }
        }
    }

    fn soft_delete_preset_now(&mut self, id: &PresetId, now_unix: u64) {
        let lang = self.ui_state.ui_lang;
        match self.repo.soft_delete(id, now_unix) {
            Ok(entry) => {
                self.ui_state.invalidate_trash_cache();
                self.show_toast(lang.tf("cmd.preset_moved_to_trash", &[("name", &entry.name)]));
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "preset_delete", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(lang.t("cmd.preset_delete_failed"));
            }
        }
    }

    fn restore_trash_entry_now(&mut self, size: HouseSize, file_name: &str, now_unix: u64) {
        let lang = self.ui_state.ui_lang;
        match self.repo.restore_from_trash_with_catalog(
            size,
            file_name,
            self.catalog.as_deref(),
            now_unix,
        ) {
            Ok(doc) => {
                self.ui_state.invalidate_trash_cache();
                self.show_toast(lang.tf("cmd.trash_restored", &[("name", &doc.meta.name)]));
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "preset_restore", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(lang.t("cmd.trash_restore_failed"));
            }
        }
    }

    fn purge_trash_entry_now(&mut self, size: HouseSize, file_name: &str) {
        let lang = self.ui_state.ui_lang;
        match self.repo.purge_trash(size, file_name) {
            Ok(()) => {
                self.ui_state.invalidate_trash_cache();
                self.show_toast(lang.t("cmd.trash_purged"));
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "trash_purge", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(lang.t("cmd.trash_purge_failed"));
            }
        }
    }

    fn empty_trash_now(&mut self) {
        let lang = self.ui_state.ui_lang;
        match self.repo.empty_trash() {
            Ok(n) => {
                self.ui_state.invalidate_trash_cache();
                self.show_toast(trash_emptied_toast(lang, n));
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "trash_empty", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(lang.t("cmd.trash_empty_failed"));
            }
        }
    }

    fn discard_recovery_now(&mut self, id: &PresetId) {
        if let Err(err) = self.repo.discard_recovery(id) {
            tracing::error!(target: "mirage_prism::editor::io", operation = "recovery_discard", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
            self.show_warning_toast(self.ui_state.ui_lang.t("cmd.recovery_discard_failed"));
        } else {
            self.ui_state
                .set_recovery_prompt(super::recovery::pending_prompt(&self.repo, id));
        }
    }

    fn rename_preset_now(&mut self, id: &PresetId, new_name: String, now_unix: u64) {
        let lang = self.ui_state.ui_lang;
        let patch = crate::editor::repo::PresetMetadataPatch {
            name: new_name.clone(),
            description: self
                .repo
                .get_summary(id)
                .map(|s| s.description.clone())
                .unwrap_or_default(),
            tags: self
                .repo
                .get_summary(id)
                .map(|s| s.tags.clone())
                .unwrap_or_default(),
        };
        match self
            .repo
            .update_metadata_with_catalog(id, patch, self.catalog.as_deref(), now_unix)
        {
            Ok(_) => {
                if self.session.document.meta.id == *id {
                    self.session.document.meta.name = new_name;
                }
                self.show_toast(lang.t("cmd.preset_renamed"));
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "preset_rename", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(lang.t("cmd.preset_rename_failed"));
            }
        }
    }

    fn create_and_open_blank(
        &mut self,
        name: String,
        size: HouseSize,
        district: HousingDistrict,
        renovation_row_id: u16,
        now_unix: u64,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        match self.repo.create_blank_with_catalog(
            name,
            size,
            district,
            self.catalog.as_deref(),
            now_unix,
        ) {
            Ok(mut doc) => {
                if renovation_row_id > 0 {
                    doc.shell.renovation_row_id = renovation_row_id;
                    doc.interior.fixtures.renovation_row_id = renovation_row_id;
                    let _ =
                        self.repo
                            .save_with_catalog(&mut doc, self.catalog.as_deref(), now_unix);
                }
                self.activate_preset(doc, true, None, env);
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "preset_create", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(self.ui_state.ui_lang.t("cmd.preset_create_failed"));
            }
        }
    }

    fn open_preset_now(&mut self, id: &PresetId, env: &mut CommandDispatchEnv<'_>) {
        match self.repo.resolve_existing_path(id) {
            Ok(path) => self.request_preset(&path, None, env),
            Err(err) => {
                crate::logging::report_input_error("preset_open", &err);
                self.show_warning_toast(self.ui_state.ui_lang.t("cmd.preset_open_failed"));
            }
        }
    }

    fn import_json_now(&mut self, now_unix: u64, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.ui_lang;
        let filters = [FileFilter {
            label: lang.t("cmd.import_json_filter"),
            pattern: "*.json;*.mprism.json",
        }];
        let title = lang.t("cmd.import_json_title");
        let Some(path) = open_file_dialog(Some(env.hwnd), title, &filters, None) else {
            return;
        };
        self.request_preset(&path, Some(now_unix), env);
    }

    fn export_json_file(&mut self, preset_id: Option<&PresetId>, hwnd: HWND) {
        let lang = self.ui_state.ui_lang;
        let doc = match preset_id {
            Some(id) if *id != self.session.document.meta.id => {
                match self.repo.load_with_catalog(id, self.catalog.as_deref()) {
                    Ok(d) => d,
                    Err(err) => {
                        crate::logging::report_input_error("preset_export_read", &err);
                        self.show_warning_toast(lang.t("cmd.export_json_load_failed"));
                        return;
                    }
                }
            }
            _ => self.session.document.clone(),
        };
        let default_name = format!("{}.json", doc.meta.id.as_str());
        let filters = [FileFilter {
            label: "MakePlace / Mirage Prism JSON (*.json)",
            pattern: "*.json",
        }];
        let title = lang.t("cmd.export_json_title");
        let Some(dst) = save_file_dialog(
            Some(hwnd),
            title,
            &filters,
            Some("json"),
            Some(&default_name),
            None,
        ) else {
            return;
        };
        match self
            .repo
            .export_json_file_with_catalog(&doc, self.catalog.as_deref(), &dst)
        {
            Ok(()) => {
                tracing::info!(target: "mirage_prism::editor::io", operation = "preset_export", "Preset exported");
                let path = dst.display().to_string();
                self.show_toast(lang.tf("cmd.export_json_done", &[("path", &path)]));
            }
            Err(err) => {
                crate::logging::report_input_error("preset_export", &err);
                self.show_warning_toast(lang.t("cmd.export_json_failed"));
            }
        }
    }

    fn export_shopping_list(&mut self, format: ShoppingListFormat, hwnd: HWND) {
        let lang = self.ui_state.ui_lang;
        let scope = self.session.active_scope();
        let list = build_shopping_list(&self.session.document, scope);
        let catalog = self.catalog.clone();
        let resolve_item = |catalog_id: u16, item_id: u32| -> String {
            catalog
                .as_deref()
                .and_then(|c| c.furniture_by_catalog(scope, catalog_id))
                .map(|e| e.name.clone())
                .unwrap_or_else(|| shopping_fallback_item_name(lang, catalog_id, item_id))
        };
        let resolve_stain = |stain_id: u8| -> String {
            if stain_id == 0 {
                return lang.t("cmd.shopping_stain_none").to_owned();
            }
            catalog
                .as_deref()
                .and_then(|c| c.stain_by_id(stain_id))
                .map(|s| s.name.clone())
                .unwrap_or_else(|| shopping_fallback_stain_name(lang, stain_id))
        };
        let (ext, filter_label, pattern, title) = shopping_dialog_meta(lang, format);
        let text = match format {
            ShoppingListFormat::Csv => {
                export_shopping_csv_for_lang(&list, lang, resolve_item, resolve_stain)
            }
            ShoppingListFormat::Markdown => {
                export_shopping_markdown_for_lang(&list, lang, resolve_item, resolve_stain)
            }
        };
        let default_name = format!("{}-shopping.{ext}", self.session.document.meta.id.as_str());
        let filters = [FileFilter {
            label: filter_label,
            pattern,
        }];
        let Some(dst) = save_file_dialog(
            Some(hwnd),
            title,
            &filters,
            Some(ext),
            Some(&default_name),
            None,
        ) else {
            return;
        };
        match std::fs::write(&dst, text) {
            Ok(()) => {
                let path = dst.display().to_string();
                self.show_toast(lang.tf("cmd.shopping_list_saved", &[("path", &path)]));
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "shopping_list_write", os_error = err.raw_os_error(), "Editor operation failed");
                self.show_warning_toast(lang.t("cmd.shopping_list_save_failed"));
            }
        }
    }

    fn resolve_unsaved(
        &mut self,
        action: PendingUnsavedAction,
        save_first: bool,
        now_unix: u64,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        if save_first {
            self.save_active_preset();
            if self.session.is_dirty() {
                return;
            }
        }
        match action {
            PendingUnsavedAction::CloseApp => *env.quit = true,
            PendingUnsavedAction::NewPreset => {
                let shell = &self.session.document.shell;
                self.ui_state
                    .open_new_preset_modal(shell.size, shell.district);
            }
            PendingUnsavedAction::OpenPreset(id) => self.open_preset_now(&id, env),
            PendingUnsavedAction::ImportJson => self.import_json_now(now_unix, env),
            PendingUnsavedAction::RestoreRecovery(id) => self.restore_recovery(&id, env),
        }
    }

    fn handle_selection_outliner_cmd(
        &mut self,
        cmd: EditorUiCommand,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let now_ms = self.now_ms();
        let scope = self.session.active_scope();
        match cmd {
            EditorUiCommand::SelectObjects {
                ids,
                mode,
                drill_down,
            } => {
                let prev = self.session.selection.ordered_ids().to_vec();
                self.session.select(&ids, mode, drill_down);
                self.auto_attach_deselected_wall_items(
                    &prev,
                    env.renderer,
                    env.assets,
                    env.options,
                );
                self.switch_to_scene_tab_on_selection();
            }
            EditorUiCommand::ClearSelection => {
                let prev = self.session.selection.ordered_ids().to_vec();
                self.session.selection.clear();
                self.auto_attach_deselected_wall_items(
                    &prev,
                    env.renderer,
                    env.assets,
                    env.options,
                );
            }
            EditorUiCommand::FocusSelected => {
                let ids = self.session.selection.ordered_ids().to_vec();
                self.frame_objects(&ids, env.renderer, env.camera);
            }
            EditorUiCommand::FocusObject(id) => {
                self.frame_objects(&[id], env.renderer, env.camera);
            }
            EditorUiCommand::ToggleObjectHidden { .. }
            | EditorUiCommand::SetObjectsHidden { .. }
            | EditorUiCommand::ToggleObjectLocked { .. }
            | EditorUiCommand::SetObjectsLocked { .. }
            | EditorUiCommand::UnhideAll => self.handle_object_flag_cmd(cmd, scope, env),
            EditorUiCommand::DeleteObjects(ids) => {
                let mut counts = (0, 0);
                if self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    let (deleted, skipped, deltas) = delete_unlocked_objects(session, &ids, now_ms);
                    counts = (deleted, skipped);
                    Ok(deltas)
                }) {
                    self.show_delete_toast(counts.0, counts.1);
                }
            }
            EditorUiCommand::DeleteSelected => {
                let mut counts = (0, 0);
                if self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    let (deleted, skipped, deltas) = session.delete_selected(now_ms)?;
                    counts = (deleted, skipped);
                    Ok(deltas)
                }) {
                    self.show_delete_toast(counts.0, counts.1);
                }
            }
            EditorUiCommand::DuplicateSelected => {
                self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.duplicate_selected([0.25, 0., 0.25], now_ms)
                });
            }
            EditorUiCommand::GroupSelected { name } => {
                let _ = self.session.group_selected(name, now_ms);
            }
            EditorUiCommand::UngroupSelected => {
                let _ = self.session.ungroup_selected(now_ms);
            }
            EditorUiCommand::UngroupGroup(gid) => self.ungroup_group(gid, now_ms),
            EditorUiCommand::ToggleGroupCollapsed { id, collapsed } => {
                if let Some(g) = self
                    .session
                    .document
                    .scope_groups_mut(scope)
                    .iter_mut()
                    .find(|g| g.id == id)
                {
                    g.collapsed = collapsed;
                }
            }
            EditorUiCommand::ToggleGroupHidden { id, hidden } => {
                self.toggle_group_hidden(id, hidden, now_ms, env);
            }
            EditorUiCommand::ToggleGroupLocked { id, locked } => {
                self.toggle_group_locked(id, locked, now_ms);
            }
            _ => {}
        }
    }

    fn handle_object_flag_cmd(
        &mut self,
        cmd: EditorUiCommand,
        scope: ZoneScope,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        match cmd {
            EditorUiCommand::ToggleObjectHidden { id, hidden } => {
                let patch = ObjectFlagsPatch {
                    id,
                    locked: None,
                    hidden: Some(hidden),
                    vfx_disabled: None,
                    label: None,
                    group_id: None,
                };
                self.apply_object_flag_patches(vec![patch], "Toggle visibility", None, true, env);
            }
            EditorUiCommand::SetObjectsHidden { ids, hidden } => {
                let patches = build_flag_patches(
                    &self.session.document,
                    scope,
                    &ids,
                    Some(hidden),
                    None,
                    None,
                );
                if !patches.is_empty() {
                    let label = if hidden { "Hide items" } else { "Show items" };
                    self.apply_object_flag_patches(patches, label, None, true, env);
                }
            }
            EditorUiCommand::ToggleObjectLocked { id, locked } => {
                let patch = ObjectFlagsPatch {
                    id,
                    locked: Some(locked),
                    hidden: None,
                    vfx_disabled: None,
                    label: None,
                    group_id: None,
                };
                self.apply_object_flag_patches(vec![patch], "Toggle lock", None, false, env);
            }
            EditorUiCommand::SetObjectsLocked { ids, locked } => {
                let patches = build_flag_patches(
                    &self.session.document,
                    scope,
                    &ids,
                    None,
                    Some(locked),
                    None,
                );
                if !patches.is_empty() {
                    let label = if locked { "Lock items" } else { "Unlock items" };
                    self.apply_object_flag_patches(patches, label, None, false, env);
                }
            }
            EditorUiCommand::UnhideAll => {
                let ops = build_unhide_all_ops(&self.session.document, scope);
                self.execute_flag_and_group_ops(ops, "Unhide all", None, false, env);
            }
            _ => {}
        }
    }

    fn apply_objects_vfx_disabled(
        &mut self,
        ids: Vec<ObjectId>,
        vfx_disabled: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let patches = build_flag_patches(
            &self.session.document,
            scope,
            &ids,
            None,
            None,
            Some(vfx_disabled),
        );
        if !patches.is_empty() {
            let label = if vfx_disabled {
                "Disable VFX"
            } else {
                "Enable VFX"
            };
            self.apply_object_flag_patches(patches, label, None, false, env);
        }
    }

    fn apply_object_flag_patches(
        &mut self,
        entries: Vec<ObjectFlagsPatch>,
        label: &str,
        merge_key: Option<MergeKey>,
        prune_selection: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let mut ops = sync_group_hidden_ops(&self.session.document, scope, &entries);
        ops.insert(0, EditOp::SetEditorFlags { scope, entries });
        self.execute_flag_and_group_ops(ops, label, merge_key, prune_selection, env);
    }

    fn execute_flag_and_group_ops(
        &mut self,
        ops: Vec<EditOp>,
        label: &str,
        merge_key: Option<MergeKey>,
        prune_selection: bool,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        if ops.is_empty() {
            return;
        }
        let scope = self.session.active_scope();
        let now_ms = self.now_ms();
        self.edit_scene(env.renderer, env.assets, env.options, |session| {
            let deltas = session.history.execute(
                &mut session.document,
                &session.selection,
                label,
                merge_key,
                now_ms,
                ops,
            )?;
            if prune_selection {
                session.selection.prune(&session.document, scope);
                session.history.set_last_selection_after(&session.selection);
            }
            Ok(deltas)
        });
    }

    fn ungroup_group(&mut self, gid: GroupId, now_ms: u64) {
        let scope = self.session.active_scope();
        let patches: Vec<ObjectFlagsPatch> = self
            .session
            .document
            .scope_objects(scope)
            .iter()
            .filter(|o| o.group_id == Some(gid))
            .map(|o| ObjectFlagsPatch {
                id: o.id,
                locked: None,
                hidden: None,
                vfx_disabled: None,
                label: None,
                group_id: Some(None),
            })
            .collect();
        let mut ops = Vec::new();
        if !patches.is_empty() {
            ops.push(EditOp::SetEditorFlags {
                scope,
                entries: patches,
            });
        }
        ops.push(EditOp::RemoveGroup { scope, id: gid });
        let _ = self.session.history.execute(
            &mut self.session.document,
            &self.session.selection,
            "Ungroup",
            None,
            now_ms,
            ops,
        );
    }

    fn toggle_group_hidden(
        &mut self,
        gid: GroupId,
        hidden: bool,
        _now_ms: u64,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        let ops = build_toggle_group_hidden_ops(&self.session.document, scope, gid, hidden);
        self.execute_flag_and_group_ops(ops, "Toggle group visibility", None, true, env);
    }

    fn toggle_group_locked(&mut self, gid: GroupId, locked: bool, now_ms: u64) {
        let scope = self.session.active_scope();
        let Some(mut group) = self
            .session
            .document
            .scope_groups(scope)
            .iter()
            .find(|g| g.id == gid)
            .cloned()
        else {
            return;
        };
        group.locked = locked;
        let _ = self.session.history.execute(
            &mut self.session.document,
            &self.session.selection,
            "Toggle group lock",
            None,
            now_ms,
            vec![EditOp::UpsertGroup { scope, group }],
        );
    }

    fn handle_transform_and_appearance_cmd(
        &mut self,
        cmd: EditorUiCommand,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        match cmd {
            EditorUiCommand::BeginTransformGesture { .. }
            | EditorUiCommand::PreviewTransformGesture { .. }
            | EditorUiCommand::CommitTransformGesture
            | EditorUiCommand::CancelTransformGesture => {
                self.handle_transform_gesture_cmd(cmd, env);
            }
            EditorUiCommand::DyeSelected { .. }
            | EditorUiCommand::SetObjectCustomData { .. }
            | EditorUiCommand::SetRenovation { .. }
            | EditorUiCommand::SetShellSizeDistrict { .. }
            | EditorUiCommand::ConfirmHouseSizeReset { .. }
            | EditorUiCommand::SetInteriorFixtures { .. }
            | EditorUiCommand::SetExteriorFixtures { .. }
            | EditorUiCommand::SetExteriorEntrance { .. }
            | EditorUiCommand::SetExteriorSurroundings(_) => {
                self.handle_appearance_and_shell_cmd(cmd, env);
            }
            _ => self.handle_immediate_transform_cmd(cmd, env),
        }
    }

    fn handle_transform_gesture_cmd(
        &mut self,
        cmd: EditorUiCommand,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let scope = self.session.active_scope();
        match cmd {
            EditorUiCommand::BeginTransformGesture { label } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                if editable.is_empty() {
                    return;
                }
                let objects = self.session.document.scope_objects(scope);
                let initial: Vec<(ObjectId, crate::editor::document::Transform3D)> = editable
                    .iter()
                    .filter_map(|&id| {
                        objects
                            .iter()
                            .find(|o| o.id == id)
                            .map(|o| (id, o.transform))
                    })
                    .collect();
                if self.begin_transform(env.renderer, env.assets, env.options, label, &editable) {
                    self.prewarm_radii_for_objects(env.renderer, env.assets, scope, &editable);
                    self.active_gesture_ids = editable;
                    self.active_gesture_initial = initial;
                }
            }
            EditorUiCommand::PreviewTransformGesture { entries } => {
                if entries.is_empty()
                    || !entries
                        .iter()
                        .all(|(id, _)| self.active_gesture_ids.contains(id))
                {
                    return;
                }
                self.preview_transform(env.renderer, env.assets, env.options, entries);
            }
            EditorUiCommand::CommitTransformGesture | EditorUiCommand::CancelTransformGesture => {
                let commit = matches!(cmd, EditorUiCommand::CommitTransformGesture);
                self.finish_inspector_drag(env.renderer, env.assets, env.options, commit);
            }
            _ => {}
        }
    }

    pub(in crate::window) fn cancel_inspector_drag(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
    ) {
        let inspector = &mut self.ui_state.inspector;
        let single = inspector.active_single_drag.take();
        let multi = inspector.active_multi_drag.take();
        if single.is_some() || multi.is_some() || !self.active_gesture_initial.is_empty() {
            self.finish_inspector_drag(renderer, assets, options, false);
        }
    }

    fn finish_inspector_drag(
        &mut self,
        renderer: &mut Renderer,
        assets: &mut GameAssets,
        options: &mut RenderOptions,
        commit: bool,
    ) {
        let initial = std::mem::take(&mut self.active_gesture_initial);
        self.active_gesture_ids.clear();
        if initial.is_empty() {
            return;
        }
        self.finish_transform_drag(renderer, assets, options, &initial, commit);
    }

    fn handle_immediate_transform_cmd(
        &mut self,
        cmd: EditorUiCommand,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        use crate::editor::transforms::{
            align_objects, distribute_objects, mirror_objects, rotate_objects, translate_objects,
        };

        let scope = self.session.active_scope();
        match cmd {
            EditorUiCommand::SetObjectTransform { id, transform } => {
                self.execute_snapped_transforms(
                    env,
                    "Set transform",
                    Some(MergeKey::Nudge(vec![id])),
                    false,
                    vec![(id, transform)],
                );
            }
            EditorUiCommand::TranslateSelected {
                delta,
                space,
                merge,
            } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = translate_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    delta,
                    space,
                    self.session.selection.primary(),
                    self.session.snap,
                );
                let merge_key = merge.then_some(MergeKey::Nudge(editable));
                self.execute_snapped_transforms(env, "Move furniture", merge_key, false, entries);
            }
            EditorUiCommand::RotateSelected { delta_rad, pivot } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = rotate_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    delta_rad,
                    pivot,
                    self.session.selection.primary(),
                    self.session.snap,
                );
                self.execute_snapped_transforms(env, "Rotate furniture", None, false, entries);
            }
            EditorUiCommand::DropSelectedToFloor => {
                self.drop_selected_to_floor(env);
            }
            EditorUiCommand::AlignSelected { axis, mode } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = align_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    axis,
                    mode,
                    self.session.selection.primary(),
                );
                self.execute_snapped_transforms(env, "Align furniture", None, true, entries);
            }
            EditorUiCommand::DistributeSelected { axis } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = distribute_objects(&self.session.document, scope, &editable, axis);
                self.execute_snapped_transforms(env, "Distribute furniture", None, true, entries);
            }
            EditorUiCommand::MirrorSelected {
                axis,
                mirror_rotation,
            } => {
                let (editable, _) = self
                    .session
                    .selection
                    .partition_editable(&self.session.document, scope);
                let entries = mirror_objects(
                    &self.session.document,
                    scope,
                    &editable,
                    axis,
                    mirror_rotation,
                );
                self.execute_snapped_transforms(env, "Mirror furniture", None, true, entries);
            }
            _ => {}
        }
    }

    fn handle_appearance_and_shell_cmd(
        &mut self,
        cmd: EditorUiCommand,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let now_ms = self.now_ms();
        match cmd {
            EditorUiCommand::DyeSelected { stain } => {
                self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.dye_selected(stain, now_ms)
                });
            }
            EditorUiCommand::SetObjectCustomData {
                id,
                material_item_key,
                sgb_state,
                object_data,
            } => {
                let prev_preview = self.preview;
                let prev_sgb = self
                    .session
                    .document
                    .scope_objects(self.session.active_scope())
                    .iter()
                    .find(|obj| obj.id == id)
                    .map(|obj| obj.sgb_state);
                if let Some(prev) = prev_sgb {
                    self.preview.release_sgb_state_if_changed(prev, sgb_state);
                }
                if !self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.set_custom_data(id, material_item_key, sgb_state, *object_data, now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            EditorUiCommand::SetRenovation { renovation_row_id } => {
                let prev_preview = self.preview;
                self.preview.release_territory();
                if !self.transition_session(env, |session| {
                    let mut shell = session.document.shell.clone();
                    let mut fixtures = session.document.interior.fixtures.clone();
                    shell.renovation_row_id = renovation_row_id;
                    fixtures.renovation_row_id = renovation_row_id;
                    session.set_shell_config(shell, Some(fixtures), now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            EditorUiCommand::SetShellSizeDistrict { size, district } => {
                let prev_preview = self.preview;
                self.preview.release_territory();
                if !self.transition_session(env, |session| {
                    let mut shell = session.document.shell.clone();
                    if size.is_single_room() {
                        shell.active_scope = ZoneScope::Interior;
                    }
                    shell.size = size;
                    shell.district = district;
                    shell.territory_override = None;
                    session.set_shell_config(shell, None, now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            EditorUiCommand::ConfirmHouseSizeReset { size, district } => {
                let prev_preview = self.preview;
                self.preview.release_territory();
                if !self.transition_session(env, |session| {
                    session.reset_for_house_size(size, district, now_ms)
                }) {
                    self.preview = prev_preview;
                }
            }
            EditorUiCommand::SetInteriorFixtures { fixtures } => {
                self.apply_interior_fixtures_cmd(*fixtures, now_ms, env);
            }
            EditorUiCommand::SetExteriorFixtures { fixtures } => {
                self.apply_exterior_fixtures_cmd(*fixtures, now_ms, env);
            }
            EditorUiCommand::SetExteriorEntrance { entrance } => {
                self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.set_exterior_entrance(entrance, now_ms)
                });
            }
            EditorUiCommand::SetExteriorSurroundings(mut surroundings) => {
                if let ExteriorSurroundings::Ward {
                    district,
                    plot_number,
                } = &mut surroundings
                {
                    self.ensure_ward_plots_cached(*district, env.assets);
                    let shell_size = self.session.document.shell.size;
                    if let Some(plots) = self.ui_state.ward_plots_cache.get(district)
                        && !plots.is_empty()
                        && !plots
                            .iter()
                            .any(|p| p.plot_number == *plot_number && p.size == shell_size)
                        && let Some(first_match) = plots.iter().find(|p| p.size == shell_size)
                    {
                        *plot_number = first_match.plot_number;
                    }
                }
                self.edit_scene(env.renderer, env.assets, env.options, |session| {
                    session.set_exterior_surroundings(surroundings, now_ms)
                });
            }
            _ => {}
        }
    }

    fn apply_interior_fixtures_cmd(
        &mut self,
        mut fixtures: crate::db::StoredHouseInterior,
        now_ms: u64,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let size = self.session.document.shell.size;
        if !size.is_single_room()
            && let (Some(cat), Some(ext)) = (
                self.catalog.as_deref(),
                self.session.document.exterior.as_ref(),
            )
            && cat.active_united_exterior(&ext.fixtures, size).is_some()
        {
            fixtures.window_style = ext.fixtures.windows_id as u16;
            fixtures.window_stain = ext.fixtures.windows_stain;
            fixtures.door_style = ext.fixtures.door_id as u16;
            fixtures.door_stain = ext.fixtures.door_stain;
        }
        if fixtures == self.session.document.interior.fixtures {
            return;
        }
        let prev_preview = self.preview;
        self.preview
            .release_interior_fixture_edits(&self.session.document.interior.fixtures, &fixtures);
        if !self.edit_scene(env.renderer, env.assets, env.options, |session| {
            session.set_interior_fixtures(fixtures, now_ms)
        }) {
            self.preview = prev_preview;
        }
    }

    fn apply_exterior_fixtures_cmd(
        &mut self,
        fixtures: crate::db::StoredHouseExterior,
        now_ms: u64,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let size = self.session.document.shell.size;
        let synced_int =
            if !size.is_single_room()
                && let Some(cat) = self.catalog.as_deref()
            {
                let is_united = cat.active_united_exterior(&fixtures, size).is_some();
                let was_united =
                    self.session.document.exterior.as_ref().is_some_and(|ext| {
                        cat.active_united_exterior(&ext.fixtures, size).is_some()
                    });
                if is_united || was_united {
                    let mut next_int = self.session.document.interior.fixtures.clone();
                    next_int.window_style = fixtures.windows_id as u16;
                    next_int.window_stain = fixtures.windows_stain;
                    next_int.door_style = fixtures.door_id as u16;
                    next_int.door_stain = fixtures.door_stain;
                    (next_int != self.session.document.interior.fixtures).then_some(next_int)
                } else {
                    None
                }
            } else {
                None
            };
        let prev_preview = self.preview;
        if let Some(ref next_int) = synced_int {
            self.preview
                .release_interior_fixture_edits(&self.session.document.interior.fixtures, next_int);
        }
        if !self.edit_scene(env.renderer, env.assets, env.options, |session| {
            session.set_exterior_fixtures_with_interior(fixtures, synced_int, now_ms)
        }) {
            self.preview = prev_preview;
        }
    }

    pub(super) fn ensure_ward_plots_cached(
        &mut self,
        district: HousingDistrict,
        assets: &mut GameAssets,
    ) {
        if self
            .ui_state
            .ward_plots_cache
            .get(&district)
            .is_some_and(|plots| !plots.is_empty())
        {
            return;
        }
        match crate::housing_scene::ward_terrain::discover_ward_plots(assets, district) {
            Ok(plots) if !plots.is_empty() => {
                self.ui_state.ward_plots_cache.insert(district, plots);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::commands", operation = "ward_plots_read", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
            }
        }
    }

    fn switch_active_scope(&mut self, scope: ZoneScope, env: &mut CommandDispatchEnv<'_>) {
        let size = self.session.document.shell.size;
        if scope == ZoneScope::Exterior && size.is_single_room() {
            self.show_warning_toast(
                self.ui_state
                    .ui_lang
                    .t("cmd.exterior_unavailable_single_room"),
            );
            return;
        }
        if self.session.document.shell.active_scope == scope {
            return;
        }
        let catalog = self.catalog.clone();
        self.transition_session(env, move |session| {
            let deltas = session.switch_active_scope(scope)?;
            if scope == ZoneScope::Exterior {
                super::ensure_default_exterior_fixtures(&mut session.document, catalog.as_deref());
            }
            Ok(deltas)
        });
        let active_scope = self.session.active_scope();
        if self
            .ui_state
            .catalog
            .role
            .is_some_and(|r| r.scope() != active_scope)
        {
            self.ui_state.catalog.role = None;
        }
    }

    fn drop_selected_to_floor(&mut self, env: &mut CommandDispatchEnv<'_>) {
        let scope = self.session.active_scope();
        let (editable, _) = self
            .session
            .selection
            .partition_editable(&self.session.document, scope);
        if editable.is_empty() {
            return;
        }
        let exclude: Vec<SceneOwner> = editable.iter().map(|&id| SceneOwner::Placed(id)).collect();
        let mut entries = Vec::with_capacity(editable.len());
        for &id in &editable {
            let Some(obj) = self
                .session
                .document
                .scope_objects(scope)
                .iter()
                .find(|o| o.id == id)
            else {
                continue;
            };
            let [px, py, pz] = obj.transform.pos;
            let mut target_y = if scope == ZoneScope::Exterior {
                env.renderer
                    .shell_collision()
                    .raycast_down(Vec3::new(px, py.max(0.0) + 0.5, pz), 32.0, PCB_MAT_FLOOR)
                    .map(|h| h.point.y)
                    .or_else(|| {
                        let ray = PickRay {
                            origin: Vec3::new(px, py + 0.2, pz),
                            dir: -Vec3::Y,
                        };
                        self.live
                            .surface_raycast(
                                env.renderer,
                                env.assets,
                                &ray,
                                &exclude,
                                env.options.show_furniture,
                            )
                            .map(|h| h.world_pos.y)
                    })
                    .unwrap_or(0.0)
            } else {
                let primary_ray = PickRay {
                    origin: Vec3::new(px, py + 0.05, pz),
                    dir: -Vec3::Y,
                };
                self.live
                    .surface_raycast(
                        env.renderer,
                        env.assets,
                        &primary_ray,
                        &exclude,
                        env.options.show_furniture,
                    )
                    .map(|h| h.world_pos.y)
                    .or_else(|| {
                        let fallback_ray = PickRay {
                            origin: Vec3::new(px, py.max(0.0) + 4.0, pz),
                            dir: -Vec3::Y,
                        };
                        self.live
                            .surface_raycast(
                                env.renderer,
                                env.assets,
                                &fallback_ray,
                                &exclude,
                                env.options.show_furniture,
                            )
                            .map(|h| h.world_pos.y)
                    })
                    .or_else(|| {
                        env.renderer
                            .shell_collision()
                            .raycast_down(
                                Vec3::new(px, py.max(0.0) + 4.0, pz),
                                32.0,
                                PCB_MAT_FLOOR | PCB_MAT_TABLETOP,
                            )
                            .map(|h| h.point.y)
                    })
                    .unwrap_or(0.0)
            };
            if target_y.abs() < 1e-4 {
                target_y = 0.0;
            }
            let mut next = obj.transform;
            next.pos[1] = target_y;
            entries.push((id, next));
        }
        if !entries.is_empty() {
            self.execute_snapped_transforms(env, "Drop to floor", None, false, entries);
        }
    }

    fn show_delete_toast(&mut self, deleted: usize, skipped: usize) {
        let undo_key = self
            .ui_state
            .keybinds
            .label(crate::keybinds::ShortcutAction::Undo);
        if let Some((msg, is_warning)) =
            format_delete_toast(self.ui_state.ui_lang, &undo_key, deleted, skipped)
        {
            if is_warning {
                self.show_warning_toast(msg);
            } else {
                self.show_toast(msg);
            }
        }
    }
}

fn build_flag_patches(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
    hidden: Option<bool>,
    locked: Option<bool>,
    vfx_disabled: Option<bool>,
) -> Vec<ObjectFlagsPatch> {
    let id_set: HashSet<ObjectId> = ids.iter().copied().collect();
    if id_set.is_empty() {
        return Vec::new();
    }
    doc.scope_objects(scope)
        .iter()
        .filter(|obj| {
            id_set.contains(&obj.id)
                && (hidden.is_some_and(|h| obj.hidden != h)
                    || locked.is_some_and(|l| obj.locked != l)
                    || vfx_disabled.is_some_and(|v| obj.vfx_disabled != v))
        })
        .map(|obj| ObjectFlagsPatch {
            id: obj.id,
            locked,
            hidden,
            vfx_disabled,
            label: None,
            group_id: None,
        })
        .collect()
}

fn sync_group_hidden_ops(
    doc: &PresetDocument,
    scope: ZoneScope,
    patches: &[ObjectFlagsPatch],
) -> Vec<EditOp> {
    let patched_hidden: HashMap<ObjectId, bool> = patches
        .iter()
        .filter_map(|p| p.hidden.map(|h| (p.id, h)))
        .collect();
    if patched_hidden.is_empty() {
        return Vec::new();
    }
    let groups = doc.scope_groups(scope);
    let objects = doc.scope_objects(scope);
    let mut touched_direct_groups = HashSet::new();
    for obj in objects {
        if patched_hidden.contains_key(&obj.id)
            && let Some(gid) = obj.group_id
        {
            touched_direct_groups.insert(gid);
        }
    }
    let mut ops = Vec::new();
    for group in groups {
        let subtree = group_subtree_ids(groups, group.id);
        if subtree.is_disjoint(&touched_direct_groups) {
            continue;
        }
        let mut member_count = 0usize;
        let mut all_hidden = true;
        for obj in objects {
            if obj.group_id.is_some_and(|gid| subtree.contains(&gid)) {
                member_count += 1;
                let post_hidden = patched_hidden.get(&obj.id).copied().unwrap_or(obj.hidden);
                if !post_hidden {
                    all_hidden = false;
                }
            }
        }
        if member_count > 0 && group.hidden != all_hidden {
            let mut next = group.clone();
            next.hidden = all_hidden;
            ops.push(EditOp::UpsertGroup { scope, group: next });
        }
    }
    ops
}

fn build_toggle_group_hidden_ops(
    doc: &PresetDocument,
    scope: ZoneScope,
    gid: GroupId,
    hidden: bool,
) -> Vec<EditOp> {
    let groups = doc.scope_groups(scope);
    if !groups.iter().any(|g| g.id == gid) {
        return Vec::new();
    }
    let subtree = group_subtree_ids(groups, gid);
    let patches: Vec<ObjectFlagsPatch> = doc
        .scope_objects(scope)
        .iter()
        .filter(|o| o.group_id.is_some_and(|g| subtree.contains(&g)) && o.hidden != hidden)
        .map(|o| ObjectFlagsPatch {
            id: o.id,
            locked: None,
            hidden: Some(hidden),
            vfx_disabled: None,
            label: None,
            group_id: None,
        })
        .collect();

    let mut ops = Vec::new();
    let mut updated_ids = HashSet::new();
    for g in groups {
        if subtree.contains(&g.id) && g.hidden != hidden {
            let mut next = g.clone();
            next.hidden = hidden;
            updated_ids.insert(next.id);
            ops.push(EditOp::UpsertGroup { scope, group: next });
        }
    }
    for op in sync_group_hidden_ops(doc, scope, &patches) {
        if let EditOp::UpsertGroup { group, .. } = &op
            && updated_ids.insert(group.id)
        {
            ops.push(op);
        }
    }
    if !patches.is_empty() {
        ops.push(EditOp::SetEditorFlags {
            scope,
            entries: patches,
        });
    }
    ops
}

fn build_unhide_all_ops(doc: &PresetDocument, scope: ZoneScope) -> Vec<EditOp> {
    let mut ops = Vec::new();
    let patches: Vec<ObjectFlagsPatch> = doc
        .scope_objects(scope)
        .iter()
        .filter(|o| o.hidden)
        .map(|o| ObjectFlagsPatch {
            id: o.id,
            locked: None,
            hidden: Some(false),
            vfx_disabled: None,
            label: None,
            group_id: None,
        })
        .collect();
    if !patches.is_empty() {
        ops.push(EditOp::SetEditorFlags {
            scope,
            entries: patches,
        });
    }
    for g in doc.scope_groups(scope) {
        if g.hidden {
            let mut next = g.clone();
            next.hidden = false;
            ops.push(EditOp::UpsertGroup { scope, group: next });
        }
    }
    ops
}

fn partition_delete_targets(
    doc: &PresetDocument,
    scope: ZoneScope,
    ids: &[ObjectId],
) -> (Vec<ObjectId>, usize) {
    let id_set: HashSet<ObjectId> = ids.iter().copied().collect();
    if id_set.is_empty() {
        return (Vec::new(), 0);
    }
    let locked_groups: HashSet<GroupId> = doc
        .scope_groups(scope)
        .iter()
        .filter(|g| g.locked)
        .map(|g| g.id)
        .collect();
    let mut unlocked = Vec::new();
    let mut skipped = 0usize;
    for obj in doc.scope_objects(scope) {
        if !id_set.contains(&obj.id) {
            continue;
        }
        let group_locked = obj.group_id.is_some_and(|gid| locked_groups.contains(&gid));
        if obj.locked || group_locked {
            skipped += 1;
        } else {
            unlocked.push(obj.id);
        }
    }
    (unlocked, skipped)
}

fn delete_unlocked_objects(
    session: &mut EditorSession,
    ids: &[ObjectId],
    now_ms: u64,
) -> (usize, usize, Vec<SceneDelta>) {
    let scope = session.active_scope();
    let (unlocked, skipped) = partition_delete_targets(&session.document, scope, ids);
    if unlocked.is_empty() {
        return (0, skipped, Vec::new());
    }
    let deleted = unlocked.len();
    let Ok(deltas) = session.history.execute(
        &mut session.document,
        &session.selection,
        "Delete furniture",
        None,
        now_ms,
        vec![EditOp::RemoveObjects {
            scope,
            ids: unlocked,
        }],
    ) else {
        return (0, skipped, Vec::new());
    };
    session.selection.prune(&session.document, scope);
    session.history.set_last_selection_after(&session.selection);
    (deleted, skipped, deltas)
}

fn format_delete_toast(
    lang: UiLanguage,
    undo_key: &str,
    deleted: usize,
    skipped: usize,
) -> Option<(String, bool)> {
    if deleted > 0 {
        let deleted_str = deleted.to_string();
        let mut msg = if undo_key.is_empty() {
            lang.tf("cmd.delete_done", &[("deleted", &deleted_str)])
        } else {
            lang.tf(
                "cmd.delete_done_undo",
                &[("deleted", &deleted_str), ("undo_key", undo_key)],
            )
        };
        if skipped > 0 {
            let skipped_str = skipped.to_string();
            msg.push(' ');
            msg.push_str(&lang.tf("cmd.delete_skipped_suffix", &[("skipped", &skipped_str)]));
        }
        Some((msg, false))
    } else if skipped > 0 {
        let skipped_str = skipped.to_string();
        Some((
            lang.tf("cmd.delete_only_locked", &[("skipped", &skipped_str)]),
            true,
        ))
    } else {
        None
    }
}

pub(super) fn furniture_zone_changed_toast(lang: UiLanguage) -> &'static str {
    lang.t("cmd.furniture_zone_changed")
}

pub(super) fn design_zone_mismatch_toast(lang: UiLanguage) -> &'static str {
    lang.t("cmd.design_zone_mismatch")
}

fn trash_emptied_toast(lang: UiLanguage, count: usize) -> String {
    let count = count.to_string();
    lang.tf("cmd.trash_emptied", &[("count", &count)])
}

fn shopping_fallback_item_name(lang: UiLanguage, catalog_id: u16, item_id: u32) -> String {
    let catalog_id = catalog_id.to_string();
    let item_id = item_id.to_string();
    lang.tf(
        "cmd.shopping_fallback_item",
        &[("catalog_id", &catalog_id), ("item_id", &item_id)],
    )
}

fn shopping_fallback_stain_name(lang: UiLanguage, stain_id: u8) -> String {
    let stain_id = stain_id.to_string();
    lang.tf("cmd.shopping_fallback_stain", &[("stain_id", &stain_id)])
}

fn shopping_dialog_meta(
    lang: UiLanguage,
    format: ShoppingListFormat,
) -> (&'static str, &'static str, &'static str, &'static str) {
    let title = lang.t("cmd.shopping_export_title");
    match format {
        ShoppingListFormat::Csv => ("csv", lang.t("cmd.shopping_filter_csv"), "*.csv", title),
        ShoppingListFormat::Markdown => {
            ("md", lang.t("cmd.shopping_filter_markdown"), "*.md", title)
        }
    }
}

pub(super) fn reposition_camera_for_scope(camera: &mut Camera, scope: ZoneScope, size: HouseSize) {
    let fov_y_rad = camera.fov_y_rad;
    let move_speed = camera.move_speed;
    let mut next = match scope {
        ZoneScope::Interior => Camera::default(),
        ZoneScope::Exterior => match size {
            HouseSize::Small => {
                Camera::look_at(Vec3::new(0.0, 8.5, 22.0), Vec3::new(0.0, 3.0, -2.0))
            }
            HouseSize::Medium => {
                Camera::look_at(Vec3::new(0.0, 10.5, 28.0), Vec3::new(0.0, 3.5, -2.0))
            }
            HouseSize::Large | HouseSize::Apartment | HouseSize::FcRoom => {
                Camera::look_at(Vec3::new(0.0, 13.5, 38.0), Vec3::new(0.0, 4.0, -2.0))
            }
        },
    };
    next.fov_y_rad = fov_y_rad;
    next.move_speed = move_speed;
    *camera = next;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::document::{PresetDocument, Transform3D};
    use crate::housing_scene::ids::HousingDistrict;

    #[test]
    fn batch_flag_patches_and_delete_skip_locked_with_localized_toast() {
        let doc = PresetDocument::new_blank(
            PresetId::new("cmd_test").expect("valid id"),
            "Cmd Test".to_owned(),
            HouseSize::Medium,
            HousingDistrict::Mist,
            0,
        );
        let mut session = EditorSession::new(doc);
        let (id1, _) = session
            .spawn_object(1, 101, Transform3D::default(), 1)
            .unwrap();
        let (id2, _) = session
            .spawn_object(2, 102, Transform3D::default(), 2)
            .unwrap();
        let (id3, _) = session
            .spawn_object(3, 103, Transform3D::default(), 3)
            .unwrap();
        let scope = session.active_scope();

        // Batch hide in 1 Undo op
        let patches = build_flag_patches(
            &session.document,
            scope,
            &[id1, id2, id2],
            Some(true),
            None,
            None,
        );
        assert_eq!(patches.len(), 2);
        session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Hide items",
                None,
                10,
                vec![EditOp::SetEditorFlags {
                    scope,
                    entries: patches,
                }],
            )
            .unwrap();
        assert!(session.document.interior.furniture[0].hidden);
        assert!(session.document.interior.furniture[1].hidden);
        assert!(!session.document.interior.furniture[2].hidden);
        session
            .history
            .undo(&mut session.document, &mut session.selection)
            .unwrap();
        assert!(!session.document.interior.furniture[0].hidden);
        assert!(!session.document.interior.furniture[1].hidden);

        // Lock id2, then delete [id1, id2, id3] -> deletes 2, skips 1, 1 undo restores both
        let lock_patches =
            build_flag_patches(&session.document, scope, &[id2], None, Some(true), None);
        session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Lock items",
                None,
                15,
                vec![EditOp::SetEditorFlags {
                    scope,
                    entries: lock_patches,
                }],
            )
            .unwrap();
        let (deleted, skipped, _) = delete_unlocked_objects(&mut session, &[id1, id2, id3], 20);
        assert_eq!((deleted, skipped), (2, 1));
        assert_eq!(session.document.interior.furniture.len(), 1);
        assert_eq!(session.document.interior.furniture[0].id, id2);

        let (msg_ko, warn_ko) =
            format_delete_toast(UiLanguage::Ko, "Ctrl+Z", deleted, skipped).unwrap();
        assert!(!warn_ko);
        assert_eq!(msg_ko, "2개 삭제됨 · Ctrl+Z 되돌리기 (잠긴 1개 제외)");
        let (msg_en, warn_en) =
            format_delete_toast(UiLanguage::En, "Ctrl+Z", deleted, skipped).unwrap();
        assert!(!warn_en);
        assert_eq!(
            msg_en,
            "Deleted 2 item(s) · Ctrl+Z to undo (1 locked skipped)"
        );
        let (msg_ja, warn_ja) =
            format_delete_toast(UiLanguage::Ja, "Ctrl+Z", deleted, skipped).unwrap();
        assert!(!warn_ja);
        assert_eq!(msg_ja, "2個削除 · Ctrl+Zで元に戻す (固定1個除外)");
        let (msg_unbound, _) = format_delete_toast(UiLanguage::Ko, "", deleted, 0).unwrap();
        assert_eq!(msg_unbound, "2개 삭제됨");

        // Deleting only locked id2 skips 1 and emits warning toast
        let (d2, s2, _) = delete_unlocked_objects(&mut session, &[id2], 25);
        assert_eq!((d2, s2), (0, 1));
        let (w_ko, is_w) = format_delete_toast(UiLanguage::Ko, "Ctrl+Z", d2, s2).unwrap();
        assert!(is_w);
        assert_eq!(w_ko, "잠긴 항목 1개는 삭제되지 않았습니다.");
        let (w_en, is_w_en) = format_delete_toast(UiLanguage::En, "Ctrl+Z", d2, s2).unwrap();
        assert!(is_w_en);
        assert_eq!(w_en, "1 locked item(s) were not deleted.");
        let (w_ja, is_w_ja) = format_delete_toast(UiLanguage::Ja, "Ctrl+Z", d2, s2).unwrap();
        assert!(is_w_ja);
        assert_eq!(w_ja, "固定中の1件は削除されませんでした。");
    }

    #[test]
    fn localized_command_toasts_and_shopping_helpers_cover_all_languages() {
        for lang in UiLanguage::ALL {
            assert!(!furniture_zone_changed_toast(lang).is_empty());
            assert!(!design_zone_mismatch_toast(lang).is_empty());
            let emptied = trash_emptied_toast(lang, 3);
            assert!(emptied.contains('3'));
            let item = shopping_fallback_item_name(lang, 12, 345);
            assert!(item.contains("12") && item.contains("345"));
            let stain = shopping_fallback_stain_name(lang, 7);
            assert!(stain.contains('7'));
            let (csv_ext, csv_filter, csv_pat, csv_title) =
                shopping_dialog_meta(lang, ShoppingListFormat::Csv);
            assert_eq!((csv_ext, csv_pat), ("csv", "*.csv"));
            assert!(!csv_filter.is_empty() && !csv_title.is_empty());
            let (md_ext, md_filter, md_pat, md_title) =
                shopping_dialog_meta(lang, ShoppingListFormat::Markdown);
            assert_eq!((md_ext, md_pat), ("md", "*.md"));
            assert!(!md_filter.is_empty() && !md_title.is_empty());
        }
        assert_eq!(
            trash_emptied_toast(UiLanguage::Ko, 2),
            "휴지통 비움 (2개 삭제)"
        );
        assert_eq!(
            trash_emptied_toast(UiLanguage::En, 2),
            "Emptied Trash (2 deleted)"
        );
        assert_eq!(
            trash_emptied_toast(UiLanguage::Ja, 2),
            "ゴミ箱を空にしました (2件削除)"
        );
    }

    fn setup_group_hidden_test_session() -> (EditorSession, ObjectId, ObjectId, GroupId, ZoneScope)
    {
        use crate::editor::selection::SelectionMode;

        let doc = PresetDocument::new_blank(
            PresetId::new("grp_hide_test").expect("valid id"),
            "Group Hide Test".to_owned(),
            HouseSize::Medium,
            HousingDistrict::Mist,
            0,
        );
        let mut session = EditorSession::new(doc);
        let (a1, _) = session
            .spawn_object(1, 101, Transform3D::default(), 1)
            .unwrap();
        let (a2, _) = session
            .spawn_object(2, 102, Transform3D::default(), 2)
            .unwrap();
        session.select(&[a1, a2], SelectionMode::Replace, true);
        let gid = session
            .group_selected("Group A".into(), 3)
            .unwrap()
            .unwrap();
        let scope = session.active_scope();
        (session, a1, a2, gid, scope)
    }

    #[test]
    fn group_hidden_toggle_and_unhide_all_round_trip() {
        let (mut session, a1, a2, gid, scope) = setup_group_hidden_test_session();

        // 1. Toggle group hidden ON -> group + members hidden + 2 SetHidden deltas; Undo restores.
        let hide_ops = build_toggle_group_hidden_ops(&session.document, scope, gid, true);
        let deltas = session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Toggle group visibility",
                None,
                10,
                hide_ops,
            )
            .unwrap();
        session.selection.prune(&session.document, scope);
        assert!(session.document.interior.groups[0].hidden);
        assert!(session.document.interior.furniture.iter().all(|o| o.hidden));
        assert!(session.selection.is_empty());
        assert_eq!(
            deltas,
            vec![
                SceneDelta::SetHidden {
                    scope,
                    id: a1,
                    hidden: true,
                },
                SceneDelta::SetHidden {
                    scope,
                    id: a2,
                    hidden: true,
                },
            ]
        );
        session.undo().unwrap();
        assert!(!session.document.interior.groups[0].hidden);
        assert!(
            session
                .document
                .interior
                .furniture
                .iter()
                .all(|o| !o.hidden)
        );

        // 2. Toggle group hidden ON again, then UnhideAll resets both members and group.hidden.
        let hide_ops = build_toggle_group_hidden_ops(&session.document, scope, gid, true);
        session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Toggle group visibility",
                None,
                11,
                hide_ops,
            )
            .unwrap();
        let unhide_ops = build_unhide_all_ops(&session.document, scope);
        session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Unhide all",
                None,
                12,
                unhide_ops,
            )
            .unwrap();
        assert!(!session.document.interior.groups[0].hidden);
        assert!(
            session
                .document
                .interior
                .furniture
                .iter()
                .all(|o| !o.hidden)
        );
    }

    #[test]
    fn group_hidden_syncs_with_object_visibility_toggles() {
        let (mut session, a1, a2, _gid, scope) = setup_group_hidden_test_session();

        // Hiding all members via SetObjectsHidden sets group.hidden = true; showing one clears it.
        let hide_all_patches =
            build_flag_patches(&session.document, scope, &[a1, a2], Some(true), None, None);
        let mut ops = sync_group_hidden_ops(&session.document, scope, &hide_all_patches);
        ops.insert(
            0,
            EditOp::SetEditorFlags {
                scope,
                entries: hide_all_patches,
            },
        );
        session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Hide items",
                None,
                13,
                ops,
            )
            .unwrap();
        assert!(session.document.interior.groups[0].hidden);

        let show_one_patches =
            build_flag_patches(&session.document, scope, &[a1], Some(false), None, None);
        let mut ops = sync_group_hidden_ops(&session.document, scope, &show_one_patches);
        ops.insert(
            0,
            EditOp::SetEditorFlags {
                scope,
                entries: show_one_patches,
            },
        );
        session
            .history
            .execute(
                &mut session.document,
                &session.selection,
                "Toggle visibility",
                None,
                14,
                ops,
            )
            .unwrap();
        assert!(!session.document.interior.groups[0].hidden);
    }
}
