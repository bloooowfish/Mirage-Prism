use super::{CommandDispatchEnv, EditorRuntime};
use crate::assets::GameAssets;
use crate::editor::document::{PlacedObject, PresetDocument};
use crate::editor::repo::PresetRepository;
use crate::editor::scene_adapter::SceneInput;
use crate::editor::selection::SelectionMode;
use crate::housing_scene::ids::{HouseSize, ObjectId, SceneOwner};
use crate::renderer::{RenderOptions, Renderer, camera::Camera};
use crate::settings::AppSettings;
use crate::tests::fixtures::game_dir;
use crate::ui::UiOverlay;
use crate::ui::editor::EditorUiCommand;
use anyhow::Result;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) struct FixtureDirectory(pub(super) std::path::PathBuf);

impl Drop for FixtureDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) struct EditFixture {
    pub(super) _directory: FixtureDirectory,
    pub(super) editor: EditorRuntime,
    pub(super) renderer: Renderer,
    pub(super) assets: GameAssets,
    pub(super) options: RenderOptions,
    pub(super) camera: Camera,
    pub(super) settings: AppSettings,
    pub(super) ui: UiOverlay,
}

impl EditFixture {
    pub(super) fn new() -> Result<Self> {
        Self::with_window(None)
    }

    pub(super) fn with_window(hwnd: Option<windows::Win32::Foundation::HWND>) -> Result<Self> {
        let mut assets = GameAssets::open(game_dir())?;
        let mut doc = PresetDocument::default();
        doc.shell.size = HouseSize::Small;
        doc.shell.territory_override = Some(342);
        for x in [0., 2.] {
            let id = doc.allocate_object_id();
            let mut object = PlacedObject {
                id,
                catalog_id: 1,
                item_id: 6601,
                ..Default::default()
            };
            object.transform.pos[0] = x;
            doc.interior.furniture.push(object);
        }
        let scene =
            crate::housing_scene::build_from_input(&mut assets, &SceneInput::from_preset(&doc))?;
        let renderer = Renderer::new_interactive(hwnd, 160, 96, &mut assets, &scene)?;
        let ui = UiOverlay::new(renderer.present_ui_targets().0)?;
        let settings = AppSettings::default();
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = std::env::temp_dir().join(format!(
            "mirage-stage3-publish-{}-{stamp}",
            std::process::id()
        ));
        let directory = FixtureDirectory(root.clone());
        let repo = PresetRepository::open(root)?;
        let mut editor = EditorRuntime::new(&assets, repo, doc, 160, 96, &settings);
        editor.live.sync_from_scene(&scene);
        let ids = editor
            .session
            .document
            .interior
            .furniture
            .iter()
            .map(|o| o.id)
            .collect::<Vec<_>>();
        editor.session.select(&ids, SelectionMode::Replace, true);
        for id in &ids {
            assert!(
                renderer
                    .owner_world_aabb(SceneOwner::Placed(*id).to_owner_tag())
                    .is_some(),
                "live fixture must contain each selected owner"
            );
        }
        Ok(Self {
            _directory: directory,
            editor,
            renderer,
            assets,
            options: RenderOptions::default(),
            camera: Camera::default(),
            settings,
            ui,
        })
    }

    pub(super) fn with_env(&mut self, f: impl FnOnce(&mut EditorRuntime, CommandDispatchEnv<'_>)) {
        f(
            &mut self.editor,
            CommandDispatchEnv {
                hwnd: Default::default(),
                drag: &Default::default(),
                renderer: &mut self.renderer,
                assets: &mut self.assets,
                camera: &mut self.camera,
                options: &mut self.options,
                cli_render: &mut Default::default(),
                limit_inactive_fps: &mut false,
                limit_idle_fps: &mut false,
                settings: &mut self.settings,
                settings_save_now: &mut false,
                pending_window_cmd: &mut None,
                ui: &mut self.ui,
                quit: &mut false,
            },
        );
    }

    pub(super) fn command(&mut self, command: EditorUiCommand) {
        self.with_env(|editor, env| editor.dispatch_ui_commands(vec![command], env));
    }

    pub(super) fn expire_autosave(&mut self) {
        let past = Instant::now() - Duration::from_secs(90);
        self.editor.library.autosave.last_seen_rev = self.editor.session.history.current_revision();
        self.editor.library.autosave.last_edit_at = Some(past);
        self.editor.library.autosave.first_dirty_at = Some(past);
        self.editor.tick(&mut self.assets);
        self.editor.library.autosave_worker.flush();
        self.editor.tick(&mut self.assets);
    }

    pub(super) fn owners(&self) -> Vec<(ObjectId, Option<(glam::Vec3, glam::Vec3)>)> {
        self.editor
            .session
            .document
            .interior
            .furniture
            .iter()
            .map(|o| {
                (
                    o.id,
                    self.renderer
                        .owner_world_aabb(SceneOwner::Placed(o.id).to_owner_tag()),
                )
            })
            .collect()
    }
}

mod commands_and_presets;
mod incremental_publish;
mod recovery_and_prefs;
#[path = "../recovery_diagnostics.rs"]
mod recovery_diagnostics;
