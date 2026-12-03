use super::EditFixture;
use crate::renderer::dynamic_scene::test_failures::device_lost_error;
use crate::window::{device_recovery, recovery_state::SceneRecovery};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

#[derive(Default)]
struct Record {
    level: Option<tracing::Level>,
    incident: Option<u64>,
    attempt: Option<u64>,
    source: String,
    elapsed: Option<u64>,
    trigger: Option<i64>,
    removed: Option<i64>,
    hresult: Option<i64>,
    kind: String,
}

impl Visit for Record {
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "trigger_source" => self.source = value.into(),
            "error_kind" => self.kind = value.into(),
            _ => {}
        }
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        match field.name() {
            "trigger_hresult" => self.trigger = Some(value),
            "removed_reason" => self.removed = Some(value),
            "hresult" => self.hresult = Some(value),
            _ => {}
        }
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "incident_id" => self.incident = Some(value),
            "attempt_count" => self.attempt = Some(value),
            "elapsed_ms" => self.elapsed = Some(value),
            _ => {}
        }
    }
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Record>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Recorder {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "mirage_prism::renderer::recovery" {
            let mut record = Record {
                level: Some(*event.metadata().level()),
                ..Default::default()
            };
            event.record(&mut record);
            self.0.lock().unwrap().push(record);
        }
    }
}

#[test]
fn editing_gesture_and_rebuild_report_their_own_recovery_incidents() -> anyhow::Result<()> {
    let mut fixture = EditFixture::new()?;
    let recorder = Recorder::default();
    let subscriber = tracing_subscriber::registry().with(recorder.clone());
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let mut last_id = None;
    for source in ["scene_edit", "gesture", "scene_rebuild"] {
        let editor = &mut fixture.editor;
        match source {
            "scene_edit" => editor.reject_scene_edit(device_lost_error()),
            "gesture" => editor.abandon_transform(
                &mut fixture.renderer,
                &mut fixture.assets,
                device_lost_error(),
            ),
            _ => {
                let now = Instant::now();
                SceneRecovery::schedule_rebuild(&mut editor.recovery, now, now);
                editor.schedule_recovery(&device_lost_error(), now);
            }
        }
        let Some(SceneRecovery::ReplaceDevice(first)) = editor.recovery else {
            panic!("replacement not scheduled")
        };
        assert_ne!(last_id, Some(first.id));
        for attempt in 1..=3 {
            let Some(SceneRecovery::ReplaceDevice(mut incident)) = editor.recovery else {
                panic!("missing retry")
            };
            let attempt_at = incident.due.max(incident.started);
            assert!(incident.attempt(attempt_at));
            let result = match attempt {
                1 => Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_OUTOFMEMORY,
                )
                .into()),
                2 => Err(anyhow::anyhow!("injected replacement failure")),
                _ => Ok(()),
            };
            device_recovery::finish_replacement(editor, incident, attempt_at, result);
        }
        assert!(editor.scene_ready());
        let mut records = recorder.0.lock().unwrap();
        assert_eq!(records.len(), 4);
        for (index, record) in records.drain(..).enumerate() {
            let expected = [
                tracing::Level::WARN,
                tracing::Level::ERROR,
                tracing::Level::ERROR,
                tracing::Level::INFO,
            ];
            assert_eq!(record.level, Some(expected[index]));
            if index == 1 {
                assert_eq!(
                    record.hresult,
                    Some(i64::from(windows::Win32::Foundation::E_OUTOFMEMORY.0))
                );
                assert_eq!(record.kind, "out_of_memory");
            } else {
                assert_eq!(record.hresult, None);
            }
            if index == 0 {
                assert_eq!(
                    record.removed,
                    Some(i64::from(
                        windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0
                    ))
                );
            }
            assert_eq!(record.source, source);
            assert_eq!(record.incident, Some(first.id));
            assert_eq!(record.attempt, (index != 0).then_some(index as u64));
            assert_eq!(
                record.elapsed,
                index.checked_sub(1).map(|failed| failed as u64 * 2000)
            );
        }
        last_id = Some(first.id);
    }
    Ok(())
}

pub(super) fn exercise_frame_recovery(
    state: &mut crate::window::WindowState,
    window: &crate::window::NativeWindow,
    renderer: &mut crate::renderer::Renderer,
    assets: &mut crate::assets::GameAssets,
) -> anyhow::Result<()> {
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
    let recorder = Recorder::default();
    let _subscriber =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(recorder.clone()));
    let trigger = windows::core::Error::from_hresult(DXGI_ERROR_DEVICE_REMOVED);
    assert!(!device_recovery::check_frame_result(
        state,
        renderer,
        Err(trigger.into())
    )?);
    for _ in 0..2 {
        let Some(SceneRecovery::ReplaceDevice(mut incident)) = state.editor.recovery else {
            panic!("missing device incident")
        };
        let attempt_at = incident.due.max(incident.started);
        assert!(incident.attempt(attempt_at));
        device_recovery::finish_replacement(
            &mut state.editor,
            incident,
            attempt_at,
            Err(anyhow::anyhow!("injected replacement failure")),
        );
    }
    let Some(SceneRecovery::ReplaceDevice(incident)) = state.editor.recovery else {
        panic!("missing retry")
    };
    device_recovery::retry(state, window, renderer, assets, incident.due);
    let records = recorder.0.lock().unwrap();
    assert_eq!(records.len(), 4);
    assert_eq!(
        records[0].trigger,
        Some(i64::from(DXGI_ERROR_DEVICE_REMOVED.0))
    );
    // Only the frame result was injected; the real original D3D11 device reports S_OK.
    assert_eq!(records[0].removed, None);
    assert_eq!(records[0].source, "frame");
    assert_eq!(records[3].attempt, Some(3));
    assert!(records[3].elapsed.is_some_and(|ms| ms >= 4000));
    assert_eq!(records[3].level, Some(tracing::Level::INFO));
    assert!(
        records
            .iter()
            .all(|record| record.incident == Some(incident.id))
    );
    Ok(())
}

pub(super) fn check_exit_settings_failure(
    state: &mut crate::window::WindowState,
    window: &crate::window::NativeWindow,
) -> anyhow::Result<()> {
    let settings_file = crate::settings::resolve_settings_path(state.editor.library.repo.root());
    std::fs::create_dir(&settings_file)?;
    state.settings.interface.verbose_logging = !state.settings.interface.verbose_logging;
    let err = crate::window::persist_settings_on_exit(state, window).unwrap_err();
    assert_eq!(
        crate::logging::failure_operation(&err),
        "settings_save_on_exit"
    );
    assert_eq!(err.to_string(), "Saving changed preferences on exit");
    assert!(err.chain().count() >= 2);
    Ok(())
}
