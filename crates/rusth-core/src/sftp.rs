use crate::model::*;
use russh_sftp::protocol::{FileAttributes, FileType, OpenFlags};

/// The session type every SFTP helper takes. Re-exported so the desktop crate
/// can name it on every platform, not only where it is a direct dependency.
pub use russh_sftp::client::SftpSession;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A transfer looks at this flag between chunks; the 取消 button raises it.
/// Sharing one flag across a batch lets a single click stop the whole batch.
pub type CancelFlag = Arc<AtomicBool>;

/// A flag nobody has raised yet.
pub fn new_cancel_flag() -> CancelFlag {
    Arc::new(AtomicBool::new(false))
}

fn cancel_requested(cancel: &CancelFlag) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// Also notice cancellation while a read is waiting on a slow server.
pub async fn wait_for_cancel(cancel: &CancelFlag) {
    while !cancel_requested(cancel) {
        tokio::time::sleep(Duration::from_millis(75)).await;
    }
}

fn timestamp(time: std::time::SystemTime) -> String {
    format!(
        "unix:{}",
        time.duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    )
}

fn remote_kind(kind: FileType) -> RemoteEntryKind {
    match kind {
        FileType::Dir => RemoteEntryKind::Directory,
        FileType::File => RemoteEntryKind::File,
        FileType::Symlink => RemoteEntryKind::Symlink,
        FileType::Other => RemoteEntryKind::Other,
    }
}

