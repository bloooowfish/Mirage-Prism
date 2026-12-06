//! Background D3D11 device creation that overlaps game-asset and scene loading.
//!
//! `D3D11CreateDevice` spends most of its time in driver initialization and needs no window, so
//! interactive startup starts it as soon as the game directory is known and joins it right before
//! the renderer is built. Any failure falls back to creating the device inline.

use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::Result;

use crate::renderer::{LoadProfile, PreparedD3dDevice};

/// Device-thread result and its `D3D11CreateDevice` time in milliseconds.
type DeviceThreadResult = (Result<PreparedD3dDevice>, f64);

/// Handle to a device being created on the `mirage-d3d-device` thread.
pub struct DevicePrefetch(Option<JoinHandle<DeviceThreadResult>>);

/// A joined [`DevicePrefetch`] and its timings.
pub struct JoinedDevice {
    /// `None` means the renderer creates its own device.
    pub device: Option<PreparedD3dDevice>,
    /// Creation time on the prefetch thread (`None` without a thread).
    create_ms: Option<f64>,
    /// Time [`DevicePrefetch::join`] blocked.
    join_ms: f64,
}

impl JoinedDevice {
    /// Copies the timings into the renderer's load profile.
    pub fn record(&self, profile: &mut LoadProfile) {
        profile.device_join_ms = self.join_ms;
        profile.device_create_ms = self.create_ms;
    }
}

impl DevicePrefetch {
    pub fn spawn() -> Self {
        let handle = thread::Builder::new()
            .name("mirage-d3d-device".to_owned())
            .spawn(|| {
                let start = Instant::now();
                let device = PreparedD3dDevice::create();
                (device, start.elapsed().as_secs_f64() * 1000.0)
            });
        if let Err(error) = &handle {
            tracing::debug!(target: "mirage_prism::startup", operation = "device_prefetch", %error, "Device prefetch thread unavailable; creating inline");
        }
        Self(handle.ok())
    }

    /// Waits for the prefetched device.
    pub fn join(self) -> JoinedDevice {
        let start = Instant::now();
        let (device, create_ms) = match self.0.map(JoinHandle::join) {
            None => (None, None),
            Some(Ok((Ok(device), create_ms))) => (Some(device), Some(create_ms)),
            Some(Ok((Err(error), create_ms))) => {
                tracing::warn!(target: "mirage_prism::startup", operation = "device_prefetch", error = %format!("{error:#}"), "Prefetched D3D11 device failed; retrying inline");
                (None, Some(create_ms))
            }
            Some(Err(_)) => {
                tracing::warn!(target: "mirage_prism::startup", operation = "device_prefetch", "Device prefetch thread panicked; creating inline");
                (None, None)
            }
        };
        JoinedDevice {
            device,
            create_ms,
            join_ms: start.elapsed().as_secs_f64() * 1000.0,
        }
    }
}
