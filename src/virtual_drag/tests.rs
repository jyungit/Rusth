use super::*;
use russh_sftp::client::SftpSession;
use russh_sftp::{protocol as sftp_wire, server::Handler as SftpHandler};
use rusth_core::RemoteEntryKind::{self, Directory, File};
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{implement, AgileReference, Error, Interface, Ref, HSTRING};
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::UI::Shell::*;

// Windows has one interactive drag gesture per desktop. Keep the Shell's
// drag-image manager and clipboard formats out of competing simulated gestures.
static SHELL_GESTURE: Mutex<()> = Mutex::new(());

const SIZE: usize = 300_007;
const FIRST_BLOCK: usize = 32 * 1024;

fn bytes(offset: usize, count: usize) -> Vec<u8> {
    (offset..offset + count).map(|i| (i % 251) as u8).collect()
}

fn entry(path: &str, kind: RemoteEntryKind) -> RemoteEntry {
    RemoteEntry {
        name: path.rsplit('/').next().unwrap().to_owned(),
        path: path.to_owned(),
        kind,
        is_symlink: false,
        size: SIZE as u64,
        modified_at: None,
        permissions: String::new(),
    }
}

// A local wire-level SFTP peer. Count filesystem requests independently of
// both the UI notifications and the source's release gate.
struct Peer {
    requests: Arc<AtomicUsize>,
    listed: HashSet<String>,
    probe: Option<ReadProbe>,
}
enum ReadProbe {
    Input {
        hwnd: usize,
        acknowledged: tokio::sync::oneshot::Receiver<()>,
    },
    Shell {
        hwnd: usize,
        latency: std::sync::mpsc::Sender<Duration>,
    },
    Stall {
        at: StallAt,
        waiting: Arc<AtomicBool>,
        resume: Option<tokio::sync::oneshot::Receiver<()>>,
        closed: tokio::sync::oneshot::Sender<()>,
    },
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum StallAt {
    DirectoryListing,
    PartialFile,
}
impl StallAt {
    fn handle(self) -> &'static str {
        match self {
            Self::DirectoryListing => "/many/sub",
            Self::PartialFile => "/many/sub/second.bin",
        }
    }
}
type Reply<T> = std::result::Result<T, sftp_wire::StatusCode>;
impl Peer {
    async fn stall(&mut self, operation: StallAt) -> Reply<()> {
        if let Some(ReadProbe::Stall {
            at,
            waiting,
            resume,
            ..
        }) = &mut self.probe
        {
            if *at == operation {
                let Some(resume) = resume.take() else {
                    return Ok(());
                };
                waiting.store(true, Ordering::Release);
                tokio::time::timeout(Duration::from_secs(5), resume)
                    .await
                    .map_err(|_| sftp_wire::StatusCode::Failure)?
                    .map_err(|_| sftp_wire::StatusCode::Failure)?;
            }
        }
        Ok(())
    }
}
fn attrs(directory: bool) -> sftp_wire::FileAttributes {
    sftp_wire::FileAttributes {
        size: Some(if directory { 0 } else { SIZE as u64 }),
        permissions: Some(if directory { 0o40755 } else { 0o100644 }),
        ..Default::default()
    }
}
impl SftpHandler for Peer {
    type Error = sftp_wire::StatusCode;
    fn unimplemented(&self) -> Self::Error {
        sftp_wire::StatusCode::OpUnsupported
    }
    async fn realpath(&mut self, id: u32, path: String) -> Reply<sftp_wire::Name> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        let target = match path.as_str() {
            "/cycle/back" => "/cycle",
            "/aliases/one" | "/aliases/two" => "/shared",
            _ => &path,
        };
        Ok(sftp_wire::Name {
            id,
            files: vec![sftp_wire::File::dummy(target)],
        })
    }
    async fn opendir(&mut self, id: u32, path: String) -> Reply<sftp_wire::Handle> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        self.listed.remove(&path);
        Ok(sftp_wire::Handle {
            id,
            handle: path.into(),
        })
    }
    async fn readdir(&mut self, id: u32, handle: sftp_wire::SftpHandle) -> Reply<sftp_wire::Name> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        let handle =
            std::str::from_utf8(handle.as_ref()).map_err(|_| sftp_wire::StatusCode::Failure)?;
        if handle == StallAt::DirectoryListing.handle() {
            self.stall(StallAt::DirectoryListing).await?;
        }
        if !self.listed.insert(handle.to_owned()) {
            return Err(sftp_wire::StatusCode::Eof);
        }
        let names = match handle {
            path if path.starts_with("/deep") => vec![("nested", true)],
            "/cycle" => vec![("back", true)],
            "/aliases" => vec![("one", true), ("two", true)],
            "/aliases/one" | "/aliases/two" => vec![],
            "/树" => vec![("空", true), ("sub", true)],
            "/树/sub" => vec![("test.bin", false)],
            "/树/空" => vec![],
            "/many" => vec![("first.bin", false), ("empty", true), ("sub", true)],
            "/many/sub" => vec![("second.bin", false)],
            "/many/empty" => vec![],
            _ => return Err(sftp_wire::StatusCode::NoSuchFile),
        };
        Ok(sftp_wire::Name {
            id,
            files: names
                .into_iter()
                .map(|(name, dir)| {
                    let mut metadata = attrs(dir);
                    if matches!(handle, "/cycle" | "/aliases") {
                        metadata.permissions = Some(0o120777);
                    }
                    sftp_wire::File::new(name, metadata)
                })
                .collect(),
        })
    }
    async fn open(
        &mut self,
        id: u32,
        path: String,
        _: sftp_wire::OpenFlags,
        _: sftp_wire::FileAttributes,
    ) -> Reply<sftp_wire::Handle> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        Ok(sftp_wire::Handle {
            id,
            handle: path.into(),
        })
    }
    async fn stat(&mut self, id: u32, path: String) -> Reply<sftp_wire::Attrs> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        Ok(sftp_wire::Attrs {
            id,
            attrs: attrs(
                path.starts_with("/deep")
                    || matches!(
                        path.as_str(),
                        "/树"
                            | "/树/sub"
                            | "/树/空"
                            | "/many"
                            | "/many/sub"
                            | "/many/empty"
                            | "/cycle"
                            | "/cycle/back"
                            | "/aliases"
                            | "/aliases/one"
                            | "/aliases/two"
                    ),
            ),
        })
    }
    async fn lstat(&mut self, id: u32, path: String) -> Reply<sftp_wire::Attrs> {
        self.stat(id, path).await
    }
    async fn fstat(&mut self, id: u32, handle: sftp_wire::SftpHandle) -> Reply<sftp_wire::Attrs> {
        let handle =
            std::str::from_utf8(handle.as_ref()).map_err(|_| sftp_wire::StatusCode::Failure)?;
        self.stat(id, handle.to_owned()).await
    }
    async fn read(
        &mut self,
        id: u32,
        handle: sftp_wire::SftpHandle,
        offset: u64,
        len: u32,
    ) -> Reply<sftp_wire::Data> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        let handle =
            std::str::from_utf8(handle.as_ref()).map_err(|_| sftp_wire::StatusCode::Failure)?;
        if offset > 0 && handle == StallAt::PartialFile.handle() {
            self.stall(StallAt::PartialFile).await?;
        }
        match self.probe.take() {
            Some(ReadProbe::Input { hwnd, acknowledged }) => {
                unsafe {
                    PostMessageW(
                        Some(HWND(hwnd as _)),
                        WM_CHAR,
                        WPARAM(b'x' as usize),
                        LPARAM(1),
                    )
                }
                .map_err(|_| sftp_wire::StatusCode::Failure)?;
                // Release the first block after the recipient dispatches posted
                // input from its regular UI message loop.
                tokio::time::timeout(Duration::from_secs(5), acknowledged)
                    .await
                    .map_err(|_| sftp_wire::StatusCode::Failure)?
                    .map_err(|_| sftp_wire::StatusCode::Failure)?;
            }
            Some(ReadProbe::Shell { hwnd, latency }) => {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let start = Instant::now();
                let reply = unsafe {
                    SendMessageTimeoutW(
                        HWND(hwnd as _),
                        WM_NULL,
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_BLOCK | SMTO_ABORTIFHUNG,
                        500,
                        None,
                    )
                };
                if reply.0 != 0 {
                    let _ = latency.send(start.elapsed());
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            probe => self.probe = probe,
        }
        if handle == "/short.bin" {
            return Err(sftp_wire::StatusCode::Eof);
        }
        let offset = offset as usize;
        if offset >= SIZE {
            return Err(sftp_wire::StatusCode::Eof);
        }
        Ok(sftp_wire::Data {
            id,
            data: bytes(offset, (SIZE - offset).min(len as usize).min(FIRST_BLOCK)),
        })
    }
    async fn close(&mut self, id: u32, handle: sftp_wire::SftpHandle) -> Reply<sftp_wire::Status> {
        if matches!(&self.probe, Some(ReadProbe::Stall { at, .. }) if at.handle().as_bytes() == handle.as_ref())
        {
            if let Some(ReadProbe::Stall { closed, .. }) = self.probe.take() {
                let _ = closed.send(());
            }
        }
        Ok(sftp_wire::Status {
            id,
            status_code: sftp_wire::StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        })
    }
}

