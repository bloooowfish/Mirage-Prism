use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};

const CF_UNICODETEXT_ID: u32 = 13;

struct TextAllocation(HGLOBAL);

impl TextAllocation {
    fn new(text: &str) -> Result<Self> {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        // SAFETY: The nonempty allocation holds each UTF-16 unit including its terminator.
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(wide.as_slice())) }
            .context("GlobalAlloc")?;
        let memory = Self(handle);
        // SAFETY: memory owns a live movable allocation of the exact length needed below.
        let addr = unsafe { GlobalLock(handle) }.cast::<u16>();
        if addr.is_null() {
            return Err(windows::core::Error::from_thread()).context("GlobalLock");
        }
        // SAFETY: GlobalLock pins the allocation until GlobalUnlock; source and destination
        // are distinct and both cover wide.len() aligned u16 values.
        unsafe {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), addr, wide.len());
            let _ = GlobalUnlock(handle);
        }
        Ok(memory)
    }
}

impl Drop for TextAllocation {
    fn drop(&mut self) {
        // SAFETY: The allocation remains our responsibility unless SetClipboardData succeeded.
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

struct Open;

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: Only constructed after this calling thread successfully opens the clipboard.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct LockedGlobal {
    handle: HGLOBAL,
    ptr: *const u16,
}

impl LockedGlobal {
    fn lock(handle: HGLOBAL) -> Option<Self> {
        // SAFETY: handle was returned by GetClipboardData(CF_UNICODETEXT) while the clipboard is open.
        let ptr = unsafe { GlobalLock(handle) }.cast::<u16>();
        (!ptr.is_null()).then_some(Self { handle, ptr })
    }
}

impl Drop for LockedGlobal {
    fn drop(&mut self) {
        // SAFETY: Balances the successful GlobalLock while the clipboard remains open.
        unsafe {
            let _ = GlobalUnlock(self.handle);
        }
    }
}

pub(crate) fn copy_text(hwnd: HWND, text: &str) -> Result<()> {
    if hwnd.is_invalid() {
        return Err(anyhow!("Invalid window handle"));
    }
    let memory = TextAllocation::new(text)?;
    // SAFETY: The caller owns this live window while the synchronous copy operation runs.
    unsafe { OpenClipboard(Some(hwnd)) }.context("OpenClipboard")?;
    let _open = Open;
    // SAFETY: This thread holds the open clipboard; the unlocked movable allocation is valid
    // through the call and ownership changes only if registration succeeds.
    unsafe {
        EmptyClipboard().context("EmptyClipboard")?;
        SetClipboardData(CF_UNICODETEXT_ID, Some(HANDLE(memory.0.0)))
            .context("SetClipboardData")?;
        std::mem::forget(memory);
    }
    Ok(())
}

pub(crate) fn read_text(hwnd: HWND) -> Result<Option<String>> {
    if hwnd.is_invalid() {
        return Err(anyhow!("Invalid window handle"));
    }
    // SAFETY: The caller owns this live window while the synchronous clipboard read runs.
    unsafe { OpenClipboard(Some(hwnd)) }.context("OpenClipboard")?;
    let _open = Open;
    // SAFETY: This thread holds the open clipboard; GetClipboardData borrows a clipboard-owned handle.
    let Ok(handle) = (unsafe { GetClipboardData(CF_UNICODETEXT_ID) }) else {
        return Ok(None);
    };
    if handle.is_invalid() {
        return Ok(None);
    }
    let hglobal = HGLOBAL(handle.0);
    // SAFETY: hglobal is a valid clipboard global memory handle while the clipboard stays open.
    let byte_len = unsafe { GlobalSize(hglobal) };
    let max_units = byte_len / size_of::<u16>();
    if max_units == 0 {
        return Ok(None);
    }
    let Some(locked) = LockedGlobal::lock(hglobal) else {
        return Ok(None);
    };
    // SAFETY: GlobalLock pins at least byte_len readable bytes until locked drops before CloseClipboard.
    let units = unsafe { std::slice::from_raw_parts(locked.ptr, max_units) };
    let len = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    Ok(Some(String::from_utf16_lossy(&units[..len])))
}
