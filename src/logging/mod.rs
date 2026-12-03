mod async_writer;
mod error;
mod layer;
mod operation;
mod panic;
mod redact;
mod rotation;
#[cfg(test)]
mod tests;

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use async_writer::BoundedAsyncWriter;
use error::ErrorReport;
use layer::EventLayer;
use redact::RedactionConfig;
use rotation::{SessionFiles, SyncKind};
use tracing_subscriber::{EnvFilter, Registry, layer::SubscriberExt, reload};

pub(crate) use error::{ClassifiedError, error_kind, hresult, report_input_error};
pub(crate) use operation::{operation, operation_path, original_error};

pub(crate) fn cli_error(error: anyhow::Error) -> anyhow::Error {
    operation::into_original(error)
}

#[cfg(test)]
pub(crate) fn failure_operation(err: &anyhow::Error) -> &'static str {
    operation::failure_site(err).0
}

const DEFAULT_FILTER: &str = "warn,mirage_prism=info";
const VERBOSE_FILTER: &str = "warn,mirage_prism=debug";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILD_ID: &str = env!("MIRAGE_PRISM_BUILD_ID");
const PROFILE: &str = if cfg!(debug_assertions) {
    "debug"
} else {
    "release"
};
const SYNC_LIMIT: usize = 256 * 1024;

type FilterHandle = reload::Handle<EnvFilter, Registry>;
struct Installed {
    dir: PathBuf,
    runtime: Weak<Runtime>,
}
static INSTALLED: OnceLock<Installed> = OnceLock::new();

struct Runtime {
    files: Arc<SessionFiles>,
    redact: Arc<RedactionConfig>,
    mode: &'static str,
    stage: Mutex<&'static str>,
    env_filter: bool,
    filter: Option<FilterHandle>,
}

pub(crate) struct LogGuard {
    runtime: Option<Arc<Runtime>>,
    writer: Option<Arc<BoundedAsyncWriter>>,
}

fn utc_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn candidates() -> Vec<PathBuf> {
    [
        env_path("MIRAGE_PRISM_LOG_DIR"),
        env_path("MIRAGE_PRISM_DATA_DIR").map(|d| d.join("logs")),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("data").join("logs"))),
        env_path("LOCALAPPDATA").map(|p| p.join("Mirage Prism").join("logs")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn open_files(dirs: &[PathBuf]) -> Option<(PathBuf, Arc<SessionFiles>)> {
    let base_id = format!("{:013}-{}", utc_millis(), std::process::id());
    dirs.iter().find_map(|path| {
        let dir = std::path::absolute(path).ok()?;
        let files = SessionFiles::open(&dir, &base_id).ok()?;
        Some((dir, Arc::new(files)))
    })
}

fn runtime() -> Option<Arc<Runtime>> {
    INSTALLED.get()?.runtime.upgrade()
}

pub(crate) fn log_dir() -> Option<&'static Path> {
    INSTALLED.get().map(|s| s.dir.as_path())
}

pub(crate) fn env_filter_active() -> bool {
    runtime().is_some_and(|r| r.env_filter)
}

pub(crate) fn apply_saved_filter(verbose: bool) {
    if let Some(rt) = runtime()
        && !rt.env_filter
        && let Some(handle) = &rt.filter
    {
        let directive = if verbose {
            VERBOSE_FILTER
        } else {
            DEFAULT_FILTER
        };
        let _ = handle.reload(EnvFilter::new(directive));
    }
}

pub(crate) fn mark_stage(name: &'static str) {
    if let Some(rt) = runtime()
        && let Ok(mut stage) = rt.stage.lock()
    {
        *stage = name;
    }
}

pub(crate) struct AppDiagSink;

impl crate::diag::CoreDiagSink for AppDiagSink {
    fn mark_stage(&self, stage: &'static str) {
        mark_stage(stage);
    }