fn file_paths_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

fn single_local_path(data: &IDataObject) -> Result<PathBuf> {
    unsafe {
        let mut medium = data.GetData(&file_paths_format())?;
        let handle = HDROP(medium.u.hGlobal.0);
        let len = DragQueryFileW(handle, 0, None) as usize;
        let mut wide = vec![0; len + 1];
        let count = DragQueryFileW(handle, u32::MAX, None);
        let copied = DragQueryFileW(handle, 0, Some(&mut wide)) as usize;
        ReleaseStgMedium(&mut medium);
        if count != 1 || len == 0 || copied != len {
            return Err(Error::new(E_FAIL, "expected one local file"));
        }
        Ok(OsString::from_wide(&wide[..len]).into())
    }
}

// A third-party target that implements only ordinary synchronous file drops.
// Its Drop callback and its input window live in the very same apartment.
#[implement(IDropTarget, Agile = false)]
struct FileReceiver {
    edit: HWND,
    hovered: Rc<RefCell<Option<(PathBuf, IDataObject)>>>,
    received: Rc<RefCell<Vec<u8>>>,
}

impl IDropTarget_Impl for FileReceiver_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let object = data.ok()?;
        let path = single_local_path(object)?;
        *self.hovered.borrow_mut() = Some((path, object.clone()));
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if unsafe { GetWindowTextLengthW(self.edit) } != 1 {
            return Err(Error::new(
                E_FAIL,
                "recipient entered Drop before it processed input during the SFTP read",
            ));
        }
        let path = single_local_path(data.ok()?)?;
        if self.hovered.borrow().as_ref().map(|(path, _)| path) != Some(&path) {
            return Err(Error::new(
                E_FAIL,
                "the advertised file path changed after release",
            ));
        }
        *self.received.borrow_mut() =
            std::fs::read(path).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }
}

