use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
    FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog,
    IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName,
    SIGDN_FILESYSPATH,
};
use windows::core::{PCWSTR, PWSTR};

#[derive(Clone, Copy, Debug)]
pub struct FileFilter<'a> {
    pub label: &'a str,
    pub pattern: &'a str,
}

struct ComInitGuard {
    uninit_on_drop: bool,
}

impl ComInitGuard {
    fn enter() -> Result<Self> {
        // SAFETY: Initializes COM STA on the current UI thread without external pointers.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                uninit_on_drop: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                uninit_on_drop: false,
            })
        } else {
            Err(anyhow!("CoInitializeEx failed: {hr:?}"))
        }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.uninit_on_drop {
            // SAFETY: Balances the successful CoInitializeEx call made on this thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct CoTaskPwstr(PWSTR);

impl CoTaskPwstr {
    fn into_path_buf(self) -> Option<PathBuf> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: self.0 holds a valid non-null NUL-terminated UTF-16 string from SIGDN_FILESYSPATH.
        let selected = unsafe { String::from_utf16_lossy(self.0.as_wide()) };
        (!selected.is_empty()).then(|| PathBuf::from(selected))
    }
}

impl Drop for CoTaskPwstr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Releases a COM task-allocated UTF-16 string returned by IShellItem::GetDisplayName.
            unsafe {
                CoTaskMemFree(Some(self.0.0.cast()));
            }
        }
    }
}

fn to_wide_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn configure_title_and_folder(dialog: &IFileDialog, title: &str, initial_dir: Option<&Path>) {
    if !title.is_empty() {
        let wide_title = to_wide_nul(title);
        // SAFETY: wide_title is NUL-terminated and stays alive for the synchronous SetTitle call.
        let _ = unsafe { dialog.SetTitle(PCWSTR(wide_title.as_ptr())) };
    }
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        let abs = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let wide: Vec<u16> = abs
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: wide is NUL-terminated for SHCreateItemFromParsingName on this COM STA thread.
        if let Ok(item) = unsafe {
            SHCreateItemFromParsingName::<PCWSTR, Option<&IBindCtx>, IShellItem>(
                PCWSTR(wide.as_ptr()),
                None,
            )
        } {
            // SAFETY: item is a valid IShellItem representing the initial directory.
            let _ = unsafe { dialog.SetFolder(&item) };
        }
    }
}

