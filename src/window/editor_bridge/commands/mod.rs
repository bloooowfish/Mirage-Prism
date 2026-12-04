mod designs;
mod floor_drop;
mod preset_io;
mod selection_outliner;
mod transform_appearance;
mod workspace_settings;

use windows::Win32::Foundation::HWND;

use super::{EditorRuntime, ViewportEnv};
use crate::assets::GameAssets;
use crate::renderer::camera::Camera;
use crate::renderer::{RenderOptions, Renderer};
use crate::settings::AppSettings;
use crate::ui::editor::EditorUiCommand;
use crate::ui::{UiOverlay, WindowCommand};
use crate::window::arbitration::{ArbitrationEvent, GhostState};
use crate::window::drag::DragState;

#[cfg(not(test))]
pub(in crate::window) use self::designs::{
    design_zone_mismatch_toast, furniture_zone_changed_toast,
};
pub(in crate::window) use self::transform_appearance::reposition_camera_for_scope;

#[cfg(test)]
pub(crate) use self::designs::{design_zone_mismatch_toast, furniture_zone_changed_toast};
pub(super) use self::preset_io::cleanup_stale_teamcraft_redirect;
#[cfg(test)]
pub(crate) use self::preset_io::{
    build_teamcraft_redirect_html, shopping_dialog_meta, shopping_fallback_item_name,
    shopping_fallback_raw_item_name, shopping_fallback_stain_name, trash_emptied_toast,
};
#[cfg(test)]
pub(crate) use self::selection_outliner::format_delete_toast;

pub(in crate::window) struct CommandDispatchEnv<'a> {
    pub hwnd: HWND,
    pub drag: &'a DragState,
    pub renderer: &'a mut Renderer,
    pub assets: &'a mut GameAssets,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub cli_render: &'a mut crate::launch::LaunchRenderOverrides,
    pub limit_inactive_fps: &'a mut bool,
    pub limit_idle_fps: &'a mut bool,
    pub settings: &'a mut AppSettings,
    pub settings_save_now: &'a mut bool,
    pub pending_window_cmd: &'a mut Option<WindowCommand>,
    pub ui: &'a mut UiOverlay,
    pub quit: &'a mut bool,
}

impl CommandDispatchEnv<'_> {
    pub(super) fn viewport_env(&mut self) -> ViewportEnv<'_> {
        ViewportEnv {
            hwnd: self.hwnd,
            drag: self.drag,
            renderer: self.renderer,
            assets: self.assets,
            camera: self.camera,
            options: self.options,
            ui: self.ui,
            camera_locked: false,
        }
    }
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
        if !self.scene_ready() && !cmd.allowed_before_scene_ready() {
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("bridge.scene_not_ready"));
            return;
        }
        match cmd {
            EditorUiCommand::Workspace(cmd) => self.handle_workspace_cmd(cmd, env),
            EditorUiCommand::Settings(cmd) => self.handle_settings_cmd(cmd, env),
            EditorUiCommand::Preset(cmd) => self.handle_preset_cmd(cmd, env),
            EditorUiCommand::Catalog(cmd) => self.handle_catalog_cmd(cmd, env),
            EditorUiCommand::Design(cmd) => self.handle_design_cmd(cmd, env),
            EditorUiCommand::Selection(cmd) => self.handle_selection_cmd(cmd, env),
            EditorUiCommand::Transform(cmd) => self.handle_transform_cmd(cmd, env),
            EditorUiCommand::Appearance(cmd) => self.handle_appearance_cmd(cmd, env),
        }
    }

    pub(super) fn arm_ghost_at_zero(&mut self, env: &mut CommandDispatchEnv<'_>) {
        self.viewport.ghost_elev_y = 0.0;
        let ghost = GhostState {
            yaw_rad: 0.0,
            elev_y: 0.0,
            surface_snap: !self.session.snap.free_float,
        };
        let mut vp = env.viewport_env();
        self.handle_arbitration_event(ArbitrationEvent::ArmGhost(ghost), None, None, &mut vp);
    }
}
