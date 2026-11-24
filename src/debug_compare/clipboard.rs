use anyhow::Result;
use windows::Win32::Foundation::HWND;

pub(crate) fn copy_text(hwnd: HWND, text: &str) -> Result<()> {
    crate::window::clipboard::copy_text(hwnd, text)
}
