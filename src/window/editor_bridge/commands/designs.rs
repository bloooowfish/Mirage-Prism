use windows::Win32::Foundation::HWND;

use super::{CommandDispatchEnv, EditorRuntime};
use crate::editor::designs::{PlacementTarget, build_design_from_objects};
use crate::editor::document::{PlacedObject, PresetId};
use crate::editor::repo::current_unix_seconds;
use crate::housing_scene::ids::ZoneScope;
use crate::i18n::UiLanguage;
use crate::ui::editor::{CatalogCmd, DesignCmd};
use crate::window::arbitration::ArbitrationEvent;
use crate::window::file_dialog::{FileFilter, open_files_dialog};

impl EditorRuntime {
    pub(super) fn handle_catalog_cmd(&mut self, cmd: CatalogCmd, env: &mut CommandDispatchEnv<'_>) {
        match cmd {
            CatalogCmd::SetCatalogLanguage(lang) => {
                self.reload_catalog(env.assets.fast_sqpack(), Some(lang));
                tracing::info!(target: "mirage_prism::editor::commands", operation = "catalog_language", language = ?lang, "Catalog language changed");
                env.settings.interface.game_language = Some(lang);
                *env.settings_save_now = true;
            }
            CatalogCmd::RetryCatalogLoad => {
                self.reload_catalog(
                    env.assets.fast_sqpack(),
                    env.settings.interface.game_language,
                );
            }
            CatalogCmd::ArmPlacementGhost {
                scope,
                catalog_id,
                item_id,
            } => self.arm_placement_ghost(scope, catalog_id, item_id, env),
            CatalogCmd::CancelPlacementGhost => self.cancel_placement_ghost(env),
        }
    }

    fn arm_placement_ghost(
        &mut self,
        scope: ZoneScope,
        catalog_id: u16,
        item_id: u32,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        let lang = self.ui_state.prefs.ui_lang;
        if scope != self.session.active_scope() {
            self.show_warning_toast(furniture_zone_changed_toast(lang));
            self.ui_state.restore_bottom_dock_after_ghost();
            return;
        }
        if let Err(err) = self.validate_placement_row(scope, catalog_id, item_id) {
            tracing::error!(target: "mirage_prism::editor::commands", operation = "placement_validate", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
            self.show_warning_toast(lang.t("cmd.placement_invalid_furniture"));
            self.ui_state.restore_bottom_dock_after_ghost();
            return;
        }
        self.viewport.placement_target = Some(PlacementTarget::Furniture {
            scope,
            catalog_id,
            item_id,
        });
        self.prewarm_catalog_radius(env.renderer, env.assets, scope, catalog_id);
        self.arm_ghost_at_zero(env);
    }

    pub(super) fn cancel_placement_ghost(&mut self, env: &mut CommandDispatchEnv<'_>) {
        self.viewport.ghost_hover = None;
        self.viewport.placement_target = None;
        if self.active_ghost().is_none() {
            self.ui_state.restore_bottom_dock_after_ghost();
            return;
        }
        let mut vp = env.viewport_env();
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

    pub(super) fn handle_design_cmd(&mut self, cmd: DesignCmd, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.prefs.ui_lang;
        let now_unix = current_unix_seconds();
        let now_ms = now_unix.saturating_mul(1000);
        match cmd {
            DesignCmd::SaveCustomDesign { name } => self.save_custom_design(name, now_ms),
            DesignCmd::ImportCustomDesigns => self.import_custom_designs(now_ms, env.hwnd),
            DesignCmd::OverwriteCustomDesign(id) => self.overwrite_custom_design(id, now_ms),
            DesignCmd::RenameCustomDesign { id, new_name } => {
                match self.library.design_repo.rename_with_catalog(
                    &id,
                    &new_name,
                    self.assets.catalog.as_deref(),
                    now_unix,
                ) {
                    Ok(updated) => {
                        if let Some(armed) = self
                            .viewport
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
            DesignCmd::DeleteCustomDesign(id) => match self.library.design_repo.delete(&id) {
                Ok(_) => {
                    if self
                        .viewport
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
            DesignCmd::ArmDesignGhost(id) => self.arm_design_ghost(id, env),
            DesignCmd::OpenDesignTrashFolder => self.open_design_trash_folder(env.hwnd),
        }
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

    fn import_custom_designs(&mut self, now_ms: u64, hwnd: HWND) {
        let lang = self.ui_state.prefs.ui_lang;
        let Some(catalog) = self.assets.catalog.as_deref() else {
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
            match self
                .library
                .design_repo
                .import_design_file(path, catalog, now_ms)
            {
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
        let lang = self.ui_state.prefs.ui_lang;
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
        let id = self.library.design_repo.allocate_unique_id(&clean_name);
        let scope = self.session.active_scope();
        match build_design_from_objects(id, clean_name, scope, &objects, now_ms)
            .and_then(|design| self.library.design_repo.save(&design).map(|_| design))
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
        let lang = self.ui_state.prefs.ui_lang;
        let objects = self.selected_objects_in_scope();
        if objects.is_empty() {
            self.show_toast(lang.t("cmd.design_select_to_overwrite"));
            return;
        }
        match self.library.design_repo.overwrite_items_with_catalog(
            &id,
            self.session.active_scope(),
            &objects,
            self.assets.catalog.as_deref(),
            now_ms,
        ) {
            Ok(updated) => {
                if self
                    .viewport
                    .placement_target
                    .as_ref()
                    .is_some_and(|t| t.is_design(&id))
                {
                    self.viewport.placement_target =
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
        let lang = self.ui_state.prefs.ui_lang;
        match self
            .library
            .design_repo
            .load_with_catalog(&id, self.assets.catalog.as_deref())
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
                    self.ui_state.restore_bottom_dock_after_ghost();
                    return;
                }
                self.prewarm_radii_for_design(env.renderer, env.assets, scope, &design);
                self.viewport.placement_target = Some(PlacementTarget::Design(Box::new(design)));
                self.arm_ghost_at_zero(env);
            }
            Err(err) => {
                self.show_toast(lang.tf("cmd.design_load_failed", &[("error", &err.to_string())]));
                self.ui_state.restore_bottom_dock_after_ghost();
            }
        }
    }

    fn open_design_trash_folder(&mut self, hwnd: HWND) {
        let dir = self.library.design_repo.trash_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::warn!(
                target: "mirage_prism::editor::commands",
                operation = "open_design_trash_folder",
                os_error = err.raw_os_error(),
                io_kind = ?err.kind(),
                "Could not prepare designs trash folder"
            );
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("cmd.design_trash_open_failed"),
            );
            return;
        }
        if !self.open_folder_in_shell(hwnd, &dir, "open_design_trash_folder") {
            self.show_warning_toast(
                self.ui_state
                    .prefs
                    .ui_lang
                    .t("cmd.design_trash_open_failed"),
            );
        }
    }
}

pub(crate) fn furniture_zone_changed_toast(lang: UiLanguage) -> &'static str {
    lang.t("cmd.furniture_zone_changed")
}

pub(crate) fn design_zone_mismatch_toast(lang: UiLanguage) -> &'static str {
    lang.t("cmd.design_zone_mismatch")
}
