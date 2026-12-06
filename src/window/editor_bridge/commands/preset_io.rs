use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::HWND;

use super::{CommandDispatchEnv, EditorRuntime};
use crate::editor::document::PresetId;
use crate::editor::interchange::{
    ShoppingItemKind, build_shopping_list, export_shopping_html_checklist_for_lang,
    export_shopping_text_checklist_for_lang, teamcraft_import_url,
};
use crate::editor::repo::current_unix_seconds;
use crate::housing_scene::ids::{HouseSize, HousingDistrict, ZoneScope};
use crate::i18n::UiLanguage;
use crate::ui::editor::{PendingUnsavedAction, PresetCmd, ShoppingListFormat};
use crate::window::file_dialog::{FileFilter, open_file_dialog, save_file_dialog};

impl EditorRuntime {
    pub(super) fn handle_preset_cmd(&mut self, cmd: PresetCmd, env: &mut CommandDispatchEnv<'_>) {
        if !matches!(
            cmd,
            PresetCmd::SavePreset | PresetCmd::ExportShoppingList { .. }
        ) {
            self.flush_pending_preset_io();
        }
        let now_unix = current_unix_seconds();
        if matches!(
            cmd,
            PresetCmd::OpenPreset(_)
                | PresetCmd::ImportJsonFile
                | PresetCmd::CreateBlankPreset { .. }
                | PresetCmd::RestoreRecovery(_)
        ) {
            self.library.pending_preset = None;
        }
        match cmd {
            PresetCmd::CreateBlankPreset {
                name,
                size,
                district,
                renovation_row_id,
            } => self.create_and_open_blank(name, size, district, renovation_row_id, now_unix, env),
            PresetCmd::OpenPreset(id) => {
                if self.session.is_dirty() {
                    self.ui_state
                        .prompt_unsaved(PendingUnsavedAction::OpenPreset(id));
                } else {
                    self.open_preset_now(&id, env);
                }
            }
            PresetCmd::SavePreset => self.save_active_preset(),
            PresetCmd::SavePresetAs { new_name } => self.save_preset_as(new_name, now_unix),
            PresetCmd::DuplicatePreset(id) => self.duplicate_preset_now(&id, now_unix),
            PresetCmd::RenamePreset { id, new_name } => {
                self.rename_preset_now(&id, new_name, now_unix);
            }
            PresetCmd::SoftDeletePreset(id) => self.soft_delete_preset_now(&id, now_unix),
            PresetCmd::RestoreTrashEntry { size, file_name } => {
                self.restore_trash_entry_now(size, &file_name, now_unix);
            }
            PresetCmd::PurgeTrashEntry { size, file_name } => {
                self.purge_trash_entry_now(size, &file_name);
            }
            PresetCmd::EmptyTrash => self.empty_trash_now(),
            PresetCmd::ImportJsonFile => {
                if self.session.is_dirty() {
                    self.ui_state
                        .prompt_unsaved(PendingUnsavedAction::ImportJson);
                } else {
                    self.import_json_now(now_unix, env);
                }
            }
            PresetCmd::ExportJsonFile { preset_id } => {
                self.export_json_file(preset_id.as_ref(), env.hwnd);
            }
            PresetCmd::ExportShoppingList { format } => {
                self.export_shopping_list(format, env.hwnd);
            }
            PresetCmd::ResolveUnsaved { action, save_first } => {
                self.resolve_unsaved(action, save_first, now_unix, env);
            }
            PresetCmd::RestoreRecovery(id) => {
                if self.session.is_dirty() {
                    self.ui_state
                        .prompt_unsaved(PendingUnsavedAction::RestoreRecovery(id));
                } else {
                    self.restore_recovery(&id, env);
                }
            }
            PresetCmd::DiscardRecovery(id) => self.discard_recovery_now(&id),
        }
    }

