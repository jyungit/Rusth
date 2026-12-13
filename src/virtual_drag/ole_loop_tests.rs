use std::cell::Cell;
use std::os::windows::ffi::OsStrExt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::{implement, w, Ref, Result, BOOL, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows::Win32::UI::Shell::SHCreateDataObject;
use windows::Win32::UI::WindowsAndMessaging::*;

const DROP_POINT: POINTL = POINTL { x: 80, y: 80 };

fn post_mouse(capture: HWND, message: u32, keys: WPARAM) -> Result<()> {
    let mut pt = POINT {
        x: DROP_POINT.x,
        y: DROP_POINT.y,
    };
    unsafe {
        ScreenToClient(capture, &mut pt).ok()?;
        let packed = u32::from(pt.x as u16) | (u32::from(pt.y as u16) << 16);
        PostMessageW(Some(capture), message, keys, LPARAM(packed as isize))
    }
}

#[implement(IDropTarget, Agile = false)]
struct Receiver(Rc<Cell<Option<POINTL>>>);

impl IDropTarget_Impl for Receiver_Impl {
    fn DragEnter(
        &self,
        _: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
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
        _: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.0.set(Some(*pt));
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }
}

#[implement(IDropSource, Agile = false)]
struct Source {
    edit: HWND,
    acknowledged: mpsc::Receiver<()>,
    accepted: Cell<bool>,
    deadline: Instant,
}

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, _: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if Instant::now() > self.deadline {
            return DRAGDROP_S_CANCEL;
        }
        if !self.accepted.get() || (keys & MK_LBUTTON) == MK_LBUTTON {
            return S_OK;
        }
        // Exercise Windows' own capture lifetime inside DoDragDrop. The source
        // simulates waiting for SFTP until the receiver processes ordinary input.
        unsafe {
            if GetCapture().is_invalid()
                || super::release_drag_capture().is_err()
                || !GetCapture().is_invalid()
            {
                return DRAGDROP_S_CANCEL;
            }
            if PostMessageW(Some(self.edit), WM_CHAR, WPARAM(b'x' as usize), LPARAM(1)).is_err() {
                return DRAGDROP_S_CANCEL;
            }
        }
        match self.acknowledged.recv_timeout(Duration::from_secs(3)) {
            Ok(()) => DRAGDROP_S_DROP,
            Err(_) => DRAGDROP_S_CANCEL,
        }
    }
    fn GiveFeedback(&self, effect: DROPEFFECT) -> HRESULT {
        if (effect & DROPEFFECT_COPY) == DROPEFFECT_COPY && !self.accepted.replace(true) {
            let _ = post_mouse(unsafe { GetCapture() }, WM_LBUTTONUP, WPARAM(0));
        }
        S_OK
    }
}

fn receiver_loop(
    desktop: usize,
    source_thread: u32,
    ready: mpsc::Sender<usize>,
    acknowledged: mpsc::Sender<()>,
    done: Arc<AtomicBool>,
) -> Result<Option<POINTL>> {
    unsafe { SetThreadDesktop(HDESK(desktop as _))? };
    let _ole = super::OleApartment::enter_drag_thread()?;
    let dropped = Rc::new(Cell::new(None));
    let receiver: IDropTarget = Receiver(dropped.clone()).into();
    unsafe {
        let edit = CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            None,
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            200,
            200,
            None,
            None,
            None,
            None,
        )?;
        RegisterDragDrop(edit, &receiver)?;
        ready.send(edit.0 as usize).unwrap();
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let mut msg = MSG::default();
        let mut replied = false;
        while !done.load(Ordering::Acquire) {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            if !replied && GetWindowTextLengthW(edit) == 1 {
                let _ = acknowledged.send(());
                replied = true;
            }
            // The test desktop stays inactive. Only post input to this specific
            // drag thread's capture window; the physical pointer is never moved.
            if GetGUIThreadInfo(source_thread, &mut info).is_ok() && !info.hwndCapture.is_invalid()
            {
                let _ = post_mouse(
                    info.hwndCapture,
                    WM_MOUSEMOVE,
                    WPARAM(MK_LBUTTON.0 as usize),
                );
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        RevokeDragDrop(edit)?;
        DestroyWindow(edit)?;
    }
    Ok(dropped.get())
}

#[test]
#[ignore = "uses an isolated Windows desktop to exercise the native OLE drag loop"]
fn native_ole_drops_after_releasing_mouse_capture() -> Result<()> {
    let name = HSTRING::from(format!("Rusth-OLE-test-{}", uuid::Uuid::new_v4()));
    let desktop =
        unsafe { CreateDesktopW(&name, None, None, Default::default(), GENERIC_ALL.0, None)? };
    let raw = desktop.0 as usize;
    let result = std::thread::spawn(move || -> Result<()> {
        unsafe { SetThreadDesktop(HDESK(raw as _))? };
        let _ole = super::OleApartment::enter_drag_thread()?;
        let data: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
        let source_id = unsafe { GetCurrentThreadId() };
        let (ready, window) = mpsc::channel();
        let (reply, acknowledged) = mpsc::channel();
        let done = Arc::new(AtomicBool::new(false));
        let stop = done.clone();
        let target = std::thread::spawn(move || receiver_loop(raw, source_id, ready, reply, stop));
        let source: IDropSource = Source {
            edit: HWND(window.recv().expect("receiver window") as _),
            accepted: Cell::new(false),
            acknowledged,
            deadline: Instant::now() + Duration::from_secs(5),
        }
        .into();
        let mut effect = DROPEFFECT_NONE;
        let status = unsafe { DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect) };
        done.store(true, Ordering::Release);
        let pt = target.join().unwrap()?;
        assert_eq!(status, DRAGDROP_S_DROP);
        assert_eq!(effect, DROPEFFECT_COPY);
        assert_eq!(pt, Some(DROP_POINT));
        Ok(())
    })
    .join();
    unsafe { CloseDesktop(desktop)? };
    result.unwrap()
}

