use std::fmt;

/// Structured diagnostic error returned by the rendering core without depending on
/// application logging or CLI infrastructure.
#[derive(Debug)]
pub struct CoreError {
    kind: &'static str,
    display: String,
    hresult: Option<i32>,
    operation: Option<&'static str>,
}

impl CoreError {
    pub fn new(kind: &'static str, display: impl Into<String>) -> Self {
        Self {
            kind,
            display: display.into(),
            hresult: None,
            operation: None,
        }
    }

    pub fn with_hresult(mut self, hresult: i32) -> Self {
        self.hresult = Some(hresult);
        self
    }

    pub fn with_operation(mut self, operation: &'static str) -> Self {
        self.operation = Some(operation);
        self
    }

    pub const fn kind(&self) -> &'static str {
        self.kind
    }

    pub const fn hresult(&self) -> Option<i32> {
        self.hresult
    }

    pub const fn operation(&self) -> Option<&'static str> {
        self.operation
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

impl std::error::Error for CoreError {}

/// Optional host-supplied lifecycle/operation sink passed into core initialization.
pub trait CoreDiagSink {
    fn mark_stage(&self, _stage: &'static str) {}
    fn enter_operation(&self, _operation: &'static str) -> Option<&'static str> {
        None
    }
    fn exit_operation(&self, _previous: Option<&'static str>) {}
    fn wrap_operation_err(&self, _operation: &'static str, err: anyhow::Error) -> anyhow::Error {
        err
    }
}

pub struct NoopDiagSink;

impl CoreDiagSink for NoopDiagSink {}

struct OperationScope<'a> {
    sink: &'a dyn CoreDiagSink,
    previous: Option<&'static str>,
}

impl Drop for OperationScope<'_> {
    fn drop(&mut self) {
        self.sink.exit_operation(self.previous);
    }
}

pub fn run_operation<T>(
    sink: &dyn CoreDiagSink,
    name: &'static str,
    task: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let _scope = OperationScope {
        sink,
        previous: sink.enter_operation(name),
    };
    task().map_err(|err| sink.wrap_operation_err(name, err))
}

fn core_io_error(err: &anyhow::Error) -> Option<&std::io::Error> {
    err.downcast_ref::<std::io::Error>()
        .or_else(|| match err.downcast_ref::<physis::Error>()? {
            physis::Error::Io(io) => Some(io),
            _ => None,
        })
}

/// Classifies core asset, I/O, SqPack, and D3D11/DXGI errors into stable diagnostic kinds.
pub fn classify_core_error(error: &anyhow::Error) -> &'static str {
    if let Some(err) = error.downcast_ref::<CoreError>() {
        return err.kind();
    }
    if let Some(err) = core_io_error(error) {
        return match err.kind() {
            std::io::ErrorKind::NotFound => "not_found",
            std::io::ErrorKind::PermissionDenied => "permission_denied",
            std::io::ErrorKind::StorageFull => "storage_full",
            std::io::ErrorKind::InvalidData => "invalid_data",
            _ => "io_error",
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
    "application_error"
}
