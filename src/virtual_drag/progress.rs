use super::DownloadProgress;
use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{
    CLSID_ProgressDialog, IProgressDialog, StrFormatByteSizeEx, PROGDLG_NOTIME,
    SFBS_FLAGS_TRUNCATE_UNDISPLAYED_DECIMAL_DIGITS,
};

pub(super) struct Dialog(IProgressDialog);

impl Dialog {
    pub(super) fn open(owner: HWND, name: &str, directory: bool) -> Result<Self> {
        unsafe {
            let shell: IProgressDialog =
                CoCreateInstance(&CLSID_ProgressDialog, None, CLSCTX_INPROC_SERVER)?;
            shell.SetTitle(w!("Rusth · 下载远程文件"))?;
            shell.SetLine(1, &HSTRING::from(name), true, None)?;
            let status = if directory {
                w!("正在统计目录…")
            } else {
                w!("正在准备下载…")
            };
            shell.SetLine(2, status, false, None)?;
            shell.SetCancelMsg(w!("正在取消下载…"), None)?;
            shell.StartProgressDialog(
                (!owner.is_invalid()).then_some(owner),
                None,
                PROGDLG_NOTIME,
                None,
            )?;
            Ok(Self(shell))
        }
    }

    pub(super) fn update(&self, progress: &DownloadProgress) -> Result<()> {
        unsafe {
            self.0
                .SetLine(1, &HSTRING::from(&progress.current), true, None)?;
            if let Some(total) = progress.total {
                let percent = (u128::from(progress.completed) * 100).checked_div(u128::from(total));
                let mut text = format!(
                    "已下载 {} / {}",
                    byte_size(progress.completed),
                    byte_size(total)
                );
                if let Some(percent) = percent {
                    text.push_str(&format!("（{percent}%）"));
                }
                self.0.SetLine(2, &HSTRING::from(text), false, None)?;
                self.0.SetProgress64(progress.completed, total.max(1))?;
            }
            Ok(())
        }
    }

    pub(super) fn cancelled(&self) -> bool {
        unsafe { self.0.HasUserCancelled().as_bool() }
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        let _ = unsafe { self.0.StopProgressDialog() };
    }
}

fn byte_size(bytes: u64) -> String {
    let mut text = [0u16; 64];
    if unsafe {
        StrFormatByteSizeEx(
            bytes,
            SFBS_FLAGS_TRUNCATE_UNDISPLAYED_DECIMAL_DIGITS,
            &mut text,
        )
    }
    .is_ok()
    {
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        String::from_utf16_lossy(&text[..end])
    } else {
        format!("{bytes} 字节")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::core::Interface;
    use windows::Win32::System::Ole::IOleWindow;
    use windows::Win32::UI::WindowsAndMessaging::*;

    #[test]
    #[ignore = "creates the Shell's progress dialog on a temporary private Windows desktop"]
    fn native_progress_cancel_button() -> Result<()> {
        super::super::ole_loop_tests::on_private_desktop(
            "native_progress_cancel_button",
            exercise_dialog,
        )
    }

    fn exercise_dialog(desktop: &str) -> Result<()> {
        let _ole = super::super::OleApartment::enter()?;
        let dialog = Dialog::open(HWND::default(), "download.bin", false)?;
        dialog.update(&DownloadProgress {
            current: "download.bin".into(),
            total: Some(4096),
            completed: 1024,
        })?;
        unsafe {
            let window = dialog.0.cast::<IOleWindow>()?.GetWindow()?;
            assert_eq!(
                super::super::ole_loop_tests::desktop_name(GetWindowThreadProcessId(window, None))?,
                desktop
            );
            use windows::Win32::System::Variant::VARIANT;
            use windows::Win32::UI::Accessibility::*;
            let deadline = Instant::now() + Duration::from_secs(8);
            while !IsWindowVisible(window).as_bool() {
                assert!(
                    Instant::now() < deadline,
                    "the progress window did not appear"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let root = ui.ElementFromHandle(window)?;
            let element = |id: &str| -> Result<IUIAutomationElement> {
                let condition =
                    ui.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(id))?;
                root.FindFirst(TreeScope_Descendants, &condition)
            };
            assert_eq!(element("headerText")?.CurrentName()?, "download.bin");
            assert!(element("LocLabel1")?
                .CurrentName()?
                .to_string()
                .contains("25%"));
            let cancel: IUIAutomationInvokePattern =
                element("CancelButton")?.GetCurrentPatternAs(UIA_InvokePatternId)?;
            assert!(!dialog.cancelled());
            cancel.Invoke()?;
            while !dialog.cancelled() {
                assert!(
                    Instant::now() < deadline,
                    "the Cancel button did not cancel"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(dialog);
            // StopProgressDialog posts its close to the Shell's UI thread.
            while IsWindow(Some(window)).as_bool() {
                assert!(Instant::now() < deadline, "the closed dialog stayed open");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(())
    }
}
