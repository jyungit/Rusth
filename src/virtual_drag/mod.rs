//! Prepare local files after mouse-up, before OLE enters the receiver's Drop.
mod data;
mod image;
#[cfg(test)]
mod ole_loop_tests;
mod progress;
mod staging;
#[cfg(test)]
mod tests;

use russh_sftp::client::SftpSession;
use rusth_core::{RemoteEntry, RemoteEntryKind};
pub(crate) use staging::cleanup_stale;
use std::cell::{Cell, RefCell};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use tokio::runtime::Handle;
use tokio::sync::{oneshot, watch};
use windows::core::{implement, Result, BOOL, HRESULT};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoWaitForMultipleHandles, IDataObject, COWAIT_DEFAULT};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::IDropTargetHelper;
use windows::Win32::UI::WindowsAndMessaging::*;

type Manifest = Vec<(PathBuf, RemoteEntry)>;

#[derive(Clone, PartialEq, Eq)]
struct DownloadProgress {
    current: String,
    completed: u64,
    total: Option<u64>,
}

struct Payload {
    entry: RemoteEntry,
    staging: staging::Staging,
    descendants: OnceLock<Manifest>,
}

// Only this source-side object has access to the network.
struct Transfer {
    payload: Arc<Payload>,
    runtime: Handle,
    session: Arc<SftpSession>,
    on_read: Arc<dyn Fn() + Send + Sync>,
    error: RefCell<Option<String>>,
}

impl Transfer {
    fn prepare(&self, owner: HWND) -> std::result::Result<bool, String> {
        let entry = &self.payload.entry;
        let dialog =
            progress::Dialog::open(owner, &entry.name, entry.kind == RemoteEntryKind::Directory)
                .map_err(|e| format!("无法打开下载进度窗口：{e}"))?;
        let mut previous = None;
        self.prepare_with(|snapshot| {
            if dialog.cancelled() {
                return Ok(true);
            }
            if previous.as_ref() != Some(snapshot) {
                dialog.update(snapshot)?;
                previous = Some(snapshot.clone());
            }
            Ok(false)
        })
    }

    fn prepare_with(
        &self,
        poll: impl FnMut(&DownloadProgress) -> Result<bool>,
    ) -> std::result::Result<bool, String> {
        let result = self.download(poll).and_then(|items| {
            let Some(items) = items else {
                return Ok(false);
            };
            self.payload.staging.publish()?;
            self.payload
                .descendants
                .set(items)
                .map_err(|_| "重复提交拖放".to_owned())?;
            Ok(true)
        });
        if !matches!(result, Ok(true)) {
            self.payload.staging.discard()?;
        }
        result
    }

    fn download(
        &self,
        mut poll: impl FnMut(&DownloadProgress) -> Result<bool>,
    ) -> std::result::Result<Option<Manifest>, String> {
        let entry = &self.payload.entry;
        let initial = DownloadProgress {
            current: entry.name.clone(),
            completed: 0,
            total: (entry.kind == RemoteEntryKind::File).then_some(entry.size),
        };
        if poll(&initial).map_err(|e| e.to_string())? {
            return Ok(None);
        }
        (self.on_read)();
        let (progress, snapshots) = watch::channel(initial);
        let (cancel, cancelled) = oneshot::channel();
        let payload = self.payload.clone();
        let runtime = self.runtime.clone();
        let session = self.session.clone();
        let download = std::thread::Builder::new()
            .name("rusth-drag-download".into())
            .spawn(move || runtime.block_on(async {
                tokio::select! {
                    biased;
                    _ = cancelled => Ok(None),
                    result = payload.staging.prepare(&session, &payload.entry, &progress) => result.map(Some),
                }
            }))
            .map_err(|e| e.to_string())?;
        // Poll the button even when SFTP stalls. The STA continues to service
        // Shell calls and window messages while OLE retains the original target.
        let thread = HANDLE(download.as_raw_handle());
        let decision = loop {
            let ready =
                match unsafe { CoWaitForMultipleHandles(COWAIT_DEFAULT.0 as u32, 80, &[thread]) } {
                    Ok(_) => true,
                    Err(e) if e.code() == RPC_S_CALLPENDING => false,
                    Err(e) => break Err(e),
                };
            let snapshot = snapshots.borrow().clone();
            match poll(&snapshot) {
                Ok(true) => break Ok(false),
                Ok(false) if ready => break Ok(true),
                Ok(false) => {}
                Err(e) => break Err(e),
            }
        };
        let _ = cancel.send(());
        // The worker owns all local file handles. Join before discarding or
        // publishing, including when the user cancels just as the last read ends.
        let result = download
            .join()
            .map_err(|_| "拖出下载线程意外退出".to_string())?;
        if decision.map_err(|e| e.to_string())? {
            result
        } else {
            Ok(None)
        }
    }
}

