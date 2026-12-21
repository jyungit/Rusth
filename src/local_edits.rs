use crate::{string_error, AppState};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusth_core::{
    sftp::{self, CancelFlag, FileDigest, SftpSession},
    CoreError, TransferProgress,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::{
    fs,
    sync::{Mutex, OnceCell},
};

type EditSlot = Arc<Mutex<Option<LocalEdit>>>;

pub struct LocalEdits {
    root: PathBuf,
    sessions: Mutex<HashMap<String, Arc<EditWorkspace>>>,
    workspaces: Mutex<HashMap<String, Arc<EditWorkspace>>>,
}

impl LocalEdits {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            sessions: Mutex::default(),
            workspaces: Mutex::default(),
        }
    }

    pub async fn register(
        &self,
        session_id: &str,
        connection_id: &str,
        host: &str,
        port: u16,
        username: &str,
        fingerprint: &str,
    ) {
        let identity = serde_json::json!([connection_id, host, port, username, fingerprint]);
        let key = URL_SAFE_NO_PAD.encode(Sha256::digest(identity.to_string()));
        let workspace = self
            .workspaces
            .lock()
            .await
            .entry(key.clone())
            .or_insert_with(|| {
                Arc::new(EditWorkspace {
                    root: self.root.join(key),
                    slots: OnceCell::new(),
                    opening: std::sync::Mutex::default(),
                })
            })
            .clone();
        self.sessions
            .lock()
            .await
            .insert(session_id.into(), workspace);
    }

    pub async fn unregister(&self, session_id: &str) {
        self.sessions.lock().await.remove(session_id);
    }

    async fn workspace(&self, session_id: &str) -> Result<Arc<EditWorkspace>, String> {
        self.sessions
            .lock()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| "会话不存在或已断开".into())
    }
}

struct EditWorkspace {
    root: PathBuf,
    slots: OnceCell<Mutex<HashMap<String, EditSlot>>>,
    // Paths whose copy `open_remote_locally` is still downloading or launching.
    // Such a download holds its slot the whole time, and `pending()` must not
    // read that as a local change that failed to load: there is no copy yet.
    opening: std::sync::Mutex<HashSet<String>>,
}

/// Releases the claim even when the open returns early.
struct OpeningClaim<'w> {
    workspace: &'w EditWorkspace,
    remote_path: String,
}

impl Drop for OpeningClaim<'_> {
    fn drop(&mut self) {
        self.workspace.opening().remove(&self.remote_path);
    }
}

impl EditWorkspace {
    /// A poisoned claim set only lost paths that were being opened, so the
    /// worst it can do is show one copy as 正在处理 instead of hiding it.
    fn opening(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.opening
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn claimed(&self, remote_path: &str) -> bool {
        self.opening().contains(remote_path)
    }

    fn claim_open(&self, remote_path: &str) -> OpeningClaim<'_> {
        self.opening().insert(remote_path.to_string());
        OpeningClaim {
            workspace: self,
            remote_path: remote_path.to_string(),
        }
    }

    async fn slots(&self) -> Result<&Mutex<HashMap<String, EditSlot>>, String> {
        self.slots
            .get_or_try_init(|| async {
                let mut slots = HashMap::new();
                let mut entries = match fs::read_dir(&self.root).await {
                    Ok(entries) => entries,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Ok(Mutex::new(slots))
                    }
                    Err(error) => return Err(local_error(error)),
                };
                while let Some(entry) = entries.next_entry().await.map_err(local_error)? {
                    if uuid::Uuid::try_parse(&entry.file_name().to_string_lossy()).is_err()
                        || !entry.file_type().await.map_err(local_error)?.is_dir()
                    {
                        continue;
                    }
                    let path = entry.path();
                    let Ok(bytes) = fs::read(path.join("edit.json")).await else {
                        continue;
                    };
                    let Ok(metadata) = serde_json::from_slice::<EditMetadata>(&bytes) else {
                        continue;
                    };
                    let name = remote_name(&metadata.remote_path);
                    if matches!(name, "" | "." | "..") || !metadata.remote_path.starts_with('/') {
                        continue;
                    }
                    let local_path = path.join("file").join(local_name(name));
                    let observed_stamp = FileStamp::read(&local_path).ok();
                    let edit = LocalEdit {
                        directory: path,
                        local_path,
                        checked_stamp: None,
                        observed_stamp,
                        dirty: false,
                        metadata,
                    };
                    slots.insert(
                        edit.metadata.remote_path.clone(),
                        Arc::new(Mutex::new(Some(edit))),
                    );
                }
                Ok(Mutex::new(slots))
            })
            .await
    }
}

