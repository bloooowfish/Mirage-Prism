use super::{CommandDispatchEnv, EditorRuntime};
use crate::catalog::{CatalogLoadState, HousingCatalog};
use crate::editor::document::PresetId;
use crate::editor::makeplace::PresetInput;
use crate::i18n::UiLanguage;
use std::path::Path;
use std::sync::Arc;

pub(super) struct PendingPreset {
    source: PresetInput,
    origin: PresetId,
    revision: u64,
    import_at: Option<u64>,
}

#[derive(Debug)]
enum TakeReadyError {
    OriginChanged,
    CatalogFailed,
}

fn pending_error_toast(lang: UiLanguage, err: &TakeReadyError) -> &'static str {
    match err {
        TakeReadyError::OriginChanged => lang.pick(
            "편집 중인 프리셋이 바뀌어 불러오기를 취소했습니다.",
            "Cancelled loading because the active preset changed.",
            "編集中のプリセットが変更されたため、読み込みを中止しました。",
        ),
        TakeReadyError::CatalogFailed => lang.pick(
            "카탈로그를 불러올 수 없어 프리셋을 열지 못했습니다.",
            "Could not open the preset because the catalog failed to load.",
            "カタログを読み込めないため、プリセットを開けませんでした。",
        ),
    }
}

/// The single slot is the generation token. A new request replaces the old source, and taking
/// it on Ready or failure consumes that generation exactly once.
fn take_ready(
    slot: &mut Option<PendingPreset>,
    origin: &PresetId,
    revision: u64,
    state: &CatalogLoadState,
    installed: Option<&Arc<HousingCatalog>>,
) -> Result<Option<PendingPreset>, TakeReadyError> {
    let Some(request) = slot else { return Ok(None) };
    if &request.origin != origin || request.revision != revision {
        *slot = None;
        return Err(TakeReadyError::OriginChanged);
    }
    match state {
        CatalogLoadState::Ready(ready) if installed.is_some_and(|cat| Arc::ptr_eq(ready, cat)) => {
            Ok(slot.take())
        }
        CatalogLoadState::Failed(_) => {
            *slot = None;
            Err(TakeReadyError::CatalogFailed)
        }
        _ => Ok(None),
    }
}

impl EditorRuntime {
    pub(in crate::window) fn has_pending_preset(&self) -> bool {
        self.pending_preset.is_some()
    }

    pub(in crate::window) fn cancel_pending_preset(&mut self) -> bool {
        if self.pending_preset.take().is_some() {
            self.show_toast(self.ui_state.ui_lang.pick(
                "프리셋 불러오기를 취소했습니다.",
                "Cancelled preset loading.",
                "プリセットの読み込みを中止しました。",
            ));
            return true;
        }
        false
    }

    pub(super) fn request_preset(
        &mut self,
        path: &Path,
        import_at: Option<u64>,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        self.pending_preset = None;
        match PresetInput::read(path) {
            Err(err) => {
                crate::logging::report_input_error("preset_read", &err);
                self.show_warning_toast(self.ui_state.ui_lang.pick(
                    "프리셋 파일을 읽지 못했습니다.",
                    "Failed to read preset file.",
                    "プリセットファイルを読み込めませんでした。",
                ));
            }
            Ok(source) if !source.requires_catalog() => self.finish_preset(source, import_at, env),
            Ok(source) => {
                self.pending_preset = Some(PendingPreset {
                    source,
                    origin: self.session.document.meta.id.clone(),
                    revision: self.session.history.current_revision(),
                    import_at,
                });
                self.poll_pending_preset(env);
                if self.has_pending_preset() {
                    self.show_toast(self.ui_state.ui_lang.pick(
                        "가구 카탈로그를 기다리는 중입니다. Esc 키로 취소할 수 있습니다.",
                        "Waiting for the furniture catalog... Press Esc to cancel.",
                        "家具カタログの読み込みを待っています。Escキーで中止できます。",
                    ));
                }
            }
        }
    }