pub async fn list_remote(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> Result<Vec<RemoteEntry>> {
    list_remote_cancellable(sftp, path, &new_cancel_flag()).await
}

pub async fn list_remote_cancellable(
    sftp: &SftpSession,
    path: &str,
    cancel: &CancelFlag,
) -> Result<Vec<RemoteEntry>> {
    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    // read_dir owns the server handle until it sends CLOSE. Never drop it mid-read.
    let mut entries = Vec::new();
    for entry in sftp.read_dir(path).await? {
        if cancel_requested(cancel) {
            return Err(CoreError::Cancelled);
        }
        let metadata = entry.metadata();
        let file_type = entry.file_type();
        entries.push(RemoteEntry {
            name: entry.file_name().to_string(),
            path: entry.path().to_string(),
            kind: remote_kind(file_type),
            is_symlink: file_type.is_symlink(),
            size: metadata.len(),
            modified_at: metadata.modified().ok().map(timestamp),
            permissions: metadata.permissions().to_string(),
        });
    }
    resolve_links(sftp, &mut entries, cancel).await;
    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    entries.sort_by(|left, right| {
        right
            .kind
            .eq(&RemoteEntryKind::Directory)
            .cmp(&left.kind.eq(&RemoteEntryKind::Directory))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok(entries)
}

/// `readdir` reports the link itself, so a link to a folder would show up as a
/// file that cannot be entered. Explorer shows a link as its target, so follow
/// every link; a broken link stays in the listing as a link. This costs one
/// extra request per link, and links are rare in a single directory.
async fn resolve_links(
    sftp: &russh_sftp::client::SftpSession,
    entries: &mut [RemoteEntry],
    cancel: &CancelFlag,
) {
    for entry in entries
        .iter_mut()
        .filter(|entry| entry.kind == RemoteEntryKind::Symlink)
    {
        if cancel_requested(cancel) {
            break;
        }
        // A broken link keeps its own kind so it stays visible in the listing.
        let Ok(target) = sftp.metadata(&entry.path).await else {
            continue;
        };
        entry.kind = remote_kind(target.file_type());
        entry.size = target.len();
        entry.modified_at = target.modified().ok().map(timestamp);
        entry.permissions = target.permissions().to_string();
    }
}

const PERMISSION_BITS: u32 = 0o7777;

pub async fn remote_properties(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> Result<RemoteProperties> {
    let attrs = sftp.symlink_metadata(path).await?;
    let file_type = attrs.file_type();
    let link_target = if file_type.is_symlink() {
        sftp.read_link(path)
            .await
            .ok()
            .map(|target| target.to_string())
    } else {
        None
    };
    Ok(RemoteProperties {
        kind: remote_kind(file_type),
        size: attrs.size,
        modified_at: attrs.modified().ok().map(timestamp),
        accessed_at: attrs.accessed().ok().map(timestamp),
        permissions: attrs.permissions.map(|_| attrs.permissions().to_string()),
        mode: attrs.permissions.map(|mode| mode & PERMISSION_BITS),
        owner: attrs.user.filter(|name| !name.is_empty()),
        uid: attrs.uid,
        group: attrs.group.filter(|name| !name.is_empty()),
        gid: attrs.gid,
        link_target,
    })
}

pub async fn set_remote_permissions(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
    mode: u32,
    expected_mode: u32,
) -> Result<()> {
    if mode > PERMISSION_BITS || expected_mode > PERMISSION_BITS {
        return Err(CoreError::Channel("请输入有效的八进制权限。".into()));
    }
    let attrs = sftp.symlink_metadata(path).await?;
    if attrs.file_type().is_symlink() {
        return Err(CoreError::Channel("请在符号链接的目标上编辑权限。".into()));
    }
    let current = attrs
        .permissions
        .ok_or_else(|| CoreError::Channel("服务器未提供该项目的权限。".into()))?
        & PERMISSION_BITS;
    if current != expected_mode {
        return Err(CoreError::Channel(
            "远程权限已改变，请重新读取后再保存。".into(),
        ));
    }
    sftp.set_metadata(
        path,
        FileAttributes {
            permissions: Some(mode),
            ..Default::default()
        },
    )
    .await?;
    Ok(())
}

/// Upload one file, checking `cancel` at every 64 KiB boundary. A cancelled
/// transfer closes its handle and removes the half-written remote file, so an
/// interrupted batch never leaves a file that looks uploaded.
pub async fn upload(
    sftp: &russh_sftp::client::SftpSession,
    local_path: &Path,
    remote_path: &str,
    overwrite: bool,
    cancel: &CancelFlag,
    progress: impl Fn(TransferProgress) + Send + Sync + 'static,
) -> Result<()> {
    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    let original = if sftp.try_exists(remote_path).await? {
        if !overwrite {
            return Err(CoreError::Channel("远程文件已存在".into()));
        }
        let attrs = sftp.symlink_metadata(remote_path).await?;
        if attrs.file_type() != FileType::File {
            return Err(CoreError::Channel("只能覆盖普通文件".into()));
        }
        Some(attrs)
    } else {
        None
    };
    let total = tokio::fs::metadata(local_path).await?.len();
    let transfer_id = uuid::Uuid::new_v4().to_string();
    let mut source = tokio::fs::File::open(local_path).await?;
    // Overwriting in place would destroy the original even on cancellation.
    let staged = original.as_ref().map(|_| {
        remote_join(
            &remote_parent(remote_path),
            &format!(".rusth-upload-{transfer_id}"),
        )
    });
    let output = staged.as_deref().unwrap_or(remote_path);
    let mut destination = sftp
        .open_with_flags_and_attributes(
            output,
            OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
            FileAttributes {
                permissions: original.as_ref().map(|_| 0o600),
                ..Default::default()
            },
        )
        .await?;
    let copy = async {
        let mut transferred = 0;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            if cancel_requested(cancel) {
                return Err(CoreError::Cancelled);
            }
            let count = source.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            destination.write_all(&buffer[..count]).await?;
            transferred += count as u64;
            progress(TransferProgress {
                transfer_id: transfer_id.clone(),
                kind: TransferKind::Upload,
                file_name: local_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                transferred,
                total,
            });
        }
        destination.flush().await?;
        Ok::<_, CoreError>(())
    }
    .await;
    let closed = destination.close().await;
    let result = async {
        copy?;
        closed?;
        if cancel_requested(cancel) {
            return Err(CoreError::Cancelled);
        }
        if let Some(attrs) = original {
            publish_upload(sftp, output, remote_path, remote_path, &attrs, cancel).await?;
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = sftp.remove_file(output).await;
    }
    result
}

#[derive(Default)]
struct UploadPlan {
    entries: Vec<UploadPlanEntry>,
    skipped: usize,
}

struct UploadPlanEntry {
    local_path: PathBuf,
    remote_path: String,
    display_name: String,
    directory: bool,
    size: u64,
    overwrite: bool,
}

async fn collect_upload_plan(
    local_path: &Path,
    remote_path: String,
    display_name: String,
    overwrite: bool,
    cancel: &CancelFlag,
    plan: &mut UploadPlan,
) -> Result<()> {
    // The user picked this path, so a path that cannot be described at all is
    // worth reporting.
    let metadata = tokio::fs::symlink_metadata(local_path).await?;
    collect_upload_entry(
        local_path,
        metadata,
        remote_path,
        display_name,
        overwrite,
        cancel,
        plan,
    )
    .await
}

/// Windows can list a verbatim file named "nul" but a normal path resolves
/// to the DOS device. Only skip that specific failure, and report the count.
async fn collect_upload_child(
    local_path: &Path,
    remote_path: String,
    display_name: String,
    overwrite: bool,
    cancel: &CancelFlag,
    plan: &mut UploadPlan,
) -> Result<()> {
    let metadata = match tokio::fs::symlink_metadata(local_path).await {
        Ok(metadata) => metadata,
        #[cfg(windows)]
        Err(error)
            if error.raw_os_error()
                == Some(windows_sys::Win32::Foundation::ERROR_INVALID_FUNCTION as i32)
                && local_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(windows_device_name) =>
        {
            plan.skipped += 1;
            return Ok(());
        }
        Err(error) => {
            return Err(CoreError::Channel(format!(
                "无法读取本地文件信息 {}：{error}",
                local_path.display()
            )))
        }
    };
    Box::pin(collect_upload_entry(
        local_path,
        metadata,
        remote_path,
        display_name,
        overwrite,
        cancel,
        plan,
    ))
    .await
}

async fn collect_upload_entry(
    local_path: &Path,
    metadata: std::fs::Metadata,
    remote_path: String,
    display_name: String,
    overwrite: bool,
    cancel: &CancelFlag,
    plan: &mut UploadPlan,
) -> Result<()> {
    // Listing a big folder takes long enough to be worth stopping here: a
    // cancel should not have to wait for the whole tree to be walked.
    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(&metadata) & 0x400 != 0 {
        return Err(CoreError::Channel("不能递归上传重解析点".into()));
    }
    if metadata.is_dir() {
        plan.entries.push(UploadPlanEntry {
            local_path: local_path.to_path_buf(),
            remote_path: remote_path.clone(),
            display_name: display_name.clone(),
            directory: true,
            size: 0,
            overwrite,
        });
        let mut children = Vec::new();
        let mut reader = tokio::fs::read_dir(local_path).await?;
        while let Some(entry) = reader.next_entry().await? {
            children.push(entry.path());
        }
        children.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
        for child in children {
            let name = child
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            Box::pin(collect_upload_child(
                &child,
                remote_join(&remote_path, &name),
                format!("{display_name}/{name}"),
                overwrite,
                cancel,
                plan,
            ))
            .await?;
        }
    } else if metadata.is_file() {
        plan.entries.push(UploadPlanEntry {
            local_path: local_path.to_path_buf(),
            remote_path,
            display_name,
            directory: false,
            size: metadata.len(),
            overwrite,
        });
    } else {
        return Err(CoreError::Channel(format!(
            "不支持上传符号链接或特殊文件：{}",
            local_path.display()
        )));
    }
    Ok(())
}

async fn ensure_remote_directory(sftp: &russh_sftp::client::SftpSession, path: &str) -> Result<()> {
    if path.is_empty() || path == "/" || sftp.try_exists(path).await? {
        return Ok(());
    }
    let parent = remote_parent(path);
    if parent != path {
        Box::pin(ensure_remote_directory(sftp, &parent)).await?;
    }
    match sftp.create_dir(path).await {
        Ok(()) => Ok(()),
        Err(error) => {
            if sftp.try_exists(path).await? {
                Ok(())
            } else {
                Err(error.into())
            }
        }
    }
}

/// Upload everything the user dropped, creating the directories the plan needs.
/// A cancel between files is a clean stop, not a failure: the batch comes back
/// `cancelled` with the files that already crossed.
pub async fn upload_batch(
    sftp: &russh_sftp::client::SftpSession,
    items: &[UploadItem],
    cancel: &CancelFlag,
    emit_progress: impl Fn(UploadBatchProgress) + Send + Sync + 'static,
) -> Result<UploadBatchResult> {
    // What a stopped batch reports back.
    let stopped = |files: usize, bytes: u64, skipped: usize| UploadBatchResult {
        file_count: files,
        total_bytes: bytes,
        skipped,
        cancelled: true,
    };
    let mut plan = UploadPlan::default();
    for item in items {
        let local_path = PathBuf::from(&item.local_path);
        let display_name = local_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if let Err(error) = collect_upload_plan(
            &local_path,
            item.remote_path.clone(),
            display_name,
            item.overwrite,
            cancel,
            &mut plan,
        )
        .await
        {
            // A cancel raised while a big folder was still being walked is a
            // clean stop as well: nothing has crossed yet.
            if matches!(error, CoreError::Cancelled) {
                return Ok(stopped(0, 0, plan.skipped));
            }
            return Err(error);
        }
    }

    let UploadPlan {
        entries: plan,
        skipped,
    } = plan;
    let planned_files = plan.iter().filter(|entry| !entry.directory).count();
    let planned_bytes = plan.iter().map(|e| e.size).sum();
    let emit_progress = Arc::new(emit_progress);
    let mut file_index = 0;
    // What actually landed, rather than what the plan intended.
    let mut uploaded_files = 0;
    let mut uploaded_bytes = 0;

    for entry in plan {
        if cancel_requested(cancel) {
            return Ok(stopped(uploaded_files, uploaded_bytes, skipped));
        }
        if entry.directory {
            ensure_remote_directory(sftp, &entry.remote_path).await?;
            continue;
        }
        file_index += 1;
        let display_name = entry.display_name.clone();
        let current_index = file_index;
        let current_count = planned_files;
        let emit_progress = emit_progress.clone();
        let size = entry.size;
        match upload(
            sftp,
            &entry.local_path,
            &entry.remote_path,
            entry.overwrite,
            cancel,
            move |progress| {
                emit_progress(UploadBatchProgress {
                    file_name: display_name.clone(),
                    file_index: current_index,
                    file_count: current_count,
                    transferred: uploaded_bytes + progress.transferred,
                    total: planned_bytes,
                });
            },
        )
        .await
        {
            Ok(()) => {
                uploaded_files += 1;
                uploaded_bytes += size;
            }
            Err(CoreError::Cancelled) => {
                return Ok(stopped(uploaded_files, uploaded_bytes, skipped))
            }
            Err(error) => return Err(error),
        }
    }

    Ok(UploadBatchResult {
        file_count: uploaded_files,
        total_bytes: uploaded_bytes,
        skipped,
        cancelled: false,
    })
}

fn windows_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub fn validate_download_name(name: &str) -> std::result::Result<(), String> {
    if windows_device_name(name)
        || name.is_empty()
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| c < ' ' || r#"\/:*?"<>|"#.contains(c))
    {
        return Err(format!("Windows 无法创建名称「{name}」"));
    }
    Ok(())
}

const LOCAL_DOWNLOAD_CONFLICT: &str = "本地文件已存在";

async fn check_download_target(local_path: &Path, directory: bool, overwrite: bool) -> Result<()> {
    match tokio::fs::symlink_metadata(local_path).await {
        Ok(metadata) if directory && metadata.is_dir() => Ok(()),
        Ok(metadata) if !directory && metadata.is_file() => {
            if overwrite {
                Ok(())
            } else {
                Err(CoreError::Channel(LOCAL_DOWNLOAD_CONFLICT.into()))
            }
        }
        Ok(_) => Err(CoreError::Channel(format!(
            "下载目标的类型与远程项目不符：{}",
            local_path.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub async fn download(
    sftp: &russh_sftp::client::SftpSession,
    remote_path: &str,
    local_path: &Path,
    overwrite: bool,
    progress: impl Fn(TransferProgress) + Send + Sync + 'static,
) -> Result<()> {
    download_cancellable(
        sftp,
        remote_path,
        local_path,
        overwrite,
        &new_cancel_flag(),
        progress,
    )
    .await
}

pub async fn download_cancellable(
    sftp: &SftpSession,
    remote_path: &str,
    local_path: &Path,
    overwrite: bool,
    cancel: &CancelFlag,
    progress: impl Fn(TransferProgress) + Send + Sync + 'static,
) -> Result<()> {
    download_inner(sftp, remote_path, local_path, overwrite, cancel, |p, _| {
        progress(p)
    })
    .await
}

/// Record the original contents for local editing without a second full read.
pub async fn download_with_digest(
    sftp: &SftpSession,
    remote_path: &str,
    local_path: &Path,
    cancel: &CancelFlag,
    mut progress: impl FnMut(TransferProgress) + Send,
) -> Result<FileDigest> {
    let mut digest = Sha256::new();
    download_inner(sftp, remote_path, local_path, false, cancel, |p, bytes| {
        digest.update(bytes);
        progress(p);
    })
    .await?;
    Ok(digest.finalize().into())
}

async fn download_inner(
    sftp: &SftpSession,
    remote_path: &str,
    local_path: &Path,
    overwrite: bool,
    cancel: &CancelFlag,
    mut progress: impl FnMut(TransferProgress, &[u8]) + Send,
) -> Result<()> {
    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    check_download_target(local_path, false, overwrite).await?;
    let cancelled = wait_for_cancel(cancel);
    tokio::pin!(cancelled);
    let expected_size = tokio::select! {
        attrs = sftp.metadata(remote_path) => attrs?.size,
        _ = &mut cancelled => return Err(CoreError::Cancelled),
    };
    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    let mut source = sftp.open(remote_path).await?;
    let transfer_id = uuid::Uuid::new_v4().to_string();
    let file_name = remote_path.rsplit('/').next().unwrap_or_default();
    let parent = local_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let (file, staged) = tempfile::Builder::new()
        .prefix(".rusth-download-")
        .tempfile_in(parent)?
        .into_parts();
    let mut destination = tokio::fs::File::from_std(file);
    let mut transferred = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        if cancel_requested(cancel) {
            return Err(CoreError::Cancelled);
        }
        // The file owns the handle and sends CLOSE on drop, even during a read.
        let count = tokio::select! {
            result = source.read(&mut buffer) => result?,
            _ = &mut cancelled => return Err(CoreError::Cancelled),
        };
        if count == 0 {
            break;
        }
        destination.write_all(&buffer[..count]).await?;
        transferred += count as u64;
        progress(
            TransferProgress {
                transfer_id: transfer_id.clone(),
                kind: TransferKind::Download,
                file_name: file_name.to_owned(),
                transferred,
                total: expected_size.unwrap_or(0),
            },
            &buffer[..count],
        );
    }
    if expected_size.is_some_and(|size| transferred != size) {
        return Err(CoreError::Channel(
            "下载期间远程文件的大小发生变化，请重试。".into(),
        ));
    }
    destination.flush().await?;
    destination.sync_all().await?;
    drop(destination);
    source.close().await?;

    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    // Publish only after both sides finish. The temporary path also cleans up
    // when an operation returns early or its future is dropped.
    if overwrite {
        staged.persist(local_path).map_err(|error| error.error)?;
    } else {
        staged.persist_noclobber(local_path).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                CoreError::Channel(LOCAL_DOWNLOAD_CONFLICT.into())
            } else {
                error.error.into()
            }
        })?;
    }
    Ok(())
}

pub type FileDigest = [u8; 32];

pub async fn file_digest(
    mut reader: impl tokio::io::AsyncRead + Unpin,
) -> std::io::Result<FileDigest> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer).await?;
        if count == 0 {
            return Ok(digest.finalize().into());
        }
        digest.update(&buffer[..count]);
    }
}

/// Publish a local edit only after its complete contents are staged. Keep the
/// original file available if uploading, validation, or replacement fails.
pub async fn replace_edited_file(
    sftp: &russh_sftp::client::SftpSession,
    opened_path: &str,
    target: &str,
    snapshot: &Path,
    baseline: FileDigest,
) -> Result<()> {
    use russh_sftp::protocol::FileAttributes;

    let conflict = || CoreError::Channel("远程文件已被更改、移动或删除。本地副本已保留。".into());
    let mut source = tokio::fs::File::open(snapshot).await?;
    let (parent, _) = target.rsplit_once('/').ok_or_else(conflict)?;
    let staged = format!("{parent}/.rusth-edit-{}", uuid::Uuid::new_v4());
    let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
    let mut output = sftp
        .open_with_flags_and_attributes(
            staged.as_str(),
            flags,
            FileAttributes {
                permissions: Some(0o600),
                ..Default::default()
            },
        )
        .await?;

    let result = async {
        let copied = tokio::io::copy(&mut source, &mut output).await;
        let closed = output.close().await;
        copied?;
        closed?;

        if !sftp.try_exists(opened_path).await? || sftp.canonicalize(opened_path).await? != target {
            return Err(conflict());
        }
        let original = sftp.symlink_metadata(target).await?;
        if original.file_type() != FileType::File {
            return Err(conflict());
        }
        let mut current = sftp.open(target).await?;
        let digest = file_digest(&mut current).await;
        let closed = current.close().await;
        if digest? != baseline {
            return Err(conflict());
        }
        closed?;

        publish_upload(
            sftp,
            &staged,
            opened_path,
            target,
            &original,
            &new_cancel_flag(),
        )
        .await?;
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = sftp.remove_file(staged.as_str()).await;
    }
    result
}

async fn publish_upload(
    sftp: &SftpSession,
    staged: &str,
    opened_path: &str,
    target: &str,
    original: &FileAttributes,
    cancel: &CancelFlag,
) -> Result<()> {
    let staged_metadata = sftp.metadata(staged).await?;
    let preserve_owner = original.uid.is_some()
        && original.gid.is_some()
        && (original.uid != staged_metadata.uid || original.gid != staged_metadata.gid);
    let attrs = FileAttributes {
        permissions: original.permissions.map(|mode| mode & 0o7777),
        uid: original.uid.filter(|_| preserve_owner),
        gid: original.gid.filter(|_| preserve_owner),
        ..Default::default()
    };
    if let Err(error) = sftp.set_metadata(staged, attrs).await {
        if preserve_owner {
            return Err(CoreError::Channel(format!(
                "无法保留远程文件的所有者、组或权限，未覆盖 {target}，请检查权限或另存为新文件：{error}"
            )));
        }
        return Err(error.into());
    }

    let latest = sftp.symlink_metadata(target).await?;
    if latest.file_type() != FileType::File
        || latest.mtime != original.mtime
        || latest.size != original.size
        || latest.permissions != original.permissions
        || latest.uid != original.uid
        || latest.gid != original.gid
        || (opened_path != target && sftp.canonicalize(opened_path).await? != target)
    {
        return Err(CoreError::Channel("远程文件已更改，请刷新后重试".into()));
    }

    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    if !sftp.posix_rename(staged, target).await? {
        sftp.rename(staged, target).await.map_err(|error| {
            CoreError::Channel(format!("服务器无法替换远程文件，本地副本已保留：{error}"))
        })?;
    }
    Ok(())
}

#[derive(Default)]
struct DownloadPlan {
    entries: Vec<DownloadPlanEntry>,
    ancestors: Vec<String>,
}

struct DownloadPlanEntry {
    remote_path: String,
    local_path: PathBuf,
    display_name: String,
    directory: bool,
    size: u64,
    overwrite: bool,
}

/// Check only the current branch: two sibling aliases may point at the same
/// directory. Bound the walk even if the server doesn't resolve links in REALPATH.
pub async fn download_directory_target(
    sftp: &SftpSession,
    path: &str,
    ancestors: &[String],
) -> Result<String> {
    const MAX_DEPTH: usize = 128;
    if ancestors.len() >= MAX_DEPTH {
        return Err(CoreError::Channel(format!(
            "目录层级超过 {MAX_DEPTH} 层，已停止下载：{path}"
        )));
    }
    let target = sftp
        .canonicalize(path)
        .await
        .map_err(|e| CoreError::Channel(format!("无法解析远程目录 {path}：{e}")))?;
    if ancestors.contains(&target) {
        return Err(CoreError::Channel(format!(
            "检测到目录循环，已停止下载：{path}"
        )));
    }
    Ok(target)
}

async fn collect_download_plan(
    sftp: &russh_sftp::client::SftpSession,
    remote_path: String,
    local_path: PathBuf,
    display_name: String,
    overwrite: bool,
    cancel: &CancelFlag,
    plan: &mut DownloadPlan,
) -> Result<()> {
    if cancel_requested(cancel) {
        return Err(CoreError::Cancelled);
    }
    let metadata = sftp.metadata(&remote_path).await?;
    match metadata.file_type() {
        FileType::Dir => {
            let target = download_directory_target(sftp, &remote_path, &plan.ancestors).await?;
            plan.ancestors.push(target);
            plan.entries.push(DownloadPlanEntry {
                remote_path: remote_path.clone(),
                local_path: local_path.clone(),
                display_name: display_name.clone(),
                directory: true,
                size: 0,
                overwrite,
            });
            let mut children = Vec::new();
            for entry in sftp.read_dir(&remote_path).await? {
                children.push(entry.file_name());
            }
            children.sort_by_key(|left| left.to_lowercase());
            for name in children {
                #[cfg(windows)]
                validate_download_name(&name).map_err(CoreError::Channel)?;
                Box::pin(collect_download_plan(
                    sftp,
                    remote_join(&remote_path, &name),
                    local_path.join(&name),
                    format!("{display_name}/{name}"),
                    overwrite,
                    cancel,
                    plan,
                ))
                .await?;
            }
            plan.ancestors.pop();
        }
        FileType::File => plan.entries.push(DownloadPlanEntry {
            remote_path,
            local_path,
            display_name,
            directory: false,
            size: metadata.len(),
            overwrite,
        }),
        _ => {
            return Err(CoreError::Channel(format!(
                "不支持下载符号链接或特殊文件：{remote_path}"
            )))
        }
    }
    Ok(())
}

pub async fn download_batch(
    sftp: &russh_sftp::client::SftpSession,
    items: &[DownloadItem],
    emit_progress: impl Fn(DownloadBatchProgress) + Send + Sync + 'static,
) -> Result<DownloadBatchResult> {
    download_batch_cancellable(sftp, items, &new_cancel_flag(), emit_progress).await
}

pub async fn download_batch_cancellable(
    sftp: &SftpSession,
    items: &[DownloadItem],
    cancel: &CancelFlag,
    emit_progress: impl Fn(DownloadBatchProgress) + Send + Sync + 'static,
) -> Result<DownloadBatchResult> {
    let result = download_batch_with_summary(sftp, items, cancel, emit_progress).await?;
    if result.cancelled {
        return Err(CoreError::Cancelled);
    }
    Ok(result)
}

/// Return partial counts for the task history. The cancellable API above keeps
/// returning CoreError::Cancelled for callers expecting all-or-error behavior.
pub async fn download_batch_with_summary(
    sftp: &SftpSession,
    items: &[DownloadItem],
    cancel: &CancelFlag,
    emit_progress: impl Fn(DownloadBatchProgress) + Send + Sync + 'static,
) -> Result<DownloadBatchResult> {
    let mut completed = DownloadBatchResult {
        file_count: 0,
        total_bytes: 0,
        cancelled: false,
    };
    match run_download_batch(sftp, items, cancel, emit_progress, &mut completed).await {
        Ok(()) => (),
        Err(CoreError::Cancelled) => completed.cancelled = true,
        Err(error) => return Err(error),
    }
    Ok(completed)
}

async fn run_download_batch(
    sftp: &SftpSession,
    items: &[DownloadItem],
    cancel: &CancelFlag,
    emit_progress: impl Fn(DownloadBatchProgress) + Send + Sync + 'static,
    completed: &mut DownloadBatchResult,
) -> Result<()> {
    let mut plan = DownloadPlan::default();
    for item in items {
        let local_path = PathBuf::from(&item.local_path);
        let display_name = Path::new(&item.remote_path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        collect_download_plan(
            sftp,
            item.remote_path.clone(),
            local_path,
            display_name,
            item.overwrite,
            cancel,
            &mut plan,
        )
        .await?;
    }

    let plan = plan.entries;
    // Resolve existing conflicts before creating any directories or files.
    #[cfg(windows)]
    let mut targets = std::collections::HashSet::new();
    for entry in &plan {
        if cancel_requested(cancel) {
            return Err(CoreError::Cancelled);
        }
        #[cfg(windows)]
        if !targets.insert(entry.local_path.to_string_lossy().to_uppercase()) {
            return Err(CoreError::Channel(format!(
                "多个远程项目对应同一本地路径：{}",
                entry.local_path.display()
            )));
        }
        check_download_target(&entry.local_path, entry.directory, entry.overwrite).await?;
    }

    let file_count = plan.iter().filter(|entry| !entry.directory).count();
    let total_bytes = plan.iter().map(|entry| entry.size).sum();
    let emit_progress = Arc::new(emit_progress);
    for entry in plan {
        if cancel_requested(cancel) {
            return Err(CoreError::Cancelled);
        }
        if entry.directory {
            tokio::fs::create_dir_all(&entry.local_path).await?;
            continue;
        }
        if let Some(parent) = entry.local_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let display_name = entry.display_name;
        let current_index = completed.file_count + 1;
        let completed_bytes = completed.total_bytes;
        let emit_progress = emit_progress.clone();
        let result = download_cancellable(
            sftp,
            &entry.remote_path,
            &entry.local_path,
            entry.overwrite,
            cancel,
            move |progress| {
                emit_progress(DownloadBatchProgress {
                    file_name: display_name.clone(),
                    file_index: current_index,
                    file_count,
                    transferred: completed_bytes + progress.transferred,
                    total: total_bytes,
                });
            },
        )
        .await;
        if let Err(CoreError::Cancelled) = result {
            return Err(CoreError::Cancelled);
        }
        if let Err(error) = result {
            let message = if matches!(&error, CoreError::Channel(message) if message == LOCAL_DOWNLOAD_CONFLICT)
            {
                format!("下载期间目标出现同名文件：{}", entry.local_path.display())
            } else {
                error.to_string()
            };
            return Err(CoreError::Channel(format!(
                "下载未完成，已成功下载 {} 个文件：{message}",
                completed.file_count
            )));
        }
        completed.file_count += 1;
        completed.total_bytes += entry.size;
    }
    Ok(())
}

/// Count files and sub-directories under a remote path, for a delete warning.
/// Links count as one file and are not followed, so a loop cannot hang the walk.
pub async fn remote_tree_stats(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> Result<(usize, usize)> {
    let metadata = sftp.symlink_metadata(path).await?;
    if metadata.file_type().is_symlink() {
        return Ok((1, 0));
    }
    if !metadata.file_type().is_dir() {
        return Ok((1, 0));
    }
    let mut files = 0;
    let mut dirs = 0;
    let mut children = Vec::new();
    for entry in sftp.read_dir(path).await? {
        children.push(entry.file_name());
    }
    for name in children {
        let (child_files, child_dirs) =
            Box::pin(remote_tree_stats(sftp, &remote_join(path, &name))).await?;
        files += child_files;
        dirs += child_dirs;
    }
    dirs += 1;
    Ok((files, dirs))
}

/// Remove a remote entry, directories bottom-up. `expected` is the entry count
/// the confirm dialog walked up front; it only sizes the progress bar, and the
/// walk never acts on it — the tree may have moved on during the seconds
/// between counting and confirming. `None` leaves the bar indeterminate.
pub async fn delete_remote_tree(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
    expected: Option<usize>,
    cancel: &CancelFlag,
    emit: impl FnMut(DeleteProgress),
) -> Result<DeleteResult> {
    let mut walk = DeleteWalk {
        sftp,
        cancel,
        emit,
        root: path.to_string(),
        total: expected.unwrap_or(0),
        removed: 0,
        last_emit: Instant::now(),
        cancelled: false,
    };
    walk.run(path).await?;
    // One last event carries the honest count, whether the tree ran out or the
    // user did, because the throttle may have swallowed the recent removals.
    let stopped_at = remote_name(path);
    walk.report(&stopped_at, true);
    Ok(DeleteResult {
        removed: walk.removed,
        cancelled: walk.cancelled,
    })
}

/// A recursive delete is one round trip per entry, so a big folder runs for
/// minutes; report at most this often instead of once per entry.
const DELETE_PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

/// One running recursive delete: the counters every removed entry bumps, and
/// the throttled reporter that lets the user watch the walk go.
struct DeleteWalk<'a, F: FnMut(DeleteProgress)> {
    sftp: &'a russh_sftp::client::SftpSession,
    cancel: &'a CancelFlag,
    emit: F,
    /// The path the user asked to delete, echoed in every event.
    root: String,
    /// Entries to remove, or 0 while nobody has counted the tree.
    total: usize,
    removed: usize,
    last_emit: Instant,
    /// The walk gave up because 取消 was raised; the directories still holding
    /// something stay behind.
    cancelled: bool,
}

impl<F: FnMut(DeleteProgress)> DeleteWalk<'_, F> {
    /// The first removal always reports, so the bar leaves zero; after that at
    /// most every `DELETE_PROGRESS_INTERVAL`, except for the forced final one.
    fn report(&mut self, current: &str, forced: bool) {
        if !forced && self.removed > 1 && self.last_emit.elapsed() < DELETE_PROGRESS_INTERVAL {
            return;
        }
        self.last_emit = Instant::now();
        (self.emit)(DeleteProgress {
            root: self.root.clone(),
            current: current.to_string(),
            removed: self.removed,
            total: self.total,
        });
    }

    /// A link loses only itself, and a plain RMDIR refuses a non-empty
    /// directory, so the children go before the directory holding them. The
    /// recursive call is boxed: the walk's future would otherwise contain one
    /// future per level of the tree.
    async fn run(&mut self, path: &str) -> Result<()> {
        if cancel_requested(self.cancel) {
            // Stop here and leave this entry alone: its parent is about to be
            // RMDIR-ed, and a directory the user stopped inside is not empty.
            // What is already gone stays gone.
            self.cancelled = true;
            return Ok(());
        }
        let metadata = self.sftp.symlink_metadata(path).await?;
        let name = remote_name(path);
        if !metadata.file_type().is_dir() {
            self.sftp.remove_file(path).await?;
            self.removed += 1;
            self.report(&name, false);
            return Ok(());
        }
        let mut children = Vec::new();
        for entry in self.sftp.read_dir(path).await? {
            children.push(entry.file_name());
        }
        for child in children {
            Box::pin(self.run(&remote_join(path, &child))).await?;
            if self.cancelled {
                // A child stopped the walk, so this directory still holds
                // something and the ones above it will keep it too.
                return Ok(());
            }
        }
        self.sftp.remove_dir(path).await?;
        self.removed += 1;
        self.report(&name, false);
        Ok(())
    }
}

/// The last path component, which is what a progress line names. `/` has no
/// name of its own, so it stands for itself.
fn remote_name(path: &str) -> String {
    path.rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
        .to_string()
}

pub fn remote_join(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{}/{name}", parent.trim_end_matches('/'))
    }
}

pub fn remote_parent(path: &str) -> String {
    let path = path.trim_end_matches('/');
    match path.rfind('/') {
        Some(0) => "/".into(),
        Some(index) => path[..index].into(),
        None => ".".into(),
    }
}

pub fn local_parent(path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_upload_child_reports_its_path() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("missing.txt");
        let mut plan = UploadPlan::default();
        let error = collect_upload_child(
            &path,
            "/missing.txt".into(),
            "missing.txt".into(),
            false,
            &new_cancel_flag(),
            &mut plan,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("missing.txt"));
        assert_eq!(plan.skipped, 0);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn upload_plan_counts_unreadable_dos_devices_only_for_children() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("note.txt"), b"x").unwrap();
        // Writing it takes a verbatim path, otherwise Windows turns `nul` into
        // the console device instead of a file inside the folder.
        let device = format!(r"\\?\{}\nul", folder.display());
        if std::fs::write(&device, b"x").is_err() {
            return;
        }

        let mut plan = UploadPlan::default();
        collect_upload_plan(
            &folder,
            "/remote/folder".into(),
            "folder".into(),
            true,
            &new_cancel_flag(),
            &mut plan,
        )
        .await
        .unwrap();
        assert_eq!(plan.skipped, 1);
        let names: Vec<&str> = plan
            .entries
            .iter()
            .map(|entry| entry.display_name.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(names, ["folder", "note.txt"]);

        // The same entry chosen by hand has to say why nothing happened. An
        // ordinary path is what the app passes, and Windows answers a reserved
        // device name with the device itself, so the file never comes back.
        let mut picked = UploadPlan::default();
        let error = collect_upload_plan(
            &folder.join("nul"),
            "/remote/nul".into(),
            "nul".into(),
            true,
            &new_cancel_flag(),
            &mut picked,
        )
        .await;
        assert!(error.is_err());
        assert!(picked.entries.is_empty());
    }
}
