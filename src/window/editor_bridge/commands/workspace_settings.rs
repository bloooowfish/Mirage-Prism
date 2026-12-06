use windows::Win32::Foundation::HWND;

use super::{CommandDispatchEnv, EditorRuntime};
use crate::editor::EditorSession;
use crate::settings::DisplayModeSetting;
use crate::ui::WindowCommand;
use crate::ui::editor::{SettingsCmd, WorkspaceCmd};
use crate::window::arbitration::ArbitrationEvent;
use crate::window::file_dialog::{FileFilter, open_file_dialog, pick_folder_dialog};

impl EditorRuntime {
    pub(super) fn handle_workspace_cmd(
        &mut self,
        cmd: WorkspaceCmd,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        match cmd {
            WorkspaceCmd::SetWorkspaceMode(mode) => {
                let mut vp = env.viewport_env();
                self.set_workspace_mode(mode, &mut vp);
            }
            WorkspaceCmd::SetTool(tool) => {
                let _ = self
                    .viewport
                    .arbitrator
                    .handle(ArbitrationEvent::SetTool(tool));
            }
            WorkspaceCmd::SetCoordSpace(space) => self.view_flags.coord_space = space,
            WorkspaceCmd::SetSnapSettings(snap) => {
                self.view_flags.snap_memory.remember(snap);
                self.session.snap = snap;
                if let Some(mut g) = self.active_ghost() {
                    g.surface_snap = !snap.free_float;
                    let _ = self
                        .viewport
                        .arbitrator
                        .handle(ArbitrationEvent::ArmGhost(g));
                }
            }
            WorkspaceCmd::SetActiveScope(scope) => self.switch_active_scope(scope, env),
            WorkspaceCmd::SetShowLightHelpers(v) => self.view_flags.show_light_helpers = v,
            WorkspaceCmd::SetShowSnapGrid(v) => self.view_flags.show_snap_grid = v,
            WorkspaceCmd::SetShowValidationHighlights(v) => {
                self.view_flags.show_validation_highlights = v;
                env.settings.interface.show_validation_highlights = v;
                *env.settings_save_now = true;
            }
            WorkspaceCmd::SetAutoAttachWallMounted(v) => {
                self.view_flags.auto_attach_wall_mounted = v;
                env.settings.interface.auto_attach_wall_mounted = v;
                *env.settings_save_now = true;
            }
            WorkspaceCmd::Undo => self.step_history(true, 1, env),
            WorkspaceCmd::Redo => self.step_history(false, 1, env),
            WorkspaceCmd::UndoSteps(steps) => self.step_history(true, steps, env),
            WorkspaceCmd::RedoSteps(steps) => self.step_history(false, steps, env),
            WorkspaceCmd::DismissToast => self.toasts.dismiss(std::time::Instant::now()),
        }
    }