    pub(super) fn poll_pending_preset(&mut self, env: &mut CommandDispatchEnv<'_>) {
        match take_ready(
            &mut self.pending_preset,
            &self.session.document.meta.id,
            self.session.history.current_revision(),
            self.catalog_loader.poll(),
            self.catalog.as_ref(),
        ) {
            Ok(Some(request)) => self.finish_preset(request.source, request.import_at, env),
            Ok(None) => {}
            Err(err) => {
                if matches!(err, TakeReadyError::CatalogFailed) {
                    tracing::warn!(target: "mirage_prism::editor::io", operation = "preset_resolve", error_kind = "catalog_unavailable", "Unable to load preset");
                }
                self.show_warning_toast(pending_error_toast(self.ui_state.ui_lang, &err));
            }
        }
    }

    fn finish_preset(
        &mut self,
        source: PresetInput,
        import_at: Option<u64>,
        env: &mut CommandDispatchEnv<'_>,
    ) {
        match source.resolve(self.catalog.as_deref()) {
            Ok(doc) => {
                tracing::info!(target: "mirage_prism::editor::io", operation = "preset_resolve", "Preset decoded");
                self.activate_preset(doc, true, import_at, env);
            }
            Err(err) => {
                crate::logging::report_input_error("preset_resolve", &err);
                self.show_warning_toast(self.ui_state.ui_lang.pick(
                    "프리셋을 불러오지 못했습니다.",
                    "Failed to load preset.",
                    "プリセットを読み込めませんでした。",
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_preset_follows_its_source_document_and_consumes_each_request_once() {
        let id = PresetId::new("origin").unwrap();
        let request = |revision, name| {
            Some(PendingPreset {
                source: PresetInput::parse(r#"{"houseSize":"Small"}"#, Some(name)).unwrap(),
                origin: id.clone(),
                revision,
                import_at: Some(42),
            })
        };
        let cat = Arc::new(HousingCatalog::from_furniture_and_pile_limits(
            vec![],
            vec![],
        ));
        let ready = CatalogLoadState::Ready(Arc::clone(&cat));
        let mut slot = request(7, "discard");
        assert!(
            take_ready(&mut slot, &id, 7, &CatalogLoadState::Idle, None)
                .unwrap()
                .is_none()
        );
        slot = request(7, "latest");
        assert!(
            take_ready(&mut slot, &id, 7, &ready, None)
                .unwrap()
                .is_none()
        );
        let result = take_ready(&mut slot, &id, 7, &ready, Some(&cat))
            .unwrap()
            .unwrap();
        assert_eq!(
            result.source.resolve(Some(&cat)).unwrap().meta.name,
            "latest"
        );
        assert!(
            take_ready(&mut slot, &id, 7, &ready, Some(&cat))
                .unwrap()
                .is_none()
        );
        slot = request(7, "edited");
        assert!(take_ready(&mut slot, &id, 8, &ready, Some(&cat)).is_err());
        assert!(slot.is_none());
        slot = request(7, "switched");
        assert!(
            take_ready(
                &mut slot,
                &PresetId::new("other").unwrap(),
                7,
                &ready,
                Some(&cat)
            )
            .is_err()
        );
        assert!(slot.is_none());
        slot = request(7, "failed");
        assert!(
            take_ready(
                &mut slot,
                &id,
                7,
                &CatalogLoadState::Failed("offline".into()),
                None
            )
            .is_err()
        );
        assert!(slot.is_none());
    }

    #[test]
    fn pending_error_toast_localizes_all_variants_without_leaking_internal_reason() {
        let origin_err = TakeReadyError::OriginChanged;
        let catalog_err = TakeReadyError::CatalogFailed;
        for lang in UiLanguage::ALL {
            let origin_msg = pending_error_toast(lang, &origin_err);
            let catalog_msg = pending_error_toast(lang, &catalog_err);
            assert!(!origin_msg.is_empty());
            assert!(!catalog_msg.is_empty());
            assert_ne!(origin_msg, catalog_msg);
            assert!(!catalog_msg.contains("raw internal sqpack trace"));
        }
    }
}
