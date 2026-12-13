use super::Payload;
use rusth_core::{RemoteEntry, RemoteEntryKind};
use std::mem::{size_of, size_of_val, ManuallyDrop};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{mpsc, Arc, OnceLock};
use windows::core::{
    implement, AgileReference, Error, Interface, Ref, Result, BOOL, HRESULT, HSTRING, PCWSTR,
};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::Urlmon::E_PENDING;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::*;

// Keep the data object and its local IStreams available while the drag STA is
// preparing files, and for asynchronous consumers that retain a COM reference.
type ObjectRequest = (
    Arc<Payload>,
    mpsc::Sender<Result<AgileReference<IDataObject>>>,
);
pub(super) fn serve(payload: Arc<Payload>) -> Result<IDataObject> {
    static FACTORY: OnceLock<Result<mpsc::Sender<ObjectRequest>>> = OnceLock::new();
    let factory = FACTORY
        .get_or_init(|| {
            let (send, requests) = mpsc::channel::<ObjectRequest>();
            std::thread::Builder::new()
                .name("rusth-drag-data".into())
                .spawn(move || {
                    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() };
                    for (payload, reply) in requests {
                        let object = initialized.clone().and_then(|_| {
                            let contents: IDataObject = LocalData::new(payload)?.into();
                            let object: IDataObject =
                                unsafe { SHCreateDataObject(None, None, &contents)? };
                            // Supporting targets can schedule the final local copy on
                            // their worker thread. Synchronous targets see the same files.
                            if let Ok(capability) = object.cast::<IDataObjectAsyncCapability>() {
                                let _ = unsafe { capability.SetAsyncMode(true) };
                            }
                            AgileReference::new(&object)
                        });
                        let _ = reply.send(object);
                    }
                    if initialized.is_ok() {
                        unsafe { CoUninitialize() };
                    }
                })
                .map_err(|e| Error::new(E_FAIL, e.to_string()))?;
            Ok(send)
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let (reply, ready) = mpsc::channel();
    factory
        .send((payload, reply))
        .map_err(|_| Error::from(E_FAIL))?;
    ready.recv().map_err(|_| Error::from(E_FAIL))??.resolve()
}

fn registered(name: PCWSTR) -> Result<u16> {
    let id = unsafe { RegisterClipboardFormatW(name) };
    if id == 0 {
        return Err(Error::from_thread());
    }
    Ok(id as u16)
}

fn format(id: u16, index: i32, medium: TYMED) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: index,
        tymed: medium.0 as u32,
        ..Default::default()
    }
}

// FILEGROUPDESCRIPTORW uses a DWORD count followed immediately by packed descriptors.
fn global_medium(size: usize, write: impl FnOnce(*mut u8)) -> Result<STGMEDIUM> {
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size)?;
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            let error = Error::from_thread();
            let _ = GlobalFree(Some(handle));
            return Err(error);
        }
        write(ptr.cast());
        let _ = GlobalUnlock(handle);
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: handle },
            ..Default::default()
        })
    }
}

fn descriptor(entry: &RemoteEntry, relative: &Path) -> Result<FILEDESCRIPTORW> {
    let mut name = [0u16; 260];
    let mut utf16 = relative.as_os_str().encode_wide();
    for slot in &mut name[..259] {
        let Some(c) = utf16.next() else { break };
        *slot = c;
    }
    if utf16.next().is_some() {
        return Err(Error::new(
            E_INVALIDARG,
            format!(
                "拖出的相对路径超过 Windows 虚拟文件长度限制：{}",
                relative.display()
            ),
        ));
    }
    let mut fd = FILEDESCRIPTORW {
        cFileName: name,
        dwFlags: (FD_ATTRIBUTES.0 | FD_PROGRESSUI.0 | FD_UNICODE.0) as u32,
        ..Default::default()
    };
    if entry.kind == RemoteEntryKind::Directory {
        fd.dwFileAttributes = FILE_ATTRIBUTE_DIRECTORY.0;
    } else {
        fd.dwFileAttributes = FILE_ATTRIBUTE_NORMAL.0;
        fd.dwFlags |= FD_FILESIZE.0 as u32;
        fd.nFileSizeLow = entry.size as u32;
        fd.nFileSizeHigh = (entry.size >> 32) as u32;
    }
    Ok(fd)
}

#[implement(IDataObject)]
struct LocalData {
    payload: Arc<Payload>,
    descriptor: u16,
    contents: u16,
    in_loop: u16,
}

impl LocalData {
    fn new(payload: Arc<Payload>) -> Result<Self> {
        Ok(Self {
            payload,
            descriptor: registered(CFSTR_FILEDESCRIPTORW)?,
            contents: registered(CFSTR_FILECONTENTS)?,
            in_loop: registered(CFSTR_INDRAGLOOP)?,
        })
    }

