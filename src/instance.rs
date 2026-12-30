//! One writer per GPUI profile, including isolated profiles. Windows releases
//! the file lock automatically if the process ends unexpectedly.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions, TryLockError},
    path::Path,
};
use windows::{
    core::{BOOL, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GetPropW, IsIconic, SetForegroundWindow, SetPropW, ShowWindowAsync,
            SW_RESTORE,
        },
    },
};

pub fn acquire(dir: &Path) -> anyhow::Result<Option<(File, HSTRING)>> {
    std::fs::create_dir_all(dir)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("gpui.lock"))?;
    let digest = Sha256::digest(
        dir.canonicalize()?
            .as_os_str()
            .to_string_lossy()
            .to_lowercase()
            .as_bytes(),
    );
    let property = HSTRING::from(format!("Rusth.GPUI.{}", hex::encode(digest)));
    match file.try_lock() {
        Ok(()) => Ok(Some((file, property))),
        Err(TryLockError::Error(e)) => Err(e.into()),
        Err(TryLockError::WouldBlock) => {
            // EnumWindows is synchronous, so the property name outlives the callback.
            unsafe {
                let _ = EnumWindows(Some(activate), LPARAM(property.as_ptr() as isize));
            }
            Ok(None)
        }
    }
}
pub fn register(w: &gpui::Window, property: &HSTRING) {
    if let Ok(RawWindowHandle::Win32(raw)) = HasWindowHandle::window_handle(w).map(|h| h.as_raw()) {
        let hwnd = HWND(raw.hwnd.get() as *mut _);
        // A non-null property identifies this window until Windows destroys it.
        unsafe {
            let _ = SetPropW(hwnd, property, Some(HANDLE(hwnd.0)));
        }
    }
}
unsafe extern "system" fn activate(hwnd: HWND, name: LPARAM) -> BOOL {
    if GetPropW(hwnd, PCWSTR(name.0 as *const u16)).0 == hwnd.0 {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        return BOOL(0);
    }
    BOOL(1)
}
#[cfg(test)]
mod tests {
    #[test]
    fn one_writer_per_profile() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let lock = super::acquire(a.path()).unwrap().unwrap();
        assert!(super::acquire(a.path()).unwrap().is_none());
        assert!(super::acquire(b.path()).unwrap().is_some());
        drop(lock);
        assert!(super::acquire(a.path()).unwrap().is_some());
    }
}