#[derive(Serialize, Deserialize)]
struct EditMetadata {
    remote_path: String,
    target: String,
    baseline: FileDigest,
    /// What the server said about the file when this copy was last synced. A
    /// copy with no local edits is only worth opening as-is while this still
    /// matches. Records written before this field existed carry the default and
    /// simply get re-downloaded once.
    #[serde(default)]
    remote: RemoteStamp,
}

/// The parts of a remote stat this feature can compare. Unknown on either side
/// means "download again" — guessing here is what made a reopened file stale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteStamp {
    size: Option<u64>,
    mtime: Option<u32>,
}

fn copy_is_current(recorded: RemoteStamp, now: RemoteStamp) -> bool {
    now.size.is_some() && now.mtime.is_some() && now == recorded
}

/// A failed stat is `unknown`, which costs a re-download rather than a stale open.
async fn remote_stamp(sftp: &SftpSession, target: &str) -> RemoteStamp {
    match sftp.metadata(target).await {
        Ok(attributes) => RemoteStamp {
            size: attributes.size,
            mtime: attributes.mtime,
        },
        Err(_) => RemoteStamp::default(),
    }
}

impl EditMetadata {
    fn save(&self, directory: &Path) -> Result<(), String> {
        use std::io::Write;
        let mut staged = tempfile::NamedTempFile::new_in(directory).map_err(local_error)?;
        serde_json::to_writer(staged.as_file_mut(), self).map_err(|error| error.to_string())?;
        staged.as_file_mut().flush().map_err(local_error)?;
        staged.as_file().sync_all().map_err(local_error)?;
        staged
            .persist(directory.join("edit.json"))
            .map_err(|error| local_error(error.error))?;
        Ok(())
    }
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum LocalEditState {
    /// The copy is readable and has been compared with the remote version.
    Ready,
    /// The copy is being written or held by the local program, so it cannot be
    /// compared yet. The next check gets another chance.
    Checking,
    /// A command holds the copy: an upload, a discard, or a local program being
    /// launched. That command reports its own progress and errors.
    Busy,
    /// The copy is gone, or is not a file anymore.
    Unavailable,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(Clone, PartialEq, Eq)]
pub struct PendingLocalEdit {
    pub remote_path: String,
    pub name: String,
    pub state: LocalEditState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl FileStamp {
    fn read(path: &Path) -> std::io::Result<Self> {
        let metadata = std::fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Err(std::io::Error::other("本地副本已不是普通文件"));
        }
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified()?,
            created: metadata.created().ok(),
        })
    }
}

struct LocalEdit {
    directory: PathBuf,
    local_path: PathBuf,
    metadata: EditMetadata,
    checked_stamp: Option<FileStamp>,
    observed_stamp: Option<FileStamp>,
    dirty: bool,
}

impl LocalEdit {
    /// Re-reads the copy and compares it with the remote version. Never returns
    /// `Busy`: the caller holds the slot, so no other command has it.
    async fn check(&mut self) -> LocalEditState {
        let Ok(stamp) = FileStamp::read(&self.local_path) else {
            self.observed_stamp = None;
            return LocalEditState::Unavailable;
        };
        if Some(stamp) == self.checked_stamp {
            self.observed_stamp = Some(stamp);
            return LocalEditState::Ready;
        }
        // Editors can write in place or replace a file. Wait for two matching
        // observations of the path before reading the saved bytes.
        if self.observed_stamp.replace(stamp) != Some(stamp) {
            return LocalEditState::Checking;
        }
        // A local program may still hold the file, and an editor may replace it
        // mid-read. Both are worth another poll, not a lost-change warning.
        let Ok(file) = fs::File::open(&self.local_path).await else {
            return LocalEditState::Checking;
        };
        let Ok(digest) = sftp::file_digest(file).await else {
            return LocalEditState::Checking;
        };
        if FileStamp::read(&self.local_path).ok() != Some(stamp) {
            return LocalEditState::Checking;
        }
        self.checked_stamp = Some(stamp);
        self.dirty = digest != self.metadata.baseline;
        LocalEditState::Ready
    }

