use std::ffi::c_void;
use std::mem::{MaybeUninit, size_of};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::{CloseHandle, HANDLE, S_FALSE, S_OK, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_FENCE_FLAG_NONE, ID3D11Device, ID3D11Device5,
    ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence, ID3D11Query,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{HRESULT, Interface};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(
        event_attributes: *const c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> *mut c_void;
}

const SPIN_PHASE: Duration = Duration::from_millis(100);
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
const FENCE_TIMEOUT_MS: u32 = 30_000;
const POLLS_PER_TIME_CHECK: u32 = 256;

struct FenceSync {
    ctx4: ID3D11DeviceContext4,
    fence: ID3D11Fence,
    event: HANDLE,
    next_value: AtomicU64,
}

impl Drop for FenceSync {
    fn drop(&mut self) {
        if !self.event.is_invalid() {
            // SAFETY: `self.event` is a unique Win32 event handle owned by this `FenceSync`.
            let _ = unsafe { CloseHandle(self.event) };
        }
    }
}

impl FenceSync {
    fn try_new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Option<Self> {
        let dev5: ID3D11Device5 = device.cast().ok()?;
        let ctx4: ID3D11DeviceContext4 = ctx.cast().ok()?;
        let mut fence: Option<ID3D11Fence> = None;
        // SAFETY: `dev5` is a valid D3D11.4 device and `fence` points to live local COM out-storage.
        unsafe {
            dev5.CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence)
                .ok()?;
        }
        let fence = fence?;
        // SAFETY: Creating an unnamed auto-reset Win32 event passes null attribute and name pointers.
        let raw_event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if raw_event.is_null() {
            return None;
        }
        let event = HANDLE(raw_event);
        Some(Self {
            ctx4,
            fence,
            event,
            next_value: AtomicU64::new(0),
        })
    }

    fn wait(&self, device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<()> {
        let target = self.next_value.fetch_add(1, Ordering::AcqRel) + 1;
        // SAFETY: `self.ctx4`, `self.fence`, `ctx`, and `self.event` all remain live for the wait.
        let setup: Result<()> = unsafe {
            self.ctx4
                .Signal(&self.fence, target)
                .context("ID3D11DeviceContext4::Signal failed")?;
            ctx.Flush();
            if self.fence.GetCompletedValue() >= target {
                return Ok(());
            }
            self.fence
                .SetEventOnCompletion(target, self.event)
                .context("ID3D11Fence::SetEventOnCompletion failed")?;
            Ok(())
        };
        attach_device_removed_context(device, setup)?;
        // SAFETY: `self.event` is a valid owned auto-reset event registered with `SetEventOnCompletion`.
        let status = unsafe { WaitForSingleObject(self.event, FENCE_TIMEOUT_MS) };
        if status == WAIT_OBJECT_0 {
            return Ok(());
        }
        if status == WAIT_TIMEOUT {
            // SAFETY: `device` is the retained D3D11 device whose fence timed out.
            let reason = unsafe { device.GetDeviceRemovedReason() }.err();
            return Err(anyhow!(
                "Timed out waiting for D3D11 fence completion after {FENCE_TIMEOUT_MS}ms (device_removed={reason:?})"
            ));
        }
        Err(anyhow!(
            "WaitForSingleObject returned unexpected status {status:?}"
        ))
    }
}

/// Hardware-interrupt-driven D3D11.4 fence waiter with `D3D11_QUERY_EVENT` fallback.
pub(super) struct FrameGpuSync {
    fence: Option<FenceSync>,
}

impl FrameGpuSync {
    pub(super) fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Self {
        Self {
            fence: FenceSync::try_new(device, ctx),
        }
    }

    pub(super) fn try_wait(
        &self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
    ) -> Result<bool> {
        let Some(fence) = &self.fence else {
            return Ok(false);
        };
        fence.wait(device, ctx)?;
        Ok(true)
    }
}

fn wait_until_ready(poll: impl FnMut() -> HRESULT) -> Result<()> {
    wait_until_ready_with_budget(poll, SPIN_PHASE, QUERY_TIMEOUT)
}

fn wait_until_ready_with_budget(
    mut poll: impl FnMut() -> HRESULT,
    spin_budget: Duration,
    timeout: Duration,
) -> Result<()> {
    let mut start: Option<Instant> = None;
    let mut polls = 0u32;
    let mut spinning = true;
    loop {
        match poll() {
            S_OK => return Ok(()),
            S_FALSE => {
                polls = polls.wrapping_add(1);
                if polls.is_multiple_of(POLLS_PER_TIME_CHECK) {
                    let elapsed = start.get_or_insert_with(Instant::now).elapsed();
                    if elapsed >= timeout {
                        return Err(anyhow!(
                            "Timed out waiting for D3D11 query completion after {:.1}s",
                            elapsed.as_secs_f64()
                        ));
                    }
                    if elapsed >= spin_budget {
                        spinning = false;
                    }
                }
                if spinning {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
            hr if hr.is_err() => return Err(windows::core::Error::from_hresult(hr).into()),
            hr => return Err(anyhow!("unexpected D3D11 query status {hr:?}")),
        }
    }
}

fn attach_device_removed_context<T>(device: &ID3D11Device, result: Result<T>) -> Result<T> {
    if let Err(error) = &result
        && error
            .downcast_ref::<windows::core::Error>()
            .is_some_and(|e| e.code() == DXGI_ERROR_DEVICE_REMOVED)
    {
        // SAFETY: device is the same retained COM object that issued the failed query.
        let reason = unsafe { device.GetDeviceRemovedReason() }.err();
        return result.with_context(|| format!("D3D11 device removed: {reason:?}"));
    }
    result
}

pub(super) fn wait_for_frame(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    query: &ID3D11Query,
) -> Result<()> {
    // SAFETY: query is a live EVENT query created on this immediate context's device.
    unsafe {
        ctx.End(query);
        ctx.Flush();
    }
    let flags = D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32;
    let result = wait_until_ready(|| {
        // SAFETY: both COM references live across this status-only call. Null output requires size zero.
        unsafe {
            (ctx.vtable().GetData)(ctx.as_raw(), query.as_raw(), std::ptr::null_mut(), 0, flags)
        }
    });
    attach_device_removed_context(device, result)
}

pub(super) fn read_query_data<T: Copy>(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    query: &ID3D11Query,
) -> Result<T> {
    let mut out = MaybeUninit::<T>::uninit();
    let byte_len = size_of::<T>() as u32;
    let flags = D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32;
    let result = wait_until_ready(|| {
        // SAFETY: both COM references and `out` stay live across GetData; `byte_len` matches `T`.
        unsafe {
            (ctx.vtable().GetData)(
                ctx.as_raw(),
                query.as_raw(),
                out.as_mut_ptr().cast::<c_void>(),
                byte_len,
                flags,
            )
        }
    });
    attach_device_removed_context(device, result)?;
    // SAFETY: GetData returned S_OK after writing `size_of::<T>()` bytes into `out`.
    Ok(unsafe { out.assume_init() })
}

#[cfg(test)]
mod tests {
    use super::*;

    impl crate::tests::logic::core_regressions::GpuWait {
        pub(crate) fn waits_for_completion_and_stops_on_error() {
            for (statuses, expected) in [
                (vec![S_FALSE, S_FALSE, S_OK], true),
                (vec![S_OK], true),
                (vec![S_FALSE, DXGI_ERROR_DEVICE_REMOVED], false),
                (vec![HRESULT(2)], false),
            ] {
                let mut steps = statuses.into_iter();
                assert_eq!(
                    wait_until_ready(|| steps.next().expect("extra poll")).is_ok(),
                    expected
                );
                assert!(steps.next().is_none());
            }
        }
    }

    #[test]
    fn wait_until_ready_times_out_cleanly() {
        let err = wait_until_ready_with_budget(|| S_FALSE, Duration::ZERO, Duration::ZERO)
            .expect_err("zero-budget query wait should time out");
        assert!(err.to_string().contains("Timed out"));
    }
}