struct Gesture {
    drag: PreparedDrag,
    source: IDropSource,
    requests: Arc<AtomicUsize>,
    reading: Arc<AtomicBool>,
    _runtime: tokio::runtime::Runtime,
}

impl Gesture {
    fn new(root: RemoteEntry, probe: Option<ReadProbe>) -> Self {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let session = runtime.block_on(async {
            let (client, server) = tokio::io::duplex(64 * 1024);
            tokio::spawn(russh_sftp::server::run(
                server,
                Peer {
                    requests: requests.clone(),
                    listed: HashSet::new(),
                    probe,
                },
            ));
            SftpSession::new(client).await.unwrap()
        });
        let reading = Arc::new(AtomicBool::new(false));
        let flag = reading.clone();
        let channel = Arc::new(move || flag.store(true, Ordering::SeqCst));
        let drag =
            PreparedDrag::new(runtime.handle().clone(), Arc::new(session), root, channel).unwrap();
        let source = drag
            .source_with(HWND::default(), None, |transfer, _| {
                transfer.prepare_with(|_| Ok(false))
            })
            .unwrap();
        Self {
            drag,
            source,
            requests,
            reading,
            _runtime: runtime,
        }
    }

    fn assert_idle(&self) {
        assert_eq!(self.requests.load(Ordering::SeqCst), 0);
        assert!(!self.reading.load(Ordering::SeqCst));
    }