    async fn needs_refresh(&mut self, sftp: &SftpSession) -> bool {
        let mut state = self.check().await;
        if state == LocalEditState::Checking {
            // An editor that just saved may need a second stable observation.
            tokio::time::sleep(Duration::from_millis(250)).await;
            state = self.check().await;
        }
        match state {
            LocalEditState::Unavailable => true,
            LocalEditState::Ready if !self.dirty => {
                let now = remote_stamp(sftp, &self.metadata.target).await;
                !copy_is_current(self.metadata.remote, now)
            }
            // Never overwrite unsent changes or a copy still being written.
            _ => false,
        }
    }

    /// Downloads the server's current contents over a copy that has no local
    /// edits, so opening a file a second time shows what the file is now rather
    /// than what it was when it was first opened. The new bytes are staged
    /// first: an interrupted download leaves the old copy readable instead of
    /// opening half a file.
    async fn refresh(
        &mut self,
        sftp: &SftpSession,
        cancel: &CancelFlag,
        progress: impl FnMut(TransferProgress) + Send,
    ) -> rusth_core::Result<()> {
        fs::create_dir_all(self.directory.join("file"))
            .await
            .map_err(copy_error)?;
        let staged = self
            .local_path
            .with_file_name(format!(".rusth-refresh-{}", uuid::Uuid::new_v4()));
        let result = async {
            let (digest, stamp, remote) =
                download_copy(sftp, &self.metadata.target, &staged, cancel, progress).await?;
            fs::rename(&staged, &self.local_path)
                .await
                .map_err(copy_error)?;
            self.metadata.baseline = digest;
            self.metadata.remote = remote;
            self.metadata
                .save(&self.directory)
                .map_err(CoreError::Channel)?;
            self.checked_stamp = Some(stamp);
            self.observed_stamp = Some(stamp);
            self.dirty = false;
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = fs::remove_file(&staged).await;
        }
        result
    }
}

fn remote_name(remote_path: &str) -> &str {
    remote_path.rsplit('/').next().unwrap_or_default()
}

fn local_name(name: &str) -> String {
    #[cfg(windows)]
    {
        let name: String = name
            .chars()
            .map(|ch| {
                if ch < ' ' || r#"\/:*?"<>|"#.contains(ch) {
                    '_'
                } else {
                    ch
                }
            })
            .collect();
        let name = name.trim_end_matches(['.', ' ']);
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let device = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            matches!(
                stem.strip_prefix(prefix),
                Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
            )
        });
        if name.is_empty() || device {
            format!("_{name}")
        } else {
            name.to_owned()
        }
    }
    #[cfg(not(windows))]
    {
        name.to_owned()
    }
}

fn copy_error(error: std::io::Error) -> CoreError {
    CoreError::Channel(local_error(error))
}

fn check_open(cancel: &CancelFlag) -> rusth_core::Result<()> {
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err(CoreError::Cancelled);
    }
    Ok(())
}

// Only interrupt read-only work. Once a copy is renamed its metadata must
// be committed too, even if the user cancels before the program launches.
async fn read_for_open<T>(
    cancel: &CancelFlag,
    read: impl std::future::Future<Output = T>,
) -> rusth_core::Result<T> {
    tokio::select! {
        biased;
        _ = sftp::wait_for_cancel(cancel) => Err(CoreError::Cancelled),
        value = read => Ok(value),
    }
}

async fn download_copy(
    sftp: &SftpSession,
    target: &str,
    path: &Path,
    cancel: &CancelFlag,
    progress: impl FnMut(TransferProgress) + Send,
) -> rusth_core::Result<(FileDigest, FileStamp, RemoteStamp)> {
    let digest = sftp::download_with_digest(sftp, target, path, cancel, progress).await?;
    let stamp = FileStamp::read(path).map_err(copy_error)?;
    let remote = read_for_open(cancel, remote_stamp(sftp, target)).await?;
    check_open(cancel)?;
    Ok((digest, stamp, remote))
}

