use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::{S_FALSE, S_OK};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Query};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
use windows::core::{HRESULT, Interface};

fn wait_until_ready(mut poll: impl FnMut() -> HRESULT) -> Result<()> {
    loop {
        match poll() {
            S_OK => return Ok(()),
            S_FALSE => std::thread::yield_now(),
            hr if hr.is_err() => return Err(windows::core::Error::from_hresult(hr).into()),
            hr => return Err(anyhow!("unexpected D3D11 query status {hr:?}")),
        }
    }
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
    let result = wait_until_ready(|| {
        // SAFETY: both COM references live across this status-only call. Null output requires size zero.
        unsafe { (ctx.vtable().GetData)(ctx.as_raw(), query.as_raw(), std::ptr::null_mut(), 0, 0) }
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    impl crate::tests::logic::regressions::GpuWait {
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
}