    fn drop_on(self, target: &IDropTarget, window: HWND, point: POINTL) -> Result<()> {
        unsafe {
            // Supply a foreign HWND as OLE would for another process. All
            // target callbacks below go to the caller's isolated test target.
            self.source
                .cast::<IDropSourceNotify>()?
                .DragEnterTarget(window)?;
            let mut effect = DROPEFFECT_COPY;
            target.DragEnter(&self.drag.object, MK_LBUTTON, point, &mut effect)?;
            effect = DROPEFFECT_COPY;
            target.DragOver(MK_LBUTTON, point, &mut effect)?;
            assert_eq!(effect & DROPEFFECT_COPY, DROPEFFECT_COPY);
            assert_eq!(
                self.source.GiveFeedback(effect),
                DRAGDROP_S_USEDEFAULTCURSORS
            );
            assert_eq!(self.source.QueryContinueDrag(false, MK_LBUTTON), S_OK);
            self.assert_idle();
            let staged = single_local_path(&self.drag.object)?;
            assert!(!staged.exists());
            let release = self.source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0));
            if release != DRAGDROP_S_DROP {
                target.DragLeave()?;
                panic!(
                    "staging failed: {:?}",
                    self.drag.finish(release, DROPEFFECT_NONE)
                );
            }
            assert!(self.reading.load(Ordering::SeqCst));
            assert!(staged.exists(), "the staged item must exist before Drop");
            let requests = self.requests.load(Ordering::SeqCst);
            assert!(requests > 0);
            effect = DROPEFFECT_COPY;
            target.Drop(&self.drag.object, MODIFIERKEYS_FLAGS(0), point, &mut effect)?;
            assert_eq!(self.drag.finish(release, effect), Ok(true));
            assert_eq!(self.requests.load(Ordering::SeqCst), requests);
        }
        Ok(())
    }
}

#[test]
fn probes_escape_and_self_drop_never_access_sftp() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    let gesture = Gesture::new(entry("/树", Directory), None);
    unsafe {
        let object = &gesture.drag.object;
        object.QueryGetData(&file_paths_format()).ok()?;
        let path = single_local_path(object)?;
        assert!(!path.exists());
        let image_format = FORMATETC {
            cfFormat: RegisterClipboardFormatW(windows::core::w!("DragImageBits")) as u16,
            ..file_paths_format()
        };
        let mut image = object.GetData(&image_format)?;
        let image_size = windows::Win32::System::Memory::GlobalSize(image.u.hGlobal);
        ReleaseStgMedium(&mut image);
        assert!(image_size > std::mem::size_of::<SHDRAGIMAGE>());

        let notify = gesture.source.cast::<IDropSourceNotify>()?;
        notify.DragEnterTarget(GetDesktopWindow())?;
        assert_eq!(gesture.source.GiveFeedback(DROPEFFECT_NONE), S_OK);
        assert_eq!(GetCursor(), LoadCursorW(None, IDC_NO)?);
        assert_eq!(
            gesture
                .source
                .QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)),
            DRAGDROP_S_CANCEL
        );
        gesture.source.GiveFeedback(DROPEFFECT_COPY).ok()?;
        assert_eq!(
            gesture.source.QueryContinueDrag(true, MK_LBUTTON),
            DRAGDROP_S_CANCEL
        );
        let own = CreateWindowExW(
            Default::default(),
            windows::core::w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )?;
        notify.DragEnterTarget(own)?;
        assert_eq!(gesture.source.GiveFeedback(DROPEFFECT_COPY), S_OK);
        let release = gesture
            .source
            .QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0));
        DestroyWindow(own)?;
        assert_eq!(release, DRAGDROP_S_CANCEL);
        notify.DragLeaveTarget()?;
        gesture.assert_idle();
        assert_eq!(gesture.drag.finish(release, DROPEFFECT_NONE), Ok(false));
        assert!(!path.exists());
    }
    Ok(())
}