pub async fn open_remote_locally(
    edits: &LocalEdits,
    session_id: &str,
    sftp: &SftpSession,
    remote_path: String,
    cancel: &CancelFlag,
    progress: impl FnMut(TransferProgress) + Send,
    launch: impl AsyncFnOnce(PathBuf) -> rusth_core::Result<()>,
) -> rusth_core::Result<()> {
    check_open(cancel)?;
    let name = remote_name(&remote_path);
    if matches!(name, "" | "." | "..") || !remote_path.starts_with('/') {
        return Err(CoreError::Channel("请选择远程文件。".into()));
    }
    let workspace = edits
        .workspace(session_id)
        .await
        .map_err(CoreError::Channel)?;
    // Claimed before the slot is taken, so a poll that finds the slot locked
    // can tell an open in flight from an upload, and stays quiet about it.
    let _opening = workspace.claim_open(&remote_path);
    let slot = read_for_open(cancel, workspace.slots())
        .await?
        .map_err(CoreError::Channel)?
        .lock()
        .await
        .entry(remote_path.clone())
        .or_default()
        .clone();
    let mut edit = read_for_open(cancel, slot.lock()).await?;
    if let Some(existing) = edit.as_mut() {
        if read_for_open(cancel, existing.needs_refresh(sftp)).await? {
            existing.refresh(sftp, cancel, progress).await?;
        }
        check_open(cancel)?;
        return launch(existing.local_path.clone()).await;
    }

    let target = read_for_open(cancel, sftp.canonicalize(remote_path.as_str()))
        .await??
        .to_string();
    let attrs = read_for_open(cancel, sftp.metadata(target.as_str())).await??;
    if !attrs.file_type().is_file() {
        return Err(CoreError::Channel("请选择普通文件。".into()));
    }
    fs::create_dir_all(&workspace.root)
        .await
        .map_err(copy_error)?;
    let staged = tempfile::Builder::new()
        .prefix(".rusth-edit-")
        .tempdir_in(&workspace.root)
        .map_err(copy_error)?;
    fs::create_dir(staged.path().join("file"))
        .await
        .map_err(copy_error)?;
    let filename = local_name(name);
    let local_path = staged.path().join("file").join(&filename);
    let (baseline, stamp, remote) =
        download_copy(sftp, &target, &local_path, cancel, progress).await?;
    let metadata = EditMetadata {
        remote_path,
        target,
        baseline,
        remote,
    };
    metadata.save(staged.path()).map_err(CoreError::Channel)?;
    check_open(cancel)?;
    let directory = workspace.root.join(uuid::Uuid::new_v4().to_string());
    fs::rename(staged.path(), &directory)
        .await
        .map_err(copy_error)?;
    let local_path = directory.join("file").join(filename);
    *edit = Some(LocalEdit {
        directory,
        local_path: local_path.clone(),
        metadata,
        checked_stamp: Some(stamp),
        observed_stamp: Some(stamp),
        dirty: false,
    });
    check_open(cancel)?;
    launch(local_path).await
}

pub async fn list_local_edits(
    state: &AppState,
    session_id: String,
) -> Result<Vec<PendingLocalEdit>, String> {
    state
        .local_edits
        .workspace(&session_id)
        .await?
        .pending()
        .await
}

impl EditWorkspace {
    async fn pending(&self) -> Result<Vec<PendingLocalEdit>, String> {
        let slots: Vec<_> = self
            .slots()
            .await?
            .lock()
            .await
            .iter()
            .map(|(path, slot)| (path.clone(), slot.clone()))
            .collect();
        let mut pending = Vec::new();
        for (remote_path, slot) in slots {
            let mut slot = match slot.try_lock() {
                Ok(slot) => slot,
                // Someone holds this copy. While it is being opened there is no
                // local change to show at all, so the sidebar keeps saying
                // 打开中… instead of getting a false 无法读取 warning.
                Err(_) if self.claimed(&remote_path) => continue,
                // An upload or a discard is running; the row stays listed so it
                // cannot vanish mid-flight, but it is not a read failure.
                Err(_) => {
                    pending.push(PendingLocalEdit {
                        name: remote_name(&remote_path).into(),
                        remote_path,
                        state: LocalEditState::Busy,
                    });
                    continue;
                }
            };
            if let Some(edit) = slot.as_mut() {
                let state = edit.check().await;
                // Show copies awaiting an initial comparison or a second stable
                // observation so closing immediately after an editor save can warn.
                if edit.dirty || state != LocalEditState::Ready {
                    pending.push(PendingLocalEdit {
                        name: remote_name(&remote_path).into(),
                        remote_path,
                        state,
                    });
                }
            }
        }
        pending.sort_by(|left, right| left.remote_path.cmp(&right.remote_path));
        Ok(pending)
    }
}