    fn enter_operation(&self, operation: &'static str) -> Option<&'static str> {
        operation::enter(operation)
    }

    fn exit_operation(&self, previous: Option<&'static str>) {
        operation::exit(previous);
    }

    fn wrap_operation_err(&self, operation: &'static str, err: anyhow::Error) -> anyhow::Error {
        operation::wrap_err(operation, err)
    }
}

pub(crate) fn init(mode: &'static str) -> LogGuard {
    let Some((dir, files)) = open_files(&candidates()) else {
        let _ = writeln!(
            io::stderr().lock(),
            "[mirage-prism] File logging disabled: no writable log directory."
        );
        return LogGuard {
            runtime: None,
            writer: None,
        };
    };
    let redact = Arc::new(RedactionConfig::from_env());
    let environment = std::env::var("MIRAGE_PRISM_LOG")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .and_then(|v| EnvFilter::try_new(v).ok());
    let env_filter = environment.is_some();
    let (filter, handle) =
        reload::Layer::new(environment.unwrap_or_else(|| EnvFilter::new(DEFAULT_FILTER)));
    let writer = BoundedAsyncWriter::new(Arc::clone(&files), Arc::clone(&redact))
        .ok()
        .map(Arc::new);
    let mut installed_filter = None;
    if let Some(w) = &writer {
        let event_layer = EventLayer::new(
            Arc::clone(w),
            Arc::clone(&redact),
            files.session_id().to_owned(),
        );
        let subscriber = Registry::default().with(filter).with(event_layer);
        if tracing::subscriber::set_global_default(subscriber).is_ok() {
            installed_filter = Some(handle);
        }
    }
    if installed_filter.is_none() {
        let _ = writeln!(
            io::stderr().lock(),
            "[mirage-prism] Session logging unavailable; independent error files are enabled."
        );
    }
    let rt = Arc::new(Runtime {
        files,
        redact,
        mode,
        stage: Mutex::new("startup"),
        env_filter: env_filter && installed_filter.is_some(),
        filter: installed_filter,
    });
    if INSTALLED
        .set(Installed {
            dir,
            runtime: Arc::downgrade(&rt),
        })
        .is_ok()
    {
        panic::install(Arc::downgrade(&rt));
    }
    let os = windows_version::OsVersion::current();
    tracing::info!(target: "mirage_prism::startup", phase = "startup", mode, version = VERSION,
        build_id = BUILD_ID, profile = PROFILE, pid = std::process::id(),
        os = %format_args!("Windows {}.{}.{}", os.major, os.minor, os.build),
        arch = std::env::consts::ARCH, locale = crate::window::detect_win32_ui_lang_id(), "Session started");
    LogGuard {
        runtime: Some(rt),
        writer,
    }
}

impl Runtime {
    fn header(&self, kind: &str, operation: &str) -> String {
        let stage = self.stage.try_lock().map(|g| *g).unwrap_or("unknown");
        format!(
            "utc_ms={} session_id={} build_id={} version={VERSION} profile={PROFILE} pid={} mode={} phase={stage} operation={operation} kind={kind}\n",
            utc_millis(),
            self.files.session_id(),
            BUILD_ID,
            std::process::id(),
            self.mode
        )
    }

    fn independent(&self, kind: SyncKind, record: &str) -> io::Result<()> {
        let safe = self.redact.bounded_record(record, SYNC_LIMIT);
        self.files.write_independent(kind, safe.as_bytes())
    }
}

impl LogGuard {
    pub(crate) fn record_fatal(&self, err: &anyhow::Error) -> bool {
        let Some(rt) = &self.runtime else {
            return false;
        };
        let (site, path) = operation::failure_site(err);
        let report = ErrorReport::new(site, err);
        let detail = report.detail;
        tracing::error!(target: "mirage_prism::startup", operation = detail.operation,
            error_kind = detail.kind, field = detail.field, index = detail.index, item_id = detail.item_id,
            code = report.code, line = report.line, column = report.column,
            serde_category = report.serde_category, "Execution failed");
        let mut record = rt.header("fatal", detail.operation);
        use std::fmt::Write;
        let _ = writeln!(record, "error_kind={}", detail.kind);
        if let Some(category) = report.serde_category {
            let _ = writeln!(record, "serde_category={category}");
        }
        if let Some(field) = detail.field {
            let _ = writeln!(record, "field={field}");
        }
        for (key, number) in [
            ("index", detail.index.map(|v| v as i64)),
            ("item_id", detail.item_id.map(i64::from)),
            ("line", report.line.map(|v| v as i64)),
            ("column", report.column.map(|v| v as i64)),
            ("code", report.code.map(i64::from)),
        ] {
            if let Some(n) = number {
                let _ = writeln!(record, "{key}={n}");
            }
        }
        if let Some(path) = path {
            let _ = writeln!(record, "path={:?}", rt.redact.redact(path));
        }
        rt.independent(SyncKind::Fatal, &record).is_ok()
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            writer.shutdown();
        }
    }
}
