//! A zero-timeout filename-change probe keeps the steady single-instance path
//! free of directory enumeration. The session locks settle liveness after a
//! crash, which need not rename or delete a file.
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{
            FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification,
            FindFirstChangeNotificationW, FindNextChangeNotification,
        },
        System::Threading::WaitForSingleObject,
    },
    core::PCWSTR,
};

pub(super) struct DirectoryChanges {
    #[cfg(windows)]
    // Kept as a platform-sized handle value, owned here and accessed only by
    // the serialized segment worker. This handle is not closed by CloseHandle.
    notification: Option<usize>,
}

impl DirectoryChanges {
    pub(super) fn new(dir: &Path) -> Self {
        #[cfg(windows)]
        {
            let path: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: path is NUL-terminated and remains alive for this call.
            let handle = unsafe {
                FindFirstChangeNotificationW(
                    PCWSTR(path.as_ptr()),
                    false,
                    FILE_NOTIFY_CHANGE_FILE_NAME,
                )
            };
            Self {
                notification: handle.ok().map(|h| h.0 as usize),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = dir;
            Self {}
        }
    }

    pub(super) fn changed(&mut self) -> bool {
        #[cfg(windows)]
        if let Some(raw) = self.notification {
            let handle = HANDLE(raw as _);
            // SAFETY: this object owns the notification handle, and the call never waits.
            let status = unsafe { WaitForSingleObject(handle, 0) };
            if status == WAIT_TIMEOUT {
                return false;
            }
            if status == WAIT_OBJECT_0 {
                // SAFETY: re-arm the signaled handle before the inventory scan.
                if unsafe { FindNextChangeNotification(handle) }.is_ok() {
                    return true;
                }
            }
            self.close();
        }
        // A filesystem lacking Windows change notifications uses a fresh scan.
        true
    }

    #[cfg(windows)]
    fn close(&mut self) {
        if let Some(raw) = self.notification.take() {
            // SAFETY: exactly one close balances the successful FindFirst call.
            let _ = unsafe { FindCloseChangeNotification(HANDLE(raw as _)) };
        }
    }
}

#[cfg(windows)]
impl Drop for DirectoryChanges {
    fn drop(&mut self) {
        self.close();
    }
}
