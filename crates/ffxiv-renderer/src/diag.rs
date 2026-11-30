//! Core diagnostics plus Direct3D 11 / DXGI error classification.

pub use ffxiv_assets::diag::*;

/// Classifies core asset, I/O, SqPack, and D3D11/DXGI errors into stable diagnostic kinds.
pub fn classify_core_error(error: &anyhow::Error) -> &'static str {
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
    ffxiv_assets::diag::classify_core_error(error)
}
