use std::mem::size_of;
use windows::core::{w, Error, Interface, Result};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
use windows::Win32::System::Com::{
    CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::ReleaseStgMedium;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetClassNameW, GetIconInfo, ShowWindowAsync, ICONINFO, SW_HIDE,
};

pub(super) fn attach(object: &IDataObject, directory: bool) -> Result<IDropTargetHelper> {
    unsafe {
        let helper: IDragSourceHelper =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
        let mut stock = SHSTOCKICONINFO {
            cbSize: size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        let kind = if directory {
            SIID_FOLDER
        } else {
            SIID_DOCNOASSOC
        };
        SHGetStockIconInfo(kind, SHGSI_ICON | SHGSI_LARGEICON, &mut stock)?;
        let mut icon = ICONINFO::default();
        let result = GetIconInfo(stock.hIcon, &mut icon);
        let _ = DestroyIcon(stock.hIcon);
        result?;
        let _ = DeleteObject(icon.hbmMask.into());
        let mut bitmap = BITMAP::default();
        if GetObjectW(
            icon.hbmColor.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut bitmap).cast()),
        ) == 0
        {
            let error = Error::from_thread();
            let _ = DeleteObject(icon.hbmColor.into());
            return Err(error);
        }
        let image = SHDRAGIMAGE {
            sizeDragImage: SIZE {
                cx: bitmap.bmWidth,
                cy: bitmap.bmHeight,
            },
            ptOffset: POINT { x: 0, y: 0 },
            hbmpDragImage: icon.hbmColor,
            crColorKey: COLORREF(u32::MAX),
        };
        // On success the drag-image helper owns the color bitmap.
        let attached = helper.InitializeFromBitmap(&image, object);
        if attached.is_err() {
            let _ = DeleteObject(icon.hbmColor.into());
        }
        attached?;
        helper.cast()
    }
}

pub(super) fn hide(helper: &IDropTargetHelper, object: &IDataObject) {
    unsafe {
        let _ = helper.Show(false);
        // A different process can own the image drawn by the target helper.
        // Address only the Shell image window advertised on this drag object.
        if let Some(window) = drag_window(object) {
            let mut class = [0u16; 32];
            let len = GetClassNameW(window, &mut class) as usize;
            if &class[..len] == w!("SysDragImage").as_wide() {
                let _ = ShowWindowAsync(window, SW_HIDE);
            }
        }
    }
}

fn drag_window(object: &IDataObject) -> Option<HWND> {
    unsafe {
        let format = FORMATETC {
            cfFormat: RegisterClipboardFormatW(w!("DragWindow")) as u16,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let mut medium = object.GetData(&format).ok()?;
        let mut window = None;
        if medium.tymed == format.tymed {
            let data = medium.u.hGlobal;
            // The Shell serializes this USER handle in four bytes, including on x64.
            if GlobalSize(data) >= size_of::<u32>() {
                let ptr = GlobalLock(data).cast::<i32>();
                if !ptr.is_null() {
                    window = Some(HWND(ptr.read_unaligned() as isize as _));
                    let _ = GlobalUnlock(data);
                }
            }
        }
        ReleaseStgMedium(&mut medium);
        window
    }
}