#[test]
fn virtual_directory_publishes_its_manifest_and_indexed_stream_after_release() -> Result<()> {
    use windows::Win32::System::Com::Urlmon::E_PENDING;
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    let gesture = Gesture::new(entry("/树", Directory), None);
    unsafe {
        let manifest = FORMATETC {
            cfFormat: RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW) as u16,
            ..file_paths_format()
        };
        let mut contents = FORMATETC {
            cfFormat: RegisterClipboardFormatW(CFSTR_FILECONTENTS) as u16,
            lindex: 0,
            tymed: TYMED_ISTREAM.0 as u32,
            ..file_paths_format()
        };
        gesture.drag.object.QueryGetData(&contents).ok()?;
        gesture.drag.object.QueryGetData(&manifest).ok()?;
        assert_eq!(
            gesture.drag.object.GetData(&manifest).err().unwrap().code(),
            E_PENDING
        );
        assert!(gesture.drag.object.GetData(&contents).is_err());
        gesture.assert_idle();
        gesture
            .source
            .cast::<IDropSourceNotify>()?
            .DragEnterTarget(GetDesktopWindow())?;
        gesture.source.GiveFeedback(DROPEFFECT_COPY).ok()?;
        let release = gesture
            .source
            .QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0));
        assert_eq!(release, DRAGDROP_S_DROP);
        let requests = gesture.requests.load(Ordering::SeqCst);
        let mut medium = gesture.drag.object.GetData(&manifest)?;
        let handle = medium.u.hGlobal;
        let ptr = GlobalLock(handle).cast::<u8>();
        assert!(!ptr.is_null());
        let count = ptr.cast::<u32>().read_unaligned() as usize;
        assert_eq!(count, 4);
        assert!(GlobalSize(handle) >= 4 + count * size_of::<FILEDESCRIPTORW>());
        let descriptors = ptr.add(4).cast::<FILEDESCRIPTORW>();
        let mut names = Vec::new();
        for i in 0..count {
            let name = descriptors.add(i).read_unaligned().cFileName;
            let end = name.iter().position(|&c| c == 0).unwrap();
            names.push(String::from_utf16(&name[..end]).unwrap());
        }
        let _ = GlobalUnlock(handle);
        ReleaseStgMedium(&mut medium);
        assert_eq!(names[0], "树");
        contents.lindex = names.iter().position(|n| n == r"树\sub\test.bin").unwrap() as i32;
        names.sort();
        assert_eq!(names, ["树", r"树\sub", r"树\sub\test.bin", r"树\空"]);
        let mut medium = gesture.drag.object.GetData(&contents)?;
        let stream = medium.u.pstm.as_ref().unwrap().clone();
        ReleaseStgMedium(&mut medium);
        let mut data = Vec::new();
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let mut read = 0;
            stream
                .Read(
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    Some(&mut read),
                )
                .ok()?;
            if read == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..read as usize]);
        }
        assert_eq!(gesture.requests.load(Ordering::SeqCst), requests);
        assert_eq!(data, bytes(0, SIZE));
        assert_eq!(gesture.drag.finish(release, DROPEFFECT_COPY), Ok(true));
    }
    Ok(())
}

#[test]
fn download_and_drag_reject_cycles_but_allow_sibling_aliases() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    let local = tempfile::tempdir().unwrap();
    for (path, failure) in [
        ("/cycle", Some("目录循环")),
        ("/deep", Some("超过 128 层")),
        ("/aliases", None),
    ] {
        let gesture = Gesture::new(entry(path, Directory), None);
        let transfer = &gesture.drag.transfer;
        let dest = local.path().join(&path[1..]);
        let item = rusth_core::DownloadItem {
            remote_path: path.into(),
            local_path: dest.to_string_lossy().into_owned(),
            overwrite: false,
        };
        let batch = gesture._runtime.block_on(rusth_core::sftp::download_batch(
            &transfer.session,
            &[item],
            |_| {},
        ));
        let staged = transfer.prepare_with(|_| Ok(false));
        let published = transfer.payload.staging.path();
        if let Some(message) = failure {
            assert!(batch.unwrap_err().to_string().contains(message));
            assert!(staged.unwrap_err().contains(message));
            assert!(!dest.exists() && !published.exists());
        } else {
            batch.unwrap();
            assert_eq!(staged, Ok(true));
            for name in ["one", "two"] {
                assert!(dest.join(name).is_dir() && published.join(name).is_dir());
            }
        }
    }
    Ok(())
}