fn configure_filters(dialog: &IFileDialog, filters: &[FileFilter<'_>]) {
    if filters.is_empty() {
        return;
    }
    let backing: Vec<(Vec<u16>, Vec<u16>)> = filters
        .iter()
        .map(|f| (to_wide_nul(f.label), to_wide_nul(f.pattern)))
        .collect();
    let specs: Vec<COMDLG_FILTERSPEC> = backing
        .iter()
        .map(|(name, spec)| COMDLG_FILTERSPEC {
            pszName: PCWSTR(name.as_ptr()),
            pszSpec: PCWSTR(spec.as_ptr()),
        })
        .collect();
    // SAFETY: backing owns every NUL-terminated UTF-16 buffer referenced by specs through SetFileTypes.
    let _ = unsafe { dialog.SetFileTypes(&specs) };
    // SAFETY: 1-based index 1 selects the first filter added above.
    let _ = unsafe { dialog.SetFileTypeIndex(1) };
}

fn show_and_extract_path(dialog: &IFileDialog, hwnd: Option<HWND>) -> Option<PathBuf> {
    // SAFETY: Show runs synchronously with the optional owner HWND on the STA UI thread.
    unsafe { dialog.Show(hwnd) }.ok()?;
    // SAFETY: GetResult retrieves the single chosen filesystem IShellItem.
    let result_item = unsafe { dialog.GetResult() }.ok()?;
    // SAFETY: GetDisplayName allocates a CoTaskMem UTF-16 path freed by CoTaskPwstr on Drop.
    let pwstr = CoTaskPwstr(unsafe { result_item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?);
    pwstr.into_path_buf()
}

pub fn open_file_dialog(
    hwnd: Option<HWND>,
    title: &str,
    filters: &[FileFilter<'_>],
    initial_dir: Option<&Path>,
) -> Option<PathBuf> {
    let _com = ComInitGuard::enter().ok()?;
    // SAFETY: COM STA is initialized by ComInitGuard and dropped only after all COM objects drop.
    let dialog = unsafe {
        CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
    }
    .ok()?;
    // SAFETY: Queries current options on the live IFileOpenDialog instance.
    let opts = unsafe { dialog.GetOptions() }.ok()?;
    // SAFETY: Applies existing-file and filesystem restrictions before showing the dialog.
    unsafe {
        dialog
            .SetOptions(
                opts | FOS_FILEMUSTEXIST
                    | FOS_PATHMUSTEXIST
                    | FOS_FORCEFILESYSTEM
                    | FOS_NOCHANGEDIR,
            )
            .ok()?;
    }
    configure_title_and_folder(&dialog, title, initial_dir);
    configure_filters(&dialog, filters);
    show_and_extract_path(&dialog, hwnd)
}

pub fn open_files_dialog(
    hwnd: Option<HWND>,
    title: &str,
    filters: &[FileFilter<'_>],
    initial_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let Ok(_com) = ComInitGuard::enter() else {
        return Vec::new();
    };
    // SAFETY: COM STA is initialized by ComInitGuard and dropped only after all COM objects drop.
    let Ok(dialog) = (unsafe {
        CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
    }) else {
        return Vec::new();
    };
    // SAFETY: Queries current options on the live IFileOpenDialog instance.
    let Ok(opts) = (unsafe { dialog.GetOptions() }) else {
        return Vec::new();
    };
    // SAFETY: Applies multi-select, existing-file, and filesystem restrictions before showing the dialog.
    if unsafe {
        dialog.SetOptions(
            opts | FOS_ALLOWMULTISELECT
                | FOS_FILEMUSTEXIST
                | FOS_PATHMUSTEXIST
                | FOS_FORCEFILESYSTEM
                | FOS_NOCHANGEDIR,
        )
    }
    .is_err()
    {
        return Vec::new();
    }
    configure_title_and_folder(&dialog, title, initial_dir);
    configure_filters(&dialog, filters);
    // SAFETY: Show runs synchronously with the optional owner HWND on the STA UI thread.
    if unsafe { dialog.Show(hwnd) }.is_err() {
        return Vec::new();
    }
    // SAFETY: Retrieves the multi-selection IShellItemArray from the completed dialog.
    let Ok(items) = (unsafe { dialog.GetResults() }) else {
        return Vec::new();
    };
    // SAFETY: Queries the item count in the returned IShellItemArray.
    let Ok(count) = (unsafe { items.GetCount() }) else {
        return Vec::new();
    };
    let mut paths = Vec::with_capacity(count as usize);
    for idx in 0..count {
        // SAFETY: idx is strictly less than GetCount() on this valid IShellItemArray.
        let Ok(item) = (unsafe { items.GetItemAt(idx) }) else {
            continue;
        };
        // SAFETY: GetDisplayName allocates a CoTaskMem UTF-16 path freed by CoTaskPwstr on Drop.
        if let Ok(raw) = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
            && let Some(path) = CoTaskPwstr(raw).into_path_buf()
        {
            paths.push(path);
        }
    }
    paths
}

pub fn save_file_dialog(
    hwnd: Option<HWND>,
    title: &str,
    filters: &[FileFilter<'_>],
    default_ext: Option<&str>,
    default_name: Option<&str>,
    initial_dir: Option<&Path>,
) -> Option<PathBuf> {
    let _com = ComInitGuard::enter().ok()?;
    // SAFETY: COM STA is initialized by ComInitGuard and dropped only after all COM objects drop.
    let dialog = unsafe {
        CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)
    }
    .ok()?;
    // SAFETY: Queries current options on the live IFileSaveDialog instance.
    let opts = unsafe { dialog.GetOptions() }.ok()?;
    // SAFETY: Applies overwrite prompt and filesystem restrictions before showing the dialog.
    unsafe {
        dialog
            .SetOptions(
                opts | FOS_OVERWRITEPROMPT
                    | FOS_PATHMUSTEXIST
                    | FOS_FORCEFILESYSTEM
                    | FOS_NOCHANGEDIR,
            )
            .ok()?;
    }
    configure_title_and_folder(&dialog, title, initial_dir);
    configure_filters(&dialog, filters);
    if let Some(ext) = default_ext
        .map(|s| s.trim_start_matches('.'))
        .filter(|s| !s.is_empty())
    {
        let wide_ext = to_wide_nul(ext);
        // SAFETY: wide_ext is NUL-terminated for the synchronous SetDefaultExtension call.
        let _ = unsafe { dialog.SetDefaultExtension(PCWSTR(wide_ext.as_ptr())) };
    }
    if let Some(name) = default_name.filter(|s| !s.is_empty()) {
        let wide_name = to_wide_nul(name);
        // SAFETY: wide_name is NUL-terminated for the synchronous SetFileName call.
        let _ = unsafe { dialog.SetFileName(PCWSTR(wide_name.as_ptr())) };
    }
    show_and_extract_path(&dialog, hwnd)
}

pub fn pick_folder_dialog(
    hwnd: Option<HWND>,
    title: &str,
    initial_dir: Option<&Path>,
) -> Option<PathBuf> {
    let _com = ComInitGuard::enter().ok()?;
    // SAFETY: COM STA is initialized by ComInitGuard and dropped only after all COM objects drop.
    let dialog = unsafe {
        CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
    }
    .ok()?;
    // SAFETY: Queries current options on the live IFileOpenDialog instance.
    let opts = unsafe { dialog.GetOptions() }.ok()?;
    // SAFETY: Restricts selection to existing filesystem folders before showing the dialog.
    unsafe {
        dialog
            .SetOptions(
                opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
            )
            .ok()?;
    }
    configure_title_and_folder(&dialog, title, initial_dir);
    show_and_extract_path(&dialog, hwnd)
}
