//! Pure-CPU diagnostic errors and structured input error reporting for the housing domain.
//!
//! `crate::logging::error` in the application shell re-exports these types and layers
//! Win32/DXGI `HRESULT` classification on top.

use std::fmt;

#[derive(Clone, Copy, Debug)]
pub struct InputDiagnostic {
    pub operation: &'static str,
    pub kind: &'static str,
    pub field: Option<&'static str>,
    pub index: Option<usize>,
    pub item_id: Option<u32>,
}

// anyhow displays the original text on stderr. The file log only reads detail.
#[derive(Debug)]
pub struct InputContext {
    display: String,
    pub detail: InputDiagnostic,
}

impl InputContext {
    pub fn new(display: String, detail: InputDiagnostic) -> Self {
        Self { display, detail }
    }
}

impl fmt::Display for InputContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

impl std::error::Error for InputContext {}

#[derive(Clone, Copy, Debug)]
enum DiagnosticCode {
    Hresult(i32),
    Sqlite(i32),
}

/// Attach a fixed file-log category at a leaf that previously returned a formatted
/// anyhow error. The original text still goes through anyhow's normal CLI formatter.
#[derive(Debug)]
pub struct ClassifiedError {
    kind: &'static str,
    display: String,
    code: Option<DiagnosticCode>,
}

impl ClassifiedError {
    pub fn new(kind: &'static str, display: impl Into<String>) -> Self {
        Self {
            kind,
            display: display.into(),
            code: None,
        }
    }

    pub fn with_hresult_raw(mut self, code: i32) -> Self {
        self.code = Some(DiagnosticCode::Hresult(code));
        self
    }

    pub fn with_sqlite_code(mut self, code: i32) -> Self {
        self.code = Some(DiagnosticCode::Sqlite(code));
        self
    }

    pub const fn kind(&self) -> &'static str {
        self.kind
    }

    pub const fn hresult_raw(&self) -> Option<i32> {
        match self.code {
            Some(DiagnosticCode::Hresult(code)) => Some(code),
            _ => None,
        }
    }

    pub const fn sqlite_code(&self) -> Option<i32> {
        match self.code {
            Some(DiagnosticCode::Sqlite(code)) => Some(code),
            _ => None,
        }
    }
}

impl fmt::Display for ClassifiedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

impl std::error::Error for ClassifiedError {}

pub fn io_error(err: &anyhow::Error) -> Option<&std::io::Error> {
    err.downcast_ref::<std::io::Error>()
        .or_else(|| match err.downcast_ref::<physis::Error>()? {
            physis::Error::Io(io) => Some(io),
            _ => None,
        })
}

pub fn physis_zlib_code(err: &anyhow::Error) -> Option<i32> {
    match err.downcast_ref::<physis::Error>()? {
        physis::Error::Zlib(code) => Some(*code),
        _ => None,
    }
}

pub fn error_kind(error: &anyhow::Error) -> &'static str {
    if let Some(ctx) = error.downcast_ref::<InputContext>() {
        return ctx.detail.kind;
    }
    if let Some(err) = io_error(error) {
        return match err.kind() {
            std::io::ErrorKind::NotFound => "not_found",
            std::io::ErrorKind::PermissionDenied => "permission_denied",
            std::io::ErrorKind::StorageFull => "storage_full",
            std::io::ErrorKind::InvalidData => "invalid_data",
            _ => "io_error",
        };
    }
    if let Some(err) = error.downcast_ref::<serde_json::Error>() {
        return match err.classify() {
            serde_json::error::Category::Data => "json_data",
            serde_json::error::Category::Syntax => "json_syntax",
            serde_json::error::Category::Eof => "json_eof",
            serde_json::error::Category::Io => "json_io",
        };
    }
    if let Some(err) = error.downcast_ref::<physis::Error>() {
        return match err {
            physis::Error::FileNotFound { .. } => "sqpack_file_not_found",
            physis::Error::HashNotFound { .. } => "sqpack_hash_not_found",
            physis::Error::InvalidFile => "invalid_game_data",
            physis::Error::Binrw(_) => "game_data_parse_error",
            physis::Error::Zlib(_) => "game_data_decompression_error",
            physis::Error::ResolverFailed => "game_data_resolver_failed",
            _ => "game_data_error",
        };
    }
    if let Some(err) = error.downcast_ref::<crate::diag::CoreError>() {
        return err.kind();
    }
    if let Some(err) = error.downcast_ref::<ClassifiedError>() {
        return err.kind();
    }
    "application_error"
}

pub fn report_input_error(operation: &'static str, err: &anyhow::Error) {
    let detail = err.downcast_ref::<InputContext>().map_or_else(
        || {
            let op = err
                .downcast_ref::<crate::diag::CoreError>()
                .and_then(|c| c.operation())
                .unwrap_or(operation);
            InputDiagnostic {
                operation: op,
                kind: error_kind(err),
                field: None,
                index: None,
                item_id: None,
            }
        },
        |c| c.detail,
    );
    let json = err.downcast_ref::<serde_json::Error>();
    let line = json.map(|j| j.line());
    let column = json.map(|j| j.column());
    let serde_category = json.map(|j| match j.classify() {
        serde_json::error::Category::Data => "data",
        serde_json::error::Category::Syntax => "syntax",
        serde_json::error::Category::Eof => "eof",
        serde_json::error::Category::Io => "io",
    });
    let code = io_error(err)
        .and_then(|e| e.raw_os_error())
        .or_else(|| err.downcast_ref::<crate::diag::CoreError>()?.hresult())
        .or_else(|| err.downcast_ref::<ClassifiedError>()?.hresult_raw())
        .or_else(|| physis_zlib_code(err))
        .or_else(|| err.downcast_ref::<ClassifiedError>()?.sqlite_code());
    tracing::error!(
        target: "mirage_prism::editor::io",
        operation = detail.operation, error_kind = detail.kind, field = detail.field,
        index = detail.index, item_id = detail.item_id, line, column, code, serde_category,
        "Input operation failed"
    );
}
