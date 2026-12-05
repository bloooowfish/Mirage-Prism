//! Background D3D11 device creation that overlaps game-asset and scene loading.
//!
//! `D3D11CreateDevice` spends most of its time in driver initialization and needs no window, so
//! interactive startup starts it as soon as the game directory is known and joins it right before
//! the renderer is built. Any failure falls back to creating the device inline.

use std::thread::{self, JoinHandle};

use anyhow::Result;

use crate::renderer::PreparedD3dDevice;

/// Handle to a device being created on the `mirage-d3d-device` thread.
pub struct DevicePrefetch(Option<JoinHandle<Result<PreparedD3dDevice>>>);

impl DevicePrefetch {
    pub fn spawn() -> Self {
        let handle = thread::Builder::new()
            .name("mirage-d3d-device".to_owned())
            .spawn(PreparedD3dDevice::create);
        if let Err(error) = &handle {
            tracing::debug!(target: "mirage_prism::startup", operation = "device_prefetch", %error, "Device prefetch thread unavailable; creating inline");
        }
        Self(handle.ok())
    }

    /// Waits for the prefetched device. `None` means the renderer creates its own device.
    pub fn join(self) -> Option<PreparedD3dDevice> {
        match self.0?.join() {
            Ok(Ok(device)) => Some(device),
            Ok(Err(error)) => {
                tracing::warn!(target: "mirage_prism::startup", operation = "device_prefetch", error = %format!("{error:#}"), "Prefetched D3D11 device failed; retrying inline");
                None
            }
            Err(_) => {
                tracing::warn!(target: "mirage_prism::startup", operation = "device_prefetch", "Device prefetch thread panicked; creating inline");
                None
            }
        }
    }
}
