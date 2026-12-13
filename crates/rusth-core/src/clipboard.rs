use crate::CoreError;

#[cfg(windows)]
pub fn file_paths() -> Result<Vec<String>, CoreError> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };

    const CF_HDROP: u32 = 15;
    struct OpenedClipboard;
    impl Drop for OpenedClipboard {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let _clipboard = OpenedClipboard;
        if IsClipboardFormatAvailable(CF_HDROP) == 0 {
            return Ok(Vec::new());
        }
        // GetClipboardData lends this handle until CloseClipboard. Windows
        // frees it when the clipboard changes, including after repeated pastes.
        let handle = GetClipboardData(CF_HDROP);
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        read_paths(handle)
    }
}

#[cfg(windows)]
unsafe fn read_paths(
    handle: windows_sys::Win32::UI::Shell::HDROP,
) -> Result<Vec<String>, CoreError> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Shell::DragQueryFileW;

    let count = DragQueryFileW(handle, u32::MAX, std::ptr::null_mut(), 0);
    let mut paths = Vec::new();
    for index in 0..count {
        let length = DragQueryFileW(handle, index, std::ptr::null_mut(), 0);
        let capacity = length
            .checked_add(1)
            .ok_or_else(|| CoreError::Channel("剪贴板文件路径过长".into()))?;
        let mut buffer = vec![0u16; capacity as usize];
        let copied = DragQueryFileW(handle, index, buffer.as_mut_ptr(), capacity);
        if copied == 0 || copied != length {
            return Err(CoreError::Channel("无法读取剪贴板中的文件路径".into()));
        }
        paths.push(
            OsString::from_wide(&buffer[..copied as usize])
                .to_string_lossy()
                .into_owned(),
        );
    }
    Ok(paths)
}

#[cfg(not(windows))]
pub fn file_paths() -> Result<Vec<String>, CoreError> {
    Ok(Vec::new())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows_sys::Win32::UI::Shell::DROPFILES;

    #[test]
    fn repeated_reads_leave_the_file_list_owned_by_its_provider() {
        let paths = [r"C:\文件夹\example.txt", r"C:\folder with spaces"];
        let names: Vec<_> = paths
            .iter()
            .flat_map(|p| p.encode_utf16().chain([0]))
            .chain([0])
            .collect();
        let header = DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: 1,
            ..Default::default()
        };
        let size = size_of::<DROPFILES>() + names.len() * 2;
        // Supply the same movable HDROP as a file manager, without taking
        // ownership of the user's desktop clipboard during an automated test.
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, size);
            assert!(!handle.is_null());
            let ptr = GlobalLock(handle).cast::<u8>();
            assert!(!ptr.is_null());
            ptr.cast::<DROPFILES>().write_unaligned(header);
            std::ptr::copy_nonoverlapping(
                names.as_ptr(),
                ptr.add(size_of::<DROPFILES>()).cast(),
                names.len(),
            );
            GlobalUnlock(handle);
            for _ in 0..64 {
                assert_eq!(read_paths(handle).unwrap(), paths);
                assert!(GlobalSize(handle) >= size);
            }
            assert!(GlobalFree(handle).is_null());
        }
    }
}
