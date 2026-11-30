pub(crate) use crate::diagnostics::{ClassifiedError, InputContext, InputDiagnostic};

pub(crate) fn hresult(error: &anyhow::Error) -> Option<windows::core::HRESULT> {
    let error = super::original_error(error);
    if let Some(err) = error.downcast_ref::<windows::core::Error>() {
        return Some(err.code());
    }
    if let Some(err) = error.downcast_ref::<crate::diag::CoreError>() {
        return err.hresult().map(windows::core::HRESULT);
    }
    error
        .downcast_ref::<ClassifiedError>()?
        .hresult_raw()
        .map(windows::core::HRESULT)
}

pub(crate) fn error_kind(error: &anyhow::Error) -> &'static str {
    let error = super::original_error(error);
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
    crate::diagnostics::error_kind(error)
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
            code: crate::diagnostics::io_error(err)
                .and_then(|e| e.raw_os_error())
                .or_else(|| hresult(err).map(|code| code.0))
                .or_else(|| match err.downcast_ref::<physis::Error>()? {
                    physis::Error::Zlib(code) => Some(*code),
                    _ => None,
                })
                .or_else(|| err.downcast_ref::<ClassifiedError>()?.sqlite_code()),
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