const PRIVATE_DESKTOP: &str = "Rusth-shell-test-";

pub(super) fn desktop_name(thread: u32) -> Result<String> {
    unsafe {
        let desktop = GetThreadDesktop(thread)?;
        let mut name = [0u16; 128];
        GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            std::mem::size_of_val(&name) as u32,
            None,
        )?;
        Ok(String::from_utf16_lossy(
            &name[..name.iter().position(|&n| n == 0).unwrap()],
        ))
    }
}

// Start the whole test process on a private desktop so the Shell's own
// dialog thread inherits it. No input or window is sent to the active desktop.
pub(super) fn on_private_desktop(
    test_name: &str,
    run: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    const CHILD: &str = "private-shell-child";
    if std::env::args().any(|arg| arg == CHILD) {
        let desktop = desktop_name(unsafe { GetCurrentThreadId() })?;
        assert!(desktop.starts_with(PRIVATE_DESKTOP));
        return run(&desktop);
    }
    let name = HSTRING::from(format!("{PRIVATE_DESKTOP}{}", uuid::Uuid::new_v4()));
    let exe = std::env::current_exe().unwrap();
    let mut args: Vec<u16> = exe.as_os_str().encode_wide().collect();
    args.insert(0, b'"' as u16);
    args.extend(
        format!("\" {test_name} --ignored --nocapture --skip {CHILD}")
            .encode_utf16()
            .chain([0]),
    );
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(name.as_ptr().cast_mut()),
        ..Default::default()
    };
    let mut child = PROCESS_INFORMATION::default();
    unsafe {
        let desktop = CreateDesktopW(&name, None, None, Default::default(), GENERIC_ALL.0, None)?;
        let launch = CreateProcessW(
            &HSTRING::from(exe.as_os_str()),
            Some(PWSTR(args.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &startup,
            &mut child,
        );
        if let Err(error) = launch {
            CloseDesktop(desktop)?;
            return Err(error);
        }
        CloseHandle(child.hThread)?;
        let waited = WaitForSingleObject(child.hProcess, 15_000);
        if waited == WAIT_TIMEOUT {
            TerminateProcess(child.hProcess, 1)?;
            WaitForSingleObject(child.hProcess, 5_000);
        }
        let mut exit = 1;
        GetExitCodeProcess(child.hProcess, &mut exit)?;
        CloseHandle(child.hProcess)?;
        CloseDesktop(desktop)?;
        assert_eq!(waited, WAIT_OBJECT_0);
        assert_eq!(exit, 0, "{test_name} failed on its private desktop");
    }
    Ok(())
}

fn pump_until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !done() {
        assert!(Instant::now() < deadline, "Shell drag image timed out");
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
#[ignore = "uses the real Shell drag image on an inactive Windows desktop"]
fn native_drag_image_is_hidden_on_release() -> Result<()> {
    on_private_desktop("native_drag_image_is_hidden_on_release", |_desktop| {
        use windows::core::AgileReference;
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDropTargetHelper};

        let _ole = super::OleApartment::enter_drag_thread()?;
        for directory in [false, true] {
            let data: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
            let source = super::image::attach(&data, directory)?;
            let shared = AgileReference::new(&data)?;
            let (entered, hovered) = mpsc::channel();
            let (finish, release) = mpsc::channel();
            // A separate receiver STA manages its own Shell drag-image helper.
            let target = std::thread::spawn(move || -> Result<()> {
                let _ole = super::OleApartment::enter_drag_thread()?;
                let data = shared.resolve()?;
                unsafe {
                    let window = CreateWindowExW(
                        Default::default(),
                        w!("STATIC"),
                        None,
                        WS_POPUP | WS_VISIBLE,
                        10,
                        10,
                        220,
                        200,
                        None,
                        None,
                        None,
                        None,
                    )?;
                    let helper: IDropTargetHelper =
                        CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
                    let point = POINT { x: 80, y: 80 };
                    helper.DragEnter(window, &data, &point, DROPEFFECT_COPY)?;
                    helper.DragOver(&point, DROPEFFECT_COPY)?;
                    entered.send(()).unwrap();
                    pump_until(|| release.try_recv().is_ok());
                    helper.Drop(&data, &point, DROPEFFECT_COPY)?;
                    assert!(IsWindowVisible(window).as_bool());
                    DestroyWindow(window)?;
                }
                Ok(())
            });
            pump_until(|| hovered.try_recv().is_ok());
            // Inspect the actual visible Shell window independently of the
            // source's clipboard-format lookup, before allowing the target to Drop.
            let mut ghost = HWND::default();
            pump_until(|| unsafe {
                if let Ok(window) = FindWindowW(w!("SysDragImage"), None) {
                    ghost = window;
                }
                IsWindowVisible(ghost).as_bool()
            });
            super::image::hide(&source, &data);
            pump_until(|| !unsafe { IsWindowVisible(ghost) }.as_bool());
            finish.send(()).unwrap();
            pump_until(|| target.is_finished());
            target.join().unwrap()?;
        }
        Ok(())
    })
}