#[test]
fn incomplete_download_cancels_before_drop_and_withholds_local_file() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    let gesture = Gesture::new(entry("/short.bin", File), None);
    let path = single_local_path(&gesture.drag.object)?;
    unsafe {
        gesture
            .source
            .cast::<IDropSourceNotify>()?
            .DragEnterTarget(GetDesktopWindow())?;
        gesture.source.GiveFeedback(DROPEFFECT_COPY).ok()?;
        let release = gesture
            .source
            .QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0));
        assert_eq!(release, DRAGDROP_S_CANCEL);
        assert!(gesture.drag.finish(release, DROPEFFECT_NONE).is_err());
    }
    assert!(!path.exists());
    Ok(())
}

#[test]
fn cancel_interrupts_in_flight_directory_listing_and_file_read() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    for at in [StallAt::DirectoryListing, StallAt::PartialFile] {
        let waiting = Arc::new(AtomicBool::new(false));
        let (resume, blocked) = tokio::sync::oneshot::channel();
        let (closed, remote_close) = tokio::sync::oneshot::channel();
        let probe = ReadProbe::Stall {
            at,
            waiting: waiting.clone(),
            resume: Some(blocked),
            closed,
        };
        let gesture = Gesture::new(entry("/many", Directory), Some(probe));
        let path = single_local_path(&gesture.drag.object)?;
        let partial = path.parent().unwrap().parent().unwrap().join("partial");
        let cancelled_at = Rc::new(RefCell::new(None));
        let displayed = cancelled_at.clone();
        let source = gesture
            .drag
            .source_with(HWND::default(), None, move |transfer, _| {
                transfer.prepare_with(|snapshot| {
                    if !waiting.load(Ordering::Acquire) {
                        return Ok(false);
                    }
                    // Let the UI poll the snapshot representing this held request.
                    let visible = match at {
                        StallAt::DirectoryListing => snapshot.current == "sub",
                        StallAt::PartialFile => {
                            snapshot.current == "second.bin"
                                && snapshot.completed % SIZE as u64 == FIRST_BLOCK as u64
                        }
                    };
                    if visible {
                        *displayed.borrow_mut() = Some((snapshot.completed, snapshot.total));
                    }
                    Ok(visible)
                })
            })?;
        let release = unsafe {
            source
                .cast::<IDropSourceNotify>()?
                .DragEnterTarget(GetDesktopWindow())?;
            source.GiveFeedback(DROPEFFECT_COPY).ok()?;
            source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0))
        };
        assert_eq!(release, DRAGDROP_S_CANCEL);
        assert_eq!(gesture.drag.finish(release, DROPEFFECT_NONE), Ok(false));
        let (completed, total) = cancelled_at
            .borrow()
            .expect("cancellation observed during SFTP request");
        match at {
            StallAt::DirectoryListing => assert_eq!((completed, total), (0, None)),
            StallAt::PartialFile => {
                assert!(completed > 0 && completed < (2 * SIZE) as u64);
                assert_eq!(total, Some((2 * SIZE) as u64));
            }
        }
        // A target can retain the data object after DragLeave. The cancelled
        // transfer must already have removed both partial and advertised files.
        assert!(!path.exists());
        assert!(!partial.exists());
        resume
            .send(())
            .expect("cancellation must return before the server replies");
        let attrs = gesture._runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), remote_close)
                .await
                .expect("the cancelled transfer must release its SFTP handle")
                .unwrap();
            tokio::time::timeout(
                Duration::from_secs(5),
                gesture.drag.transfer.session.metadata("/after-cancel.bin"),
            )
            .await
            .unwrap()
            .unwrap()
        });
        assert_eq!(attrs.len(), SIZE as u64);
    }
    Ok(())
}

