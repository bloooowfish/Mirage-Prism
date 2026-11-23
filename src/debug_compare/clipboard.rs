use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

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

pub(crate) fn copy_text(hwnd: HWND, text: &str) -> Result<()> {
    if hwnd.is_invalid() {
        return Err(anyhow!("비교 창 핸들이 유효하지 않습니다"));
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