type PrepareTransfer = dyn Fn(&Transfer, HWND) -> std::result::Result<bool, String>;

#[implement(IDropSource, IDropSourceNotify, Agile = false)]
struct DropSource {
    owner: HWND,
    forbidden: HCURSOR,
    external: Cell<bool>,
    copy_available: Cell<bool>,
    transfer: Rc<Transfer>,
    prepare: Box<PrepareTransfer>,
    input: Cell<Option<DragInput>>,
    drag_image: Option<IDropTargetHelper>,
    object: IDataObject,
}

// Share the foreground window's input while OLE captures the pointer. Detach
// before waiting for the download, so Rusth can process input independently.
struct DragInput(u32);

impl DragInput {
    fn attach(owner: HWND) -> Result<Self> {
        let window_thread = unsafe { GetWindowThreadProcessId(owner, None) };
        unsafe { AttachThreadInput(GetCurrentThreadId(), window_thread, true).ok()? };
        Ok(Self(window_thread))
    }
}

impl Drop for DragInput {
    fn drop(&mut self) {
        unsafe {
            let _ = AttachThreadInput(GetCurrentThreadId(), self.0, false);
        }
    }
}

impl IDropSourceNotify_Impl for DropSource_Impl {
    fn DragEnterTarget(&self, target: HWND) -> Result<()> {
        let root = unsafe { GetAncestor(target, GA_ROOT) };
        let root = if root.is_invalid() { target } else { root };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(root, Some(&mut pid)) };
        self.external
            .set(pid != 0 && pid != std::process::id() && root != self.owner);
        self.copy_available.set(false);
        Ok(())
    }

    fn DragLeaveTarget(&self) -> Result<()> {
        self.external.set(false);
        Ok(())
    }
}

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if !escape.as_bool() && (keys & MK_LBUTTON) == MK_LBUTTON {
            return S_OK;
        }

        // DoDragDrop normally releases capture after this callback returns.
        // During a long download the user must already be free to click other windows.
        let input = self.input.take();
        let capture = release_drag_capture();
        drop(input);
        if escape.as_bool() || !self.external.get() || !self.copy_available.get() {
            return DRAGDROP_S_CANCEL;
        }
        if let Err(error) = capture {
            *self.transfer.error.borrow_mut() = Some(error.to_string());
            return DRAGDROP_S_CANCEL;
        }
        // OLE keeps the negotiated target throughout staging. Finish visual
        // feedback as soon as the physical gesture ends.
        if let Some(helper) = &self.drag_image {
            image::hide(helper, &self.object);
        }
        match (self.prepare)(&self.transfer, self.owner) {
            Ok(true) => DRAGDROP_S_DROP,
            Ok(false) => DRAGDROP_S_CANCEL,
            Err(error) => {
                *self.transfer.error.borrow_mut() = Some(error);
                DRAGDROP_S_CANCEL
            }
        }
    }

    fn GiveFeedback(&self, effect: DROPEFFECT) -> HRESULT {
        self.copy_available
            .set((effect & DROPEFFECT_COPY) == DROPEFFECT_COPY);
        if !self.external.get() || !self.copy_available.get() {
            unsafe { SetCursor(Some(self.forbidden)) };
            return S_OK;
        }
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

fn release_drag_capture() -> Result<()> {
    unsafe {
        if !GetCapture().is_invalid() {
            ReleaseCapture()?;
        }
    }
    Ok(())
}

struct OleApartment;
impl OleApartment {
    fn enter_drag_thread() -> Result<Self> {
        // The drag worker owns this thread. Use physical screen coordinates
        // throughout the native OLE gesture.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        Self::enter()
    }

    fn enter() -> Result<Self> {
        unsafe { OleInitialize(None)? };
        Ok(Self)
    }
}
impl Drop for OleApartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

struct PreparedDrag {
    object: IDataObject,
    drag_image: Option<IDropTargetHelper>,
    transfer: Rc<Transfer>,
}

impl PreparedDrag {
    fn new(
        runtime: Handle,
        session: Arc<SftpSession>,
        entry: RemoteEntry,
        on_read: Arc<dyn Fn() + Send + Sync>,
    ) -> std::result::Result<Self, String> {
        let staging = {
            let _entered = runtime.enter();
            staging::Staging::new(&entry)?
        };
        let directory = entry.kind == RemoteEntryKind::Directory;
        let payload = Arc::new(Payload {
            entry,
            staging,
            descendants: OnceLock::new(),
        });
        let object = data::serve(payload.clone()).map_err(|e| e.to_string())?;
        let drag_image = image::attach(&object, directory).ok();
        let transfer = Rc::new(Transfer {
            payload,
            runtime,
            session,
            on_read,
            error: RefCell::new(None),
        });
        Ok(Self {
            object,
            drag_image,
            transfer,
        })
    }

    fn source(&self, owner: HWND, input: Option<DragInput>) -> Result<IDropSource> {
        self.source_with(owner, input, Transfer::prepare)
    }

    fn source_with(
        &self,
        owner: HWND,
        input: Option<DragInput>,
        prepare: impl Fn(&Transfer, HWND) -> std::result::Result<bool, String> + 'static,
    ) -> Result<IDropSource> {
        Ok(DropSource {
            owner,
            forbidden: unsafe { LoadCursorW(None, IDC_NO)? },
            external: Cell::new(false),
            copy_available: Cell::new(false),
            transfer: self.transfer.clone(),
            prepare: Box::new(prepare),
            input: Cell::new(input),
            drag_image: self.drag_image.clone(),
            object: self.object.clone(),
        }
        .into())
    }

    fn finish(&self, status: HRESULT, effect: DROPEFFECT) -> std::result::Result<bool, String> {
        if let Some(error) = self.transfer.error.borrow_mut().take() {
            return Err(error);
        }
        status.ok().map_err(|e| e.to_string())?;
        let accepted = status == DRAGDROP_S_DROP && (effect & DROPEFFECT_COPY) == DROPEFFECT_COPY;
        if accepted {
            self.transfer.payload.staging.commit();
        }
        Ok(accepted)
    }
}

pub(super) async fn start(
    hwnd: usize,
    session: Arc<SftpSession>,
    entry: RemoteEntry,
    on_read: Arc<dyn Fn() + Send + Sync>,
) -> std::result::Result<bool, String> {
    let runtime = Handle::current();
    on_drag_thread(move || {
        let drag = PreparedDrag::new(runtime, session, entry, on_read)?;
        let owner = HWND(hwnd as _);
        // A quick tap may have ended before IPC reached the drag thread.
        let primary = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } == 0 {
            VK_LBUTTON
        } else {
            VK_RBUTTON
        };
        if unsafe { GetAsyncKeyState(i32::from(primary.0)) } >= 0 {
            return Ok(false);
        }
        let input = DragInput::attach(owner).map_err(|e| e.to_string())?;
        let source = drag.source(owner, Some(input)).map_err(|e| e.to_string())?;
        let mut effect = DROPEFFECT_NONE;
        let status = unsafe { DoDragDrop(&drag.object, &source, DROPEFFECT_COPY, &mut effect) };
        drag.finish(status, effect)
    })
    .await
}

async fn on_drag_thread(
    run: impl FnOnce() -> std::result::Result<bool, String> + Send + 'static,
) -> std::result::Result<bool, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("rusth-drag-source".into())
        .spawn(move || {
            let result = OleApartment::enter_drag_thread()
                .map_err(|e| e.to_string())
                .and_then(|_ole| run());
            let _ = send.send(result);
        })
        .map_err(|e| e.to_string())?;
    receive.await.map_err(|e| e.to_string())?
}
