use std::fmt;

#[derive(Clone, Copy, Debug)]
pub(crate) struct InputDiagnostic {
    pub operation: &'static str,
    pub kind: &'static str,
    pub field: Option<&'static str>,
    pub index: Option<usize>,
    pub item_id: Option<u32>,
}

// anyhow displays the original text on stderr. The file log only reads detail.
#[derive(Debug)]
pub(crate) struct InputContext {
    display: String,
    pub detail: InputDiagnostic,
}

impl InputContext {
    pub(crate) fn new(display: String, detail: InputDiagnostic) -> Self {
        Self { display, detail }
    }
}

impl fmt::Display for InputContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

impl std::error::Error for InputContext {}

#[derive(Debug)]
enum DiagnosticCode {
    Hresult(windows::core::HRESULT),
    Sqlite(i32),
}

/// Attach a fixed file-log category at a leaf that previously returned a formatted
/// anyhow error. The original text still goes through anyhow's normal CLI formatter.
#[derive(Debug)]
pub(crate) struct ClassifiedError {
    kind: &'static str,
    display: String,
    code: Option<DiagnosticCode>,
}

impl ClassifiedError {
    pub(crate) fn new(kind: &'static str, display: impl Into<String>) -> Self {
        Self {
            kind,
            display: display.into(),
            code: None,
        }
    }

    pub(crate) fn with_hresult(mut self, code: windows::core::HRESULT) -> Self {
        self.code = Some(DiagnosticCode::Hresult(code));
        self
    }

    pub(crate) fn with_sqlite_code(mut self, code: i32) -> Self {
        self.code = Some(DiagnosticCode::Sqlite(code));
        self
    }
}

impl fmt::Display for ClassifiedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

impl std::error::Error for ClassifiedError {}

pub(crate) fn hresult(error: &anyhow::Error) -> Option<windows::core::HRESULT> {
    let error = super::original_error(error);
    if let Some(err) = error.downcast_ref::<windows::core::Error>() {
        return Some(err.code());
    }
    if let Some(err) = error.downcast_ref::<crate::diag::CoreError>() {
        return err.hresult().map(windows::core::HRESULT);
    }
    match error.downcast_ref::<ClassifiedError>()?.code {
        Some(DiagnosticCode::Hresult(code)) => Some(code),
        _ => None,
    }
}

fn io_error(err: &anyhow::Error) -> Option<&std::io::Error> {
    err.downcast_ref::<std::io::Error>()
        .or_else(|| match err.downcast_ref::<physis::Error>()? {
            physis::Error::Io(io) => Some(io),
            _ => None,
        })
}

pub(crate) fn error_kind(error: &anyhow::Error) -> &'static str {
    let error = super::original_error(error);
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
    if let Some(err) = error.downcast_ref::<windows::core::Error>() {
        use windows::Win32::Foundation::{E_ACCESSDENIED, E_INVALIDARG, E_OUTOFMEMORY};
        use windows::Win32::Graphics::Dxgi::*;
        return match err.code() {
            DXGI_ERROR_DEVICE_REMOVED => "device_removed",
            DXGI_ERROR_DEVICE_RESET => "device_reset",
            DXGI_ERROR_DEVICE_HUNG => "device_hung",
            DXGI_ERROR_UNSUPPORTED => "dxgi_unsupported",
            DXGI_ERROR_INVALID_CALL => "dxgi_invalid_call",
            E_OUTOFMEMORY => "out_of_memory",
            E_ACCESSDENIED => "permission_denied",
            E_INVALIDARG => "invalid_argument",
            _ => "windows_error",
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
        return err.kind;
    }
    "application_error"
}

pub(super) struct ErrorReport {
    pub detail: InputDiagnostic,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub serde_category: Option<&'static str>,
    pub code: Option<i32>,
}

impl ErrorReport {
    pub fn new(operation: &'static str, err: &anyhow::Error) -> Self {
        let err = super::original_error(err);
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
        Self {
            detail,
            line: json.map(|j| j.line()),
            column: json.map(|j| j.column()),
            serde_category: json.map(|j| match j.classify() {
                serde_json::error::Category::Data => "data",
                serde_json::error::Category::Syntax => "syntax",
                serde_json::error::Category::Eof => "eof",
                serde_json::error::Category::Io => "io",
            }),
            code: io_error(err)
                .and_then(|e| e.raw_os_error())
                .or_else(|| hresult(err).map(|code| code.0))
                .or_else(|| match err.downcast_ref::<physis::Error>()? {
                    physis::Error::Zlib(code) => Some(*code),
                    _ => None,
                })
                .or_else(|| match err.downcast_ref::<ClassifiedError>()?.code {
                    Some(DiagnosticCode::Sqlite(code)) => Some(code),
                    _ => None,
                }),
        }
    }
}

pub(crate) fn report_input_error(operation: &'static str, err: &anyhow::Error) {
    let report = ErrorReport::new(operation, err);
    let detail = report.detail;
    tracing::error!(
        target: "mirage_prism::editor::io",
        operation = detail.operation, error_kind = detail.kind, field = detail.field,
        index = detail.index, item_id = detail.item_id, line = report.line,
        column = report.column, code = report.code, serde_category = report.serde_category, "Input operation failed"
    );
}

#[cfg(test)]
#[path = "error_tests.rs"]
mod tests;