    fn save_preset_as(&mut self, new_name: String, now_unix: u64) {
        let lang = self.ui_state.prefs.ui_lang;
        self.library.autosave_worker.flush();
        let mut cloned = match self
            .session
            .history
            .confirmed_document_snapshot(&self.session.document)
        {
            Ok(doc) => doc.into_owned(),
            Err(err) => {
                crate::logging::report_input_error("preset_save", &err);
                self.show_warning_toast(
                    lang.tf("bridge.save_failed", &[("error", &err.to_string())]),
                );
                return;
            }
        };
        cloned.meta.id = self.library.repo.allocate_unique_id(&new_name);
        cloned.meta.name = new_name;
        cloned.meta.created_at_unix = now_unix;
        match self.library.repo.save_owned_with_catalog(
            cloned,
            self.assets.catalog.as_deref(),
            now_unix,
        ) {
            Ok((saved, _)) => {
                self.session.document.meta = saved.meta;
                self.session.mark_saved();
                let name = self.session.document.meta.name.clone();
                let interior = self.session.budget_status(ZoneScope::Interior);
                let exterior = self.session.budget_status(ZoneScope::Exterior);
                let (msg, is_warning) =
                    super::super::format_save_toast(lang, true, &name, interior, exterior);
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
        let lang = self.ui_state.prefs.ui_lang;
        match self.library.repo.duplicate_with_catalog(
            id,
            None,
            self.assets.catalog.as_deref(),
            now_unix,
        ) {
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
        let lang = self.ui_state.prefs.ui_lang;
        match self.library.repo.soft_delete(id, now_unix) {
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
        let lang = self.ui_state.prefs.ui_lang;
        match self.library.repo.restore_from_trash_with_catalog(
            size,
            file_name,
            self.assets.catalog.as_deref(),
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
        let lang = self.ui_state.prefs.ui_lang;
        match self.library.repo.purge_trash(size, file_name) {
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
        let lang = self.ui_state.prefs.ui_lang;
        match self.library.repo.empty_trash() {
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
        if let Err(err) = self.library.repo.discard_recovery(id) {
            tracing::error!(target: "mirage_prism::editor::io", operation = "recovery_discard", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
            self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.recovery_discard_failed"));
        } else {
            self.ui_state
                .set_recovery_prompt(super::super::recovery::pending_prompt(
                    &self.library.repo,
                    id,
                ));
        }
    }

    fn rename_preset_now(&mut self, id: &PresetId, new_name: String, now_unix: u64) {
        let lang = self.ui_state.prefs.ui_lang;
        let patch = crate::editor::repo::PresetMetadataPatch {
            name: new_name.clone(),
            description: self
                .library
                .repo
                .get_summary(id)
                .map(|s| s.description.clone())
                .unwrap_or_default(),
            tags: self
                .library
                .repo
                .get_summary(id)
                .map(|s| s.tags.clone())
                .unwrap_or_default(),
        };
        match self.library.repo.update_metadata_with_catalog(
            id,
            patch,
            self.assets.catalog.as_deref(),
            now_unix,
        ) {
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
        match self.library.repo.create_blank_with_catalog(
            name,
            size,
            district,
            self.assets.catalog.as_deref(),
            now_unix,
        ) {
            Ok(mut doc) => {
                if renovation_row_id > 0 {
                    doc.shell.renovation_row_id = renovation_row_id;
                    doc.interior.fixtures.renovation_row_id = renovation_row_id;
                    let _ = self.library.repo.save_with_catalog(
                        &mut doc,
                        self.assets.catalog.as_deref(),
                        now_unix,
                    );
                }
                self.activate_preset(doc, true, None, env);
            }
            Err(err) => {
                tracing::error!(target: "mirage_prism::editor::io", operation = "preset_create", error_kind = crate::logging::error_kind(&err), "Editor operation failed");
                self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.preset_create_failed"));
            }
        }
    }

    fn open_preset_now(&mut self, id: &PresetId, env: &mut CommandDispatchEnv<'_>) {
        match self.library.repo.resolve_existing_path(id) {
            Ok(path) => self.request_preset(&path, None, env),
            Err(err) => {
                crate::logging::report_input_error("preset_open", &err);
                self.show_warning_toast(self.ui_state.prefs.ui_lang.t("cmd.preset_open_failed"));
            }
        }
    }

    fn import_json_now(&mut self, now_unix: u64, env: &mut CommandDispatchEnv<'_>) {
        let lang = self.ui_state.prefs.ui_lang;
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
        let lang = self.ui_state.prefs.ui_lang;
        let doc = if let Some(id) = preset_id.filter(|id| **id != self.session.document.meta.id) {
            match self
                .library
                .repo
                .load_with_catalog(id, self.assets.catalog.as_deref())
            {
                Ok(d) => d,
                Err(err) => {
                    crate::logging::report_input_error("preset_export_read", &err);
                    self.show_warning_toast(lang.t("cmd.export_json_load_failed"));
                    return;
                }
            }
        } else {
            self.session.document.clone()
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
        match self.library.repo.export_json_file_with_catalog(
            &doc,
            self.assets.catalog.as_deref(),
            &dst,
        ) {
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
        let lang = self.ui_state.prefs.ui_lang;
        let scope = self.session.active_scope();
        let catalog = self.assets.catalog.clone();
        let list = build_shopping_list(&self.session.document, scope, catalog.as_deref());
        match format {
            ShoppingListFormat::Teamcraft => {
                let Some(url) = teamcraft_import_url(&list, catalog.as_deref()) else {
                    self.show_warning_toast(lang.t("cmd.shopping_teamcraft_empty"));
                    return;
                };
                if self.open_teamcraft_url(hwnd, &url) {
                    self.show_toast(lang.t("cmd.shopping_teamcraft_opened"));
                } else if crate::window::clipboard::copy_text(hwnd, &url).is_ok() {
                    self.show_toast(lang.t("cmd.shopping_teamcraft_copied"));
                } else {
                    self.show_warning_toast(lang.t("cmd.shopping_teamcraft_copy_failed"));
                }
            }
            ShoppingListFormat::HtmlChecklist | ShoppingListFormat::TextChecklist => {
                let resolve_item = |kind: ShoppingItemKind, catalog_id: u16, item_id: u32| {
                    resolve_shopping_item_name(
                        catalog.as_deref(),
                        scope,
                        lang,
                        kind,
                        catalog_id,
                        item_id,
                    )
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
                let content = match format {
                    ShoppingListFormat::HtmlChecklist => export_shopping_html_checklist_for_lang(
                        &list,
                        lang,
                        resolve_item,
                        resolve_stain,
                    ),
                    ShoppingListFormat::TextChecklist => export_shopping_text_checklist_for_lang(
                        &list,
                        lang,
                        resolve_item,
                        resolve_stain,
                    ),
                    ShoppingListFormat::Teamcraft => unreachable!(),
                };
                let (ext, filter_label, pattern, title) = shopping_dialog_meta(lang, format);
                let default_name =
                    format!("{}-shopping.{ext}", self.session.document.meta.id.as_str());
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
                match std::fs::write(&dst, content) {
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
            self.save_active_preset_sync();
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
}

pub(crate) fn trash_emptied_toast(lang: UiLanguage, count: usize) -> String {
    let count = count.to_string();
    lang.tf("cmd.trash_emptied", &[("count", &count)])
}

fn resolve_shopping_item_name(
    catalog: Option<&crate::catalog::HousingCatalog>,
    scope: ZoneScope,
    lang: UiLanguage,
    kind: ShoppingItemKind,
    catalog_id: u16,
    item_id: u32,
) -> String {
    if let Some(cat) = catalog {
        match kind {
            ShoppingItemKind::Furniture => {
                if let Some(entry) = cat.furniture_by_catalog(scope, catalog_id) {
                    return entry.name.clone();
                }
            }
            ShoppingItemKind::Fixture => {
                if item_id != 0
                    && let Some(entry) = cat.fixtures.iter().find(|f| f.item_id == item_id)
                {
                    return entry.name.clone();
                }
            }
            ShoppingItemKind::Material => {
                if item_id != 0 {
                    if let Some(mat) = cat.material_by_item_id(item_id) {
                        return mat.name.clone();
                    }
                    if let Some(fish) = cat.aquarium_fish.iter().find(|f| f.item_id == item_id) {
                        return fish.name.clone();
                    }
                    if let Some(trim) = cat.aquarium_trims.iter().find(|t| t.item_id == item_id) {
                        return trim.name.clone();
                    }
                }
            }
        }
    }
    match kind {
        ShoppingItemKind::Furniture => shopping_fallback_item_name(lang, catalog_id, item_id),
        ShoppingItemKind::Fixture | ShoppingItemKind::Material => {
            shopping_fallback_raw_item_name(lang, item_id)
        }
    }
}

pub(crate) fn shopping_fallback_item_name(
    lang: UiLanguage,
    catalog_id: u16,
    item_id: u32,
) -> String {
    let catalog_id = catalog_id.to_string();
    let item_id = item_id.to_string();
    lang.tf(
        "cmd.shopping_fallback_item",
        &[("catalog_id", &catalog_id), ("item_id", &item_id)],
    )
}

pub(crate) fn shopping_fallback_raw_item_name(lang: UiLanguage, item_id: u32) -> String {
    let item_id = item_id.to_string();
    lang.tf("cmd.shopping_fallback_raw_item", &[("item_id", &item_id)])
}

pub(crate) fn shopping_fallback_stain_name(lang: UiLanguage, stain_id: u8) -> String {
    let stain_id = stain_id.to_string();
    lang.tf("cmd.shopping_fallback_stain", &[("stain_id", &stain_id)])
}

pub(crate) fn shopping_dialog_meta(
    lang: UiLanguage,
    format: ShoppingListFormat,
) -> (&'static str, &'static str, &'static str, &'static str) {
    let title = lang.t("cmd.shopping_export_title");
    match format {
        ShoppingListFormat::HtmlChecklist => {
            ("html", lang.t("cmd.shopping_filter_html"), "*.html", title)
        }
        ShoppingListFormat::Teamcraft | ShoppingListFormat::TextChecklist => {
            ("txt", lang.t("cmd.shopping_filter_text"), "*.txt", title)
        }
    }
}

const TEAMCRAFT_DIRECT_URL_MAX_LEN: usize = 2000;
const TEAMCRAFT_REDIRECT_FILE: &str = "mirage-prism-teamcraft-import.html";
static TEAMCRAFT_REDIRECT_GEN: AtomicU64 = AtomicU64::new(0);

pub(in crate::window::editor_bridge) fn cleanup_stale_teamcraft_redirect() {
    let path = std::env::temp_dir().join(TEAMCRAFT_REDIRECT_FILE);
    if let Err(err) = std::fs::remove_file(&path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        tracing::debug!(
            target: "mirage_prism::editor::io",
            operation = "cleanup_teamcraft_redirect",
            error_kind = crate::logging::error_kind(&err.into()),
            "Failed removing stale Teamcraft redirect file"
        );
    }
}

pub(crate) fn build_teamcraft_redirect_html(url: &str) -> Option<String> {
    const PREFIX: &str = "https://ffxivteamcraft.com/import/";
    if !url.starts_with(PREFIX)
        || url.len() <= PREFIX.len()
        || !url.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b':' | b'/' | b'.' | b'+' | b'-' | b'_')
        })
    {
        return None;
    }
    Some(format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"refresh\" content=\"0;url={url}\">\
         <title>FFXIV Teamcraft Import</title></head>\
         <body><script>window.location.replace(\"{url}\");</script>\
         <p><a href=\"{url}\">Open in FFXIV Teamcraft</a></p></body></html>"
    ))
}

impl EditorRuntime {
    fn open_teamcraft_url(&self, hwnd: HWND, url: &str) -> bool {
        if url.len() <= TEAMCRAFT_DIRECT_URL_MAX_LEN {
            return self.open_shell_target(hwnd, std::ffi::OsStr::new(url), "open_teamcraft");
        }
        let Some(html) = build_teamcraft_redirect_html(url) else {
            return false;
        };
        let redirect_gen = TEAMCRAFT_REDIRECT_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        let temp_path = std::env::temp_dir().join(TEAMCRAFT_REDIRECT_FILE);
        if let Err(err) = std::fs::write(&temp_path, html) {
            tracing::warn!(
                target: "mirage_prism::editor::io",
                operation = "write_teamcraft_redirect",
                os_error = err.raw_os_error(),
                "Failed writing temporary Teamcraft redirect file"
            );
            let _ = std::fs::remove_file(&temp_path);
            return false;
        }
        if !self.open_shell_target(hwnd, temp_path.as_os_str(), "open_teamcraft_redirect") {
            let _ = std::fs::remove_file(&temp_path);
            return false;
        }
        let _ = std::thread::Builder::new()
            .name("teamcraft-tmp-clean".to_owned())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(30));
                if TEAMCRAFT_REDIRECT_GEN.load(Ordering::Acquire) == redirect_gen {
                    let _ = std::fs::remove_file(&temp_path);
                }
            });
        true
    }
}