    pub(super) fn handle_settings_cmd(
        &mut self,
        cmd: SettingsCmd,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        match cmd {
            SettingsCmd::SetUiScale(scale) => {
                self.ui_state.prefs.ui_scale_override = scale;
                env.ui.set_ui_scale_override(scale);
                env.settings.interface.ui_scale_override = scale;
                *env.settings_save_now = true;
            }
            SettingsCmd::SetUiLanguage(lang) => {
                self.ui_state.prefs.ui_lang = lang;
                env.settings.interface.ui_language = Some(lang);
                *env.settings_save_now = true;
                if mirage_ui::ui_font_status().missing_for_language(lang) {
                    self.show_warning_toast(lang.t("options.language.missing_font_toast"));
                }
            }
            SettingsCmd::SetWheelMode(mode) => {
                self.viewport.arbitrator.set_wheel_mode(mode);
                self.ui_state.prefs.wheel_mode = mode;
                env.settings.camera.wheel_mode = mode;
                *env.settings_save_now = true;
            }
            SettingsCmd::DismissControlsHint => {
                self.ui_state.prefs.show_controls_hint = false;
                env.settings.interface.controls_hint_dismissed = true;
                *env.settings_save_now = true;
            }
            SettingsCmd::SetKeyBinding(action, combo) => {
                self.apply_set_key_binding(action, combo, env);
            }
            SettingsCmd::ResetKeyBinding(action) => {
                let restored = env.settings.keybinds.reset_action(action);
                self.ui_state.prefs.keybinds = env.settings.keybinds.clone();
                *env.settings_save_now = true;
                let lang = self.ui_state.prefs.ui_lang;
                let name = action.label(lang);
                let key = restored.display_label();
                self.show_toast(lang.tf("cmd.keybind_reset", &[("name", name), ("key", &key)]));
            }
            SettingsCmd::ClearKeyBinding(action) => {
                env.settings.keybinds.clear_action(action);
                self.ui_state.prefs.keybinds = env.settings.keybinds.clone();
                *env.settings_save_now = true;
                let lang = self.ui_state.prefs.ui_lang;
                let name = action.label(lang);
                self.show_toast(lang.tf("cmd.keybind_cleared", &[("name", name)]));
            }
            SettingsCmd::ResetAllKeyBindings => {
                env.settings.keybinds.reset_all();
                self.ui_state.prefs.keybinds = env.settings.keybinds.clone();
                *env.settings_save_now = true;
                self.show_toast(self.ui_state.prefs.ui_lang.t("cmd.keybind_reset_all"));
            }
            SettingsCmd::PickGameInstallDir => self.pick_game_install_dir(env),
            SettingsCmd::PickExtraGameDir => self.pick_extra_game_dir(env),
            SettingsCmd::RemoveExtraGameDir(path) => self.remove_extra_game_dir(&path, env),
            SettingsCmd::PreviewFfxivCfgPath(path) => self.preview_ffxiv_cfg(&path, env),
            SettingsCmd::PickFfxivCfgFile => self.pick_ffxiv_cfg_file(env),
            SettingsCmd::ApplyFfxivCfgImport { include_display } => {
                self.apply_ffxiv_cfg_import(include_display, env);
            }
            SettingsCmd::CancelFfxivCfgImport => self.ui_state.modals.ffxiv_cfg_import = None,
            SettingsCmd::OpenLogsFolder => self.open_logs_folder(env.hwnd),
            SettingsCmd::OpenShaderCacheFolder => self.open_shader_cache_folder(env.hwnd),
            SettingsCmd::OpenFontsFolder => self.open_fonts_folder(env.hwnd),
            SettingsCmd::OpenFontDownloadPage(target_lang) => {
                self.open_font_download_page(env.hwnd, target_lang);
            }
            SettingsCmd::OpenFeedbackPage => self.open_feedback_page(env.hwnd),
            SettingsCmd::ClearShaderCache => self.clear_shader_cache(),
            SettingsCmd::SetVerboseLogging(verbose) => {
                self.ui_state.infra.verbose_logging = verbose;
                env.settings.interface.verbose_logging = verbose;
                *env.settings_save_now = true;
            }
            SettingsCmd::RestartApp => self.restart_app(env),
            SettingsCmd::ResetAppSettings => self.reset_app_settings(env),
            SettingsCmd::RequestExitApp => self.prompt_exit_app(),
            SettingsCmd::ConfirmQuitApp => {
                self.ui_state.modals.quit_confirm_open = false;
                *env.quit = true;
            }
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
        let defaults = env.settings.defaults_preserving_user_data();

        self.preview
            .reset_graphics_housing_ssao(defaults.graphics.enable_housing_ssao);
        defaults.graphics.apply_to_render_options(env.options);
        env.options.scene.max_fps = defaults.display.max_fps;
        *env.limit_inactive_fps = defaults.display.limit_inactive_fps;
        *env.limit_idle_fps = defaults.display.limit_idle_fps;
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
        self.viewport
            .arbitrator
            .set_wheel_mode(defaults.camera.wheel_mode);

        let resolved_lang = defaults.resolved_ui_language();
        self.ui_state.prefs.ui_lang = resolved_lang;
        self.ui_state.infra.verbose_logging = defaults.interface.verbose_logging;
        self.ui_state
            .set_font_size_px(defaults.interface.font_size_px);
        self.ui_state.prefs.ui_scale_override = defaults.interface.ui_scale_override;
        self.ui_state
            .set_panel_opacity(defaults.interface.panel_opacity);
        self.ui_state.prefs.wheel_mode = defaults.camera.wheel_mode;
        self.ui_state.prefs.look = defaults.camera.look_feel();
        self.ui_state.prefs.keybinds = defaults.keybinds.clone();
        self.ui_state.prefs.capturing_keybind = None;
        self.ui_state.modals.ffxiv_cfg_import = None;
        self.view_flags.show_validation_highlights = defaults.interface.show_validation_highlights;
        self.view_flags.auto_attach_wall_mounted = defaults.interface.auto_attach_wall_mounted;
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
        let lang = self.ui_state.prefs.ui_lang;
        let initial = self
            .ui_state
            .infra
            .configured_game_dir
            .as_deref()
            .filter(|p| p.is_dir())
            .or_else(|| {
                (!self.ui_state.infra.active_game_dir.as_os_str().is_empty()
                    && self.ui_state.infra.active_game_dir.is_dir())
                .then_some(self.ui_state.infra.active_game_dir.as_path())
            });
        let title = lang.t("cmd.game_dir_dialog_title");
        let Some(picked) = pick_folder_dialog(Some(env.hwnd), title, initial) else {
            return;
        };
        match crate::game_path::inspect_game_dir(&picked) {
            Ok(info) => {
                env.settings.game_dir = Some(info.game_dir.clone());
                env.settings.onboarding_completed = true;
                self.ui_state.infra.configured_game_dir = Some(info.game_dir);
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
        let lang = self.ui_state.prefs.ui_lang;
        match load_ffxiv_cfg(path) {
            Ok(raw) => {
                let edition = FfxivCfgEdition::from_path(path);
                let plan = build_ffxiv_cfg_import_plan(
                    path,
                    edition,
                    &raw,
                    env.settings.display,
                    env.settings.graphics,
                );
                self.ui_state.modals.ffxiv_cfg_import =
                    Some(crate::ui::editor::FfxivCfgImportUiState {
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
        let lang = self.ui_state.prefs.ui_lang;
        let filters = [FileFilter {
            label: lang.t("cmd.ffxiv_cfg_filter"),
            pattern: "*.cfg",
        }];
        let title = lang.t("cmd.ffxiv_cfg_dialog_title");
        let initial_dir = self
            .ui_state
            .infra
            .detected_ffxiv_cfgs
            .first()
            .and_then(|d| d.path.parent());
        if let Some(picked) = open_file_dialog(Some(env.hwnd), title, &filters, initial_dir) {
            self.preview_ffxiv_cfg(&picked, env);
        }
    }

    fn apply_ffxiv_cfg_import(&mut self, include_display: bool, env: &mut CommandDispatchEnv<'_>) {
        let Some(import_state) = self.ui_state.modals.ffxiv_cfg_import.take() else {
            return;
        };
        let lang = self.ui_state.prefs.ui_lang;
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
            env.options.scene.max_fps = target_display.max_fps;
            *env.limit_inactive_fps = target_display.limit_inactive_fps;
            *env.limit_idle_fps = target_display.limit_idle_fps;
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
        let lang = self.ui_state.prefs.ui_lang;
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
        let same_as_primary = !self.ui_state.infra.active_game_dir.as_os_str().is_empty()
            && crate::game_path::paths_same(&self.ui_state.infra.active_game_dir, &info.game_dir);
        if same_as_primary
            || self
                .assets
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
        self.assets
            .extra_sqpacks
            .push((info.game_dir.clone(), pack));
        self.ui_state
            .infra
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
        self.assets
            .extra_sqpacks
            .retain(|(p, _)| !crate::game_path::paths_same(p, path));
        self.ui_state
            .infra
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
        self.show_toast(self.ui_state.prefs.ui_lang.t("cmd.extra_game_dir_removed"));
    }

    pub(super) fn open_shell_target(
        &self,
        hwnd: HWND,
        target: &std::ffi::OsStr,
        operation: &'static str,
    ) -> bool {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, w};

        let target = HSTRING::from(target);
        let opened =
            // SAFETY: hwnd belongs to this window; the verb and target string live throughout the call.
            unsafe { ShellExecuteW(Some(hwnd), w!("open"), &target, None, None, SW_SHOWNORMAL) };
        if opened.0 as isize <= 32 {
            tracing::warn!(
                target: "mirage_prism::editor::commands",
                operation = operation,
                shell_code = opened.0 as isize,
                "Could not open shell target"
            );
            return false;
        }
        true
    }

    pub(super) fn open_folder_in_shell(
        &self,
        hwnd: HWND,
        directory: &std::path::Path,
        operation: &'static str,
    ) -> bool {
        self.open_shell_target(hwnd, directory.as_os_str(), operation)
    }

    fn open_feedback_page(&mut self, hwnd: HWND) {
        const FEEDBACK_ISSUES_URL: &str = "https://github.com/bloooowfish/Mirage-Prism/issues";
        if !self.open_shell_target(
            hwnd,
            std::ffi::OsStr::new(FEEDBACK_ISSUES_URL),
            "open_feedback_page",
        ) {
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.open_feedback_failed"));
        }
    }

    fn open_logs_folder(&mut self, hwnd: HWND) {
        let Some(directory) = crate::logging::log_dir() else {
            return;
        };
        if !self.open_folder_in_shell(hwnd, directory, "open_log_folder") {
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.open_logs_failed"));
        }
    }

    fn open_shader_cache_folder(&mut self, hwnd: HWND) {
        let directory = ffxiv_renderer::shaders::shader_cache_dir();
        if let Err(err) = std::fs::create_dir_all(&directory) {
            tracing::warn!(
                target: "mirage_prism::editor::commands",
                operation = "open_shader_cache_folder",
                os_error = err.raw_os_error(),
                io_kind = ?err.kind(),
                "Could not prepare shader cache folder"
            );
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("cmd.open_shader_cache_failed"),
            );
            return;
        }
        if !self.open_folder_in_shell(hwnd, &directory, "open_shader_cache_folder") {
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("cmd.open_shader_cache_failed"),
            );
        }
    }

    fn open_fonts_folder(&mut self, hwnd: HWND) {
        let directory = mirage_ui::custom_fonts_dir();
        if let Err(err) = std::fs::create_dir_all(&directory) {
            tracing::warn!(
                target: "mirage_prism::editor::commands",
                operation = "open_fonts_folder",
                os_error = err.raw_os_error(),
                io_kind = ?err.kind(),
                "Could not prepare fonts folder"
            );
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.open_fonts_failed"));
            return;
        }
        if !self.open_folder_in_shell(hwnd, &directory, "open_fonts_folder") {
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.open_fonts_failed"));
        }
    }

    fn open_font_download_page(&mut self, hwnd: HWND, target_lang: crate::i18n::UiLanguage) {
        let url = match target_lang {
            crate::i18n::UiLanguage::Ko => "https://fonts.google.com/noto/specimen/Noto+Sans+KR",
            crate::i18n::UiLanguage::Ja => "https://fonts.google.com/noto/specimen/Noto+Sans+JP",
            crate::i18n::UiLanguage::En | crate::i18n::UiLanguage::External(_) => {
                "https://fonts.google.com/noto"
            }
        };
        if !self.open_shell_target(hwnd, std::ffi::OsStr::new(url), "open_font_download_page") {
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.open_font_page_failed"));
        }
    }

    fn clear_shader_cache(&mut self) {
        let lang = self.ui_state.prefs.ui_lang;
        match ffxiv_renderer::shaders::clear_shader_cache() {
            Ok(report) if report.failed_files > 0 => {
                tracing::warn!(
                    target: "mirage_prism::editor::commands",
                    operation = "clear_shader_cache",
                    removed_files = report.removed_files,
                    failed_files = report.failed_files,
                    "Shader cache partially cleared"
                );
                let removed = report.removed_files.to_string();
                let failed = report.failed_files.to_string();
                self.show_warning_toast(lang.tf(
                    "cmd.shader_cache_clear_partial",
                    &[("removed", &removed), ("failed", &failed)],
                ));
            }
            Ok(report) if report.removed_files == 0 => {
                tracing::info!(
                    target: "mirage_prism::editor::commands",
                    operation = "clear_shader_cache",
                    removed_files = 0usize,
                    "Shader cache already empty"
                );
                self.show_toast(lang.t("cmd.shader_cache_empty"));
            }
            Ok(report) => {
                tracing::info!(
                    target: "mirage_prism::editor::commands",
                    operation = "clear_shader_cache",
                    removed_files = report.removed_files,
                    removed_bytes = report.removed_bytes,
                    "Shader cache cleared"
                );
                let count = report.removed_files.to_string();
                let size = format_cache_bytes(report.removed_bytes);
                self.show_toast(lang.tf(
                    "cmd.shader_cache_cleared",
                    &[("count", &count), ("size", &size)],
                ));
            }
            Err(err) => {
                tracing::warn!(
                    target: "mirage_prism::editor::commands",
                    operation = "clear_shader_cache",
                    os_error = err.raw_os_error(),
                    io_kind = ?err.kind(),
                    "Could not clear shader cache"
                );
                self.show_warning_toast(lang.t("cmd.shader_cache_clear_failed"));
            }
        }
    }

    fn restart_app(&mut self, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.prefs.ui_lang;
        if self.session.is_dirty() {
            self.show_warning_toast(lang.t("cmd.restart_unsaved"));
            return;
        }
        // Drain queued background writes first so none can overwrite this final snapshot.
        let _ = crate::window::settings_worker::wait_idle();
        if let Err(err) = crate::settings::save_settings(self.library.repo.root(), env.settings) {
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
        let lang = self.ui_state.prefs.ui_lang;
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
                self.ui_state.prefs.keybinds = env.settings.keybinds.clone();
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
}

fn format_cache_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{:.1} MiB", bytes as f64 / MIB)
    }
}