async fn find_slot(
    state: &AppState,
    session_id: &str,
    remote_path: &str,
) -> Result<EditSlot, String> {
    let workspace = state.local_edits.workspace(session_id).await?;
    let slot = workspace
        .slots()
        .await?
        .lock()
        .await
        .get(remote_path)
        .cloned();
    slot.ok_or_else(|| "找不到这次打开的本地副本。".into())
}

pub async fn upload_local_edit(
    state: &AppState,
    session_id: String,
    remote_path: String,
) -> Result<(), String> {
    let slot = find_slot(state, &session_id, &remote_path).await?;
    let mut slot = slot.lock().await;
    let edit = slot.as_mut().ok_or("找不到这次打开的本地副本。")?;
    match edit.check().await {
        LocalEditState::Ready => {}
        LocalEditState::Unavailable => return Err("本地副本已丢失或不再是文件，无法上传。".into()),
        _ => return Err("本地副本仍在保存或被占用，请稍后重试。".into()),
    }
    if !edit.dirty {
        return Ok(());
    }
    let sftp = state
        .sessions
        .get(&session_id)
        .await
        .map_err(string_error)?
        .sftp;
    let snapshot = tempfile::NamedTempFile::new().map_err(local_error)?;
    let stamp = edit.checked_stamp;
    fs::copy(&edit.local_path, snapshot.path())
        .await
        .map_err(local_error)?;
    if FileStamp::read(&edit.local_path).ok() != stamp {
        return Err("本地副本仍在保存，请稍后重试。".into());
    }
    let digest = sftp::file_digest(fs::File::open(snapshot.path()).await.map_err(local_error)?)
        .await
        .map_err(local_error)?;
    sftp::replace_edited_file(
        &sftp,
        &remote_path,
        &edit.metadata.target,
        snapshot.path(),
        edit.metadata.baseline,
    )
    .await
    .map_err(string_error)?;
    // The editor may have saved another revision during the upload. Comparing
    // against the uploaded snapshot lets the next check surface that revision.
    edit.metadata.baseline = digest;
    // The server now holds exactly what was just uploaded, so reopening the
    // file can open this copy instead of downloading the same bytes again.
    let uploaded = remote_stamp(&sftp, &edit.metadata.target).await;
    edit.metadata.remote = uploaded;
    edit.dirty = false;
    edit.metadata
        .save(&edit.directory)
        .map_err(|error| format!("远程文件已更新，但无法保存本地恢复记录：{error}"))?;
    Ok(())
}