    fn paths(&self) -> Result<STGMEDIUM> {
        let path: Vec<_> = self
            .payload
            .staging
            .path()
            .as_os_str()
            .encode_wide()
            .collect();
        let header = DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: true.into(),
            ..Default::default()
        };
        // GlobalAlloc zero-fills the two terminating UTF-16 NULs.
        global_medium(size_of_val(&header) + (path.len() + 2) * 2, |ptr| unsafe {
            ptr.cast::<DROPFILES>().write_unaligned(header);
            std::ptr::copy_nonoverlapping(
                path.as_ptr(),
                ptr.add(size_of_val(&header)).cast(),
                path.len(),
            );
        })
    }

    fn descriptors(&self) -> Result<STGMEDIUM> {
        let root = &self.payload.entry;
        let name = Path::new(&root.name);
        // A virtual-file consumer may cache the first manifest it receives.
        // A directory's final entries and stream indices are only known after staging.
        let children: &[_] = match self.payload.descendants.get() {
            Some(children) => children,
            None if root.kind == RemoteEntryKind::Directory => return Err(E_PENDING.into()),
            None => &[],
        };
        let mut descriptors = Vec::with_capacity(children.len() + 1);
        descriptors.push(descriptor(root, name)?);
        for (relative, entry) in children {
            descriptors.push(descriptor(entry, &name.join(relative))?);
        }
        let count = u32::try_from(descriptors.len()).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        global_medium(4 + size_of_val(descriptors.as_slice()), |ptr| unsafe {
            ptr.cast::<u32>().write(count);
            std::ptr::copy_nonoverlapping(
                descriptors.as_ptr().cast::<u8>(),
                ptr.add(4),
                size_of_val(descriptors.as_slice()),
            );
        })
    }

    fn medium(&self, request: &FORMATETC) -> Result<STGMEDIUM> {
        if request.cfFormat == CF_HDROP.0 {
            return self.paths();
        }
        if request.cfFormat == self.descriptor {
            return self.descriptors();
        }
        let children = self.payload.descendants.get();
        if request.cfFormat == self.in_loop {
            let active = u32::from(children.is_none());
            return global_medium(size_of_val(&active), |ptr| unsafe {
                ptr.cast::<u32>().write(active)
            });
        }
        let children = children.ok_or(E_PENDING)?;
        let root = self.payload.staging.path();
        let path = match request.lindex {
            0 if self.payload.entry.kind == RemoteEntryKind::File => root.to_owned(),
            n if n > 0 => {
                let (relative, _) = children
                    .get(n as usize - 1)
                    .filter(|(_, e)| e.kind == RemoteEntryKind::File)
                    .ok_or(DV_E_LINDEX)?;
                root.join(relative)
            }
            _ => return Err(DV_E_LINDEX.into()),
        };
        let stream = unsafe {
            SHCreateStreamOnFileW(
                &HSTRING::from(path.as_os_str()),
                (STGM_READ | STGM_SHARE_DENY_WRITE).0,
            )?
        };
        Ok(STGMEDIUM {
            tymed: TYMED_ISTREAM.0 as u32,
            u: STGMEDIUM_0 {
                pstm: ManuallyDrop::new(Some(stream)),
            },
            ..Default::default()
        })
    }
}

impl IDataObject_Impl for LocalData_Impl {
    fn GetData(&self, request: *const FORMATETC) -> Result<STGMEDIUM> {
        self.QueryGetData(request).ok()?;
        self.medium(unsafe { &*request })
    }
    fn QueryGetData(&self, request: *const FORMATETC) -> HRESULT {
        let Some(request) = (unsafe { request.as_ref() }) else {
            return E_POINTER;
        };
        if request.dwAspect != DVASPECT_CONTENT.0 {
            return DV_E_DVASPECT;
        }
        let medium = if request.cfFormat == self.contents {
            TYMED_ISTREAM
        } else if request.cfFormat == CF_HDROP.0
            || request.cfFormat == self.descriptor
            || request.cfFormat == self.in_loop
        {
            TYMED_HGLOBAL
        } else {
            return DV_E_FORMATETC;
        };
        if request.tymed & medium.0 as u32 == 0 {
            return DV_E_TYMED;
        }
        S_OK
    }
    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        unsafe {
            SHCreateStdEnumFmtEtc(&[
                format(CF_HDROP.0, -1, TYMED_HGLOBAL),
                format(self.descriptor, -1, TYMED_HGLOBAL),
                format(self.contents, -1, TYMED_ISTREAM),
                format(self.in_loop, -1, TYMED_HGLOBAL),
            ])
        }
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        unsafe {
            (*out).ptd = std::ptr::null_mut();
        }
        E_NOTIMPL
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}