#[test]
fn cancel_at_full_progress_still_withholds_the_completed_tree() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    let gesture = Gesture::new(entry("/many", Directory), None);
    let path = single_local_path(&gesture.drag.object)?;
    let path_at_cancel = path.clone();
    let published = Rc::new(std::cell::Cell::new(None));
    let observed = published.clone();
    let source = gesture
        .drag
        .source_with(HWND::default(), None, move |transfer, _| {
            transfer.prepare_with(|snapshot| {
                let complete = snapshot.total == Some((2 * SIZE) as u64)
                    && snapshot.total == Some(snapshot.completed);
                if complete {
                    observed.set(Some(path_at_cancel.exists()));
                }
                Ok(complete)
            })
        })?;
    let release = unsafe {
        source
            .cast::<IDropSourceNotify>()?
            .DragEnterTarget(GetDesktopWindow())?;
        source.GiveFeedback(DROPEFFECT_COPY).ok()?;
        source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0))
    };
    assert_eq!(release, DRAGDROP_S_CANCEL);
    assert_eq!(gesture.drag.finish(release, DROPEFFECT_NONE), Ok(false));
    assert_eq!(published.get(), Some(false));
    assert!(!path.exists());
    Ok(())
}

#[test]
fn shell_copies_local_file_nested_directory_and_empty_directory_after_release() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    let output = tempfile::tempdir().unwrap();
    let folder: IShellItem =
        unsafe { SHCreateItemFromParsingName(&HSTRING::from(output.path().as_os_str()), None)? };
    for root in [entry("/single.bin", File), entry("/树", Directory)] {
        let target: IDropTarget = unsafe { folder.BindToHandler(None, &BHID_SFUIObject)? };
        Gesture::new(root, None).drop_on(
            &target,
            unsafe { GetDesktopWindow() },
            POINTL::default(),
        )?;
    }
    assert_eq!(
        std::fs::read(output.path().join("single.bin")).unwrap(),
        bytes(0, SIZE)
    );
    assert_eq!(
        std::fs::read(output.path().join("树/sub/test.bin")).unwrap(),
        bytes(0, SIZE)
    );
    assert!(output.path().join("树/空").is_dir());
    Ok(())
}

#[test]
#[ignore = "copies one uniquely named test file to the interactive Windows desktop"]
fn live_desktop_stays_responsive_during_source_download() -> Result<()> {
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let desktop =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let window = view.GetWindow()?;
        let list = FindWindowExW(Some(window), None, windows::core::w!("SysListView32"), None)?;
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(list, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut raw)?;
        let icons = IAccessible::from_raw(raw);
        let mut bounds = RECT::default();
        GetWindowRect(list, &mut bounds)?;
        // Choose empty background without moving the physical pointer or
        // triggering a drop on any pre-existing desktop item.
        let point = (bounds.top + 32..bounds.bottom)
            .step_by(64)
            .flat_map(|y| {
                (bounds.left + 32..bounds.right)
                    .rev()
                    .step_by(64)
                    .map(move |x| POINTL { x, y })
            })
            .find(|p| {
                icons
                    .accHitTest(p.x, p.y)
                    .is_ok_and(|v| v.vt() == VT_I4 && i32::try_from(&v) == Ok(0))
            })
            .expect("expected an empty area on the test desktop");
        let name = format!("rusth-desktop-probe-{}.bin", uuid::Uuid::new_v4());
        let path = dirs::desktop_dir().unwrap().join(&name);
        assert!(!path.exists());
        let path = tempfile::TempPath::try_from_path(path).unwrap();
        let (latency, reply) = std::sync::mpsc::channel();
        let probe = ReadProbe::Shell {
            hwnd: window.0 as usize,
            latency,
        };
        Gesture::new(entry(&format!("/{name}"), File), Some(probe)).drop_on(
            &view.cast()?,
            window,
            point,
        )?;
        let latency = reply
            .try_recv()
            .expect("desktop UI did not respond during blocked SFTP read");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if std::fs::read(&path).is_ok_and(|contents| contents == bytes(0, SIZE)) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "desktop did not finish copying the test file"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("Desktop UI answered in {latency:?} during a 1.2s network delay");
        path.close().unwrap();
    }
    Ok(())
}