pub async fn discard_local_edit(
    state: &AppState,
    session_id: String,
    remote_path: String,
) -> Result<(), String> {
    let slot = find_slot(state, &session_id, &remote_path).await?;
    let mut slot = slot.lock().await;
    if let Some(edit) = slot.as_ref() {
        let discarded = edit
            .directory
            .with_file_name(format!(".discarded-{}", uuid::Uuid::new_v4()));
        match fs::rename(&edit.directory, &discarded).await {
            Ok(()) => {
                let _ = fs::remove_dir_all(discarded).await;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(local_error(error)),
        }
        *slot = None;
    }
    Ok(())
}

fn local_error(error: std::io::Error) -> String {
    format!("无法访问本地副本：{error}")
}

pub async fn launch(path: PathBuf, choose_application: bool) -> Result<(), String> {
    #[cfg(not(windows))]
    if choose_application {
        return Err("当前系统不支持选择打开方式。".into());
    }
    tokio::task::spawn_blocking(move || open_with_desktop(&path, choose_application))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(windows)]
fn open_with_desktop(path: &Path, choose_application: bool) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, HRESULT, PCWSTR};
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::Storage::FileSystem::GetBinaryTypeW;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::UI::Shell::{
        AssocIsDangerous, SHOpenWithDialog, ShellExecuteW, OAIF_EXEC, OPENASINFO,
        SE_ERR_ASSOCINCOMPLETE, SE_ERR_NOASSOC,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let file = PCWSTR(wide_path.as_ptr());
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            .ok()
            .map_err(|error| format!("无法启动本地程序：{error}"))?;
        let result = (|| {
            let requires_picker = choose_application
                || path.extension().is_none_or(|extension| {
                    let extension: Vec<u16> = [u16::from(b'.')]
                        .into_iter()
                        .chain(extension.encode_wide())
                        .chain([0])
                        .collect();
                    AssocIsDangerous(PCWSTR(extension.as_ptr())).as_bool()
                })
                || GetBinaryTypeW(file, &mut 0u32).is_ok();
            if !requires_picker {
                let code = ShellExecuteW(
                    None,
                    w!("open"),
                    file,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
                .0 as isize;
                if code > 32 {
                    return Ok(());
                }
                if code != SE_ERR_NOASSOC as isize && code != SE_ERR_ASSOCINCOMPLETE as isize {
                    return Err(format!("Windows 无法打开本地副本（错误 {code}）。"));
                }
            }
            let info = OPENASINFO {
                pcszFile: file,
                pcszClass: PCWSTR::null(),
                oaifInFlags: OAIF_EXEC,
            };
            match SHOpenWithDialog(None, &info) {
                Ok(()) => Ok(()),
                Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(()),
                Err(error) => Err(format!("无法选择打开方式：{error}")),
            }
        })();
        CoUninitialize();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_draft_survives_disconnect_and_restart_for_the_same_server() {
        let root = tempfile::tempdir().unwrap();
        let manager = LocalEdits::new(root.path().into());
        manager
            .register("old", "connection", "host", 22, "user", "fingerprint")
            .await;
        let first = manager.workspace("old").await.unwrap();
        let directory = first.root.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(directory.join("file")).await.unwrap();
        let metadata = EditMetadata {
            remote_path: "/report.txt".into(),
            target: "/report.txt".into(),
            baseline: sftp::file_digest(b"original".as_slice()).await.unwrap(),
            remote: RemoteStamp::default(),
        };
        metadata.save(&directory).unwrap();
        fs::write(directory.join("file/report.txt"), b"locally edited")
            .await
            .unwrap();

        manager.unregister("old").await;
        assert!(manager.workspace("old").await.is_err());
        manager
            .register("new", "connection", "host", 22, "user", "fingerprint")
            .await;
        assert!(Arc::ptr_eq(
            &first,
            &manager.workspace("new").await.unwrap()
        ));
        drop(first);
        drop(manager);

        let restarted = LocalEdits::new(root.path().into());
        restarted
            .register(
                "after-restart",
                "connection",
                "host",
                22,
                "user",
                "fingerprint",
            )
            .await;
        let restored = restarted
            .workspace("after-restart")
            .await
            .unwrap()
            .pending()
            .await
            .unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].remote_path, "/report.txt");
        assert_eq!(restored[0].state, LocalEditState::Ready);

        for (session, user, fingerprint) in [
            ("other-user", "another", "fingerprint"),
            ("other-key", "user", "new-key"),
        ] {
            restarted
                .register(session, "connection", "host", 22, user, fingerprint)
                .await;
            assert!(restarted
                .workspace(session)
                .await
                .unwrap()
                .pending()
                .await
                .unwrap()
                .is_empty());
        }
    }

    #[tokio::test]
    async fn checks_content_after_an_editor_replaces_the_local_file() {
        let directory = tempfile::tempdir().unwrap();
        let local_path = directory.path().join("photo.bin");
        let replacement = directory.path().join("replacement");
        let original = [0, 127, 255];
        fs::write(&local_path, original).await.unwrap();
        let baseline = sftp::file_digest(original.as_slice()).await.unwrap();
        let stamp = FileStamp::read(&local_path).unwrap();
        let mut edit = LocalEdit {
            directory: directory.path().into(),
            local_path,
            metadata: EditMetadata {
                remote_path: "/photo.bin".into(),
                target: "/photo.bin".into(),
                baseline,
                remote: RemoteStamp::default(),
            },
            checked_stamp: Some(stamp),
            observed_stamp: Some(stamp),
            dirty: false,
        };

        fs::write(&replacement, [0, 127, 255, 66]).await.unwrap();
        fs::rename(&replacement, &edit.local_path).await.unwrap();
        assert_eq!(edit.check().await, LocalEditState::Checking);
        assert_eq!(edit.check().await, LocalEditState::Ready);
        assert!(edit.dirty);

        fs::write(&replacement, original).await.unwrap();
        fs::rename(&replacement, &edit.local_path).await.unwrap();
        assert_eq!(edit.check().await, LocalEditState::Checking);
        assert_eq!(edit.check().await, LocalEditState::Ready);
        assert!(!edit.dirty);
    }

    /// Opening a remote file holds its slot from the first SFTP read until the
    /// local program is up — the 打开方式 picker can sit open for a while —
    /// while the sidebar polls for local changes every second.
    #[tokio::test]
    async fn an_open_in_flight_is_not_reported_as_a_local_change() {
        let root = tempfile::tempdir().unwrap();
        let manager = LocalEdits::new(root.path().into());
        manager
            .register("session", "connection", "host", 22, "user", "fingerprint")
            .await;
        let workspace = manager.workspace("session").await.unwrap();
        let slot = {
            let slots = &mut *workspace.slots().await.unwrap().lock().await;
            slots.entry("/report.txt".to_string()).or_default().clone()
        };

        let download = slot.lock().await;
        let _opening = workspace.claim_open("/report.txt");
        assert!(workspace.pending().await.unwrap().is_empty());

        // An upload holds a slot the same way but is not an open, so it stays
        // listed — as 正在处理, not as a copy that cannot be read.
        drop(_opening);
        let pending = workspace.pending().await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].remote_path, "/report.txt");
        assert_eq!(pending[0].state, LocalEditState::Busy);

        drop(download);
        assert!(workspace.pending().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_missing_copy_is_reported_as_unavailable() {
        let root = tempfile::tempdir().unwrap();
        let manager = LocalEdits::new(root.path().into());
        manager
            .register("session", "connection", "host", 22, "user", "fingerprint")
            .await;
        let workspace = manager.workspace("session").await.unwrap();
        let directory = workspace.root.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(directory.join("file")).await.unwrap();
        EditMetadata {
            remote_path: "/report.txt".into(),
            target: "/report.txt".into(),
            baseline: sftp::file_digest(b"original".as_slice()).await.unwrap(),
            remote: RemoteStamp::default(),
        }
        .save(&directory)
        .unwrap();

        let pending = workspace.pending().await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].state, LocalEditState::Unavailable);
    }

    /// A clean copy is only opened as-is while the server still reports the size
    /// and modification time it had when the copy was downloaded. Anything the
    /// server does not state counts as changed, which re-downloads instead of
    /// reopening a file the server has already moved on from.
    #[test]
    fn only_an_exactly_matching_remote_stat_keeps_a_clean_copy() {
        let synced = RemoteStamp {
            size: Some(9),
            mtime: Some(1_700_000_000),
        };
        assert!(copy_is_current(synced, synced));
        assert!(!copy_is_current(
            synced,
            RemoteStamp {
                size: Some(10),
                mtime: Some(1_700_000_000),
            }
        ));
        assert!(!copy_is_current(
            synced,
            RemoteStamp {
                size: Some(9),
                mtime: Some(1_700_000_001),
            }
        ));
        // A server that reports no mtime, and a record written before the field
        // existed, both reopen from the server.
        assert!(!copy_is_current(
            synced,
            RemoteStamp {
                size: Some(9),
                mtime: None,
            }
        ));
        assert!(!copy_is_current(RemoteStamp::default(), synced));
    }

    #[test]
    fn a_record_without_a_remote_stamp_still_loads_and_redownloads() {
        let written_before_this_field: EditMetadata = serde_json::from_value(serde_json::json!({
            "remote_path": "/report.txt",
            "target": "/report.txt",
            "baseline": vec![0u8; 32],
        }))
        .unwrap();
        assert_eq!(written_before_this_field.remote, RemoteStamp::default());
        assert!(!copy_is_current(
            written_before_this_field.remote,
            RemoteStamp {
                size: Some(9),
                mtime: Some(1_700_000_000),
            }
        ));

        let saved = EditMetadata {
            remote_path: "/report.txt".into(),
            target: "/report.txt".into(),
            baseline: [7; 32],
            remote: RemoteStamp {
                size: Some(9),
                mtime: Some(1_700_000_000),
            },
        };
        let directory = tempfile::tempdir().unwrap();
        saved.save(directory.path()).unwrap();
        let reloaded: EditMetadata =
            serde_json::from_slice(&std::fs::read(directory.path().join("edit.json")).unwrap())
                .unwrap();
        assert_eq!(reloaded.remote, saved.remote);
        assert!(copy_is_current(reloaded.remote, saved.remote));
    }
}

#[cfg(not(windows))]
fn open_with_desktop(path: &Path, _choose_application: bool) -> Result<(), String> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let status = std::process::Command::new(opener)
        .arg(path)
        .status()
        .map_err(|error| format!("无法启动本地程序：{error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("系统无法打开本地副本（{status}）。"))
    }
}
