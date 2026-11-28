use super::*;
use std::sync::Mutex;
use tracing_subscriber::prelude::*;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn unknown_target_message_and_unapproved_fields_never_reach_file() {
    let config = Arc::new(RedactionConfig::new(
        [(r"D:\Profiles\alice".to_string(), "<USER_HOME>")],
        Some("alice".into()),
    ));
    let capture = Capture::default();
    let writer = Arc::new(
        BoundedAsyncWriter::new_with_sink(capture.clone(), config.clone(), "s1".into()).unwrap(),
    );
    let layer = EventLayer::new(writer.clone(), config, "s1".into());
    let large = "집".repeat(4 * 1024 * 1024);
    tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), || {
        tracing::warn!(target: "physis::resource::sqpack", path = ?r"D:\Profiles\alice\bad.json", input = "SECRET", "external SECRET");
        tracing::warn!(target: "any_dependency", path = r"C:\safe\SECRET.txt", "external SECRET");
        tracing::info!(target: "mirage_prism::startup", contents = "SECRET", operation = "test", phase = "a\nb", "Known operation");
        tracing::warn!(target: "mirage_prism::renderer::d3d11", adapter = %large, operation = "setup", "Large adapter");
    });
    writer.shutdown();
    let output = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(
        output.contains("<USER_HOME>") && !output.contains("alice") && !output.contains("SECRET")
    );
    assert!(output.contains("operation=test") && output.contains(r"phase=a\nb"));
    assert!(output.contains("operation=setup") && output.contains("adapter=[oversize]"));
    assert_eq!(output.lines().count(), 4);
    assert!(output.lines().all(|line| line.len() < EVENT_LIMIT));
}