#[test]
fn explorer_folder_view_responds_during_source_download() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter_drag_thread()?;
    let output = tempfile::tempdir().unwrap();
    unsafe {
        // Host the actual Explorer folder view in a hidden test-owned window.
        let host = CreateWindowExW(
            Default::default(),
            windows::core::w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            400,
            300,
            None,
            None,
            None,
            None,
        )?;
        let browser: IExplorerBrowser =
            CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
        let rect = RECT {
            left: 0,
            top: 0,
            right: 400,
            bottom: 300,
        };
        browser.Initialize(host, &rect, None)?;
        browser.SetOptions(EBO_NOPERSISTVIEWSTATE | EBO_NOTRAVELLOG)?;
        let folder: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(output.path().as_os_str()), None)?;
        browser.BrowseToObject(&folder, SBSP_ABSOLUTE)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let view = loop {
            pump_messages();
            if let Ok(view) = browser.GetCurrentView::<IShellView>() {
                break view;
            }
            assert!(
                Instant::now() < deadline,
                "Explorer did not initialize its folder view"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        let hwnd = view.GetWindow()?;
        let reference = AgileReference::new(&view.cast::<IDropTarget>()?)?;
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds)?;
        let point = POINTL {
            x: (bounds.left + bounds.right) / 2,
            y: (bounds.top + bounds.bottom) / 2,
        };
        let (latency, reply) = std::sync::mpsc::channel();
        let probe = ReadProbe::Shell {
            hwnd: hwnd.0 as usize,
            latency,
        };
        let copy = std::thread::spawn(move || -> Result<()> {
            let _ole = OleApartment::enter_drag_thread()?;
            Gesture::new(entry("/folder-test.bin", File), Some(probe)).drop_on(
                &reference.resolve()?,
                GetDesktopWindow(),
                point,
            )
        });
        while !copy.is_finished() {
            pump_messages();
            assert!(Instant::now() < deadline, "folder copy did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
        let result = copy.join().unwrap();
        browser.Destroy()?;
        DestroyWindow(host)?;
        result?;
        let latency = reply
            .try_recv()
            .expect("Explorer did not respond while SFTP was waiting");
        assert_eq!(
            std::fs::read(output.path().join("folder-test.bin")).unwrap(),
            bytes(0, SIZE)
        );
        eprintln!("Explorer folder view answered in {latency:?} during a 1.2s network delay");
    }
    Ok(())
}

fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

#[test]
fn synchronous_file_target_processes_input_while_source_downloads() -> Result<()> {
    let _gesture = SHELL_GESTURE.lock().unwrap_or_else(|e| e.into_inner());
    let _ole = OleApartment::enter()?;
    let edit = unsafe {
        CreateWindowExW(
            Default::default(),
            windows::core::w!("EDIT"),
            None,
            WS_POPUP,
            0,
            0,
            100,
            20,
            None,
            None,
            None,
            None,
        )?
    };
    let received = Rc::new(RefCell::new(Vec::new()));
    let hovered = Rc::new(RefCell::new(None));
    let target: IDropTarget = FileReceiver {
        edit,
        hovered: hovered.clone(),
        received: received.clone(),
    }
    .into();
    let reference = AgileReference::new(&target)?;
    let (ack, acknowledged) = tokio::sync::oneshot::channel();
    let probe = ReadProbe::Input {
        hwnd: edit.0 as usize,
        acknowledged,
    };
    let copy = std::thread::spawn(move || -> Result<()> {
        let _ole = OleApartment::enter_drag_thread()?;
        let target = reference.resolve()?;
        Gesture::new(entry("/slow.bin", File), Some(probe)).drop_on(
            &target,
            unsafe { GetDesktopWindow() },
            POINTL::default(),
        )
    });

    let mut ack = Some(ack);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !copy.is_finished() {
        pump_messages();
        unsafe {
            if GetWindowTextLengthW(edit) == 1 {
                if let Some(sender) = ack.take() {
                    // Apps may keep the data object and probe it again even
                    // while the source is still waiting for the network.
                    let hover = hovered.borrow();
                    let (path, object) = hover.as_ref().unwrap();
                    assert_eq!(&single_local_path(object)?, path);
                    assert!(!path.exists());
                    let _ = sender.send(());
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "the drop source or target stopped responding"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    unsafe { DestroyWindow(edit)? };
    copy.join().unwrap()?;
    assert_eq!(*received.borrow(), bytes(0, SIZE));
    Ok(())
}
