use super::DownloadProgress;
use russh_sftp::client::SftpSession;
use rusth_core::{sftp, CoreError, RemoteEntry, RemoteEntryKind};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
use uuid::Uuid;

const PATH_RETENTION: Duration = Duration::from_secs(30 * 60);
const LEASE: &str = "lease";

fn cache_dir() -> PathBuf {
    std::env::temp_dir().join("rusth-ole-drag")
}

pub(super) fn validate_name(name: &str) -> Result<(), String> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    let reserved = matches!(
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
        });
    if reserved
        || name.is_empty()
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| c < ' ' || r#"\/:*?"<>|"#.contains(c))
    {
        return Err(format!("Windows 无法创建名称「{name}」"));
    }
    Ok(())
}

pub(super) struct Staging {
    root: PathBuf,
    path: PathBuf,
    lease: Option<File>,
    committed: AtomicBool,
    runtime: Option<tokio::runtime::Handle>,
}

impl Staging {
    pub(super) fn new(entry: &RemoteEntry) -> Result<Self, String> {
        validate_name(&entry.name)?;
        if !matches!(
            entry.kind,
            RemoteEntryKind::File | RemoteEntryKind::Directory
        ) {
            return Err(format!("不支持拖出符号链接或特殊文件：{}", entry.path));
        }
        let cache = cache_dir();
        let root = cache.join(Uuid::new_v4().to_string());
        fs::create_dir_all(&cache)
            .and_then(|_| fs::create_dir(&root))
            .map_err(|e| e.to_string())?;
        let mut staging = Self {
            path: root.join("files").join(&entry.name),
            root,
            lease: None,
            committed: AtomicBool::new(false),
            runtime: tokio::runtime::Handle::try_current().ok(),
        };
        staging.lease = Some(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .open(staging.root.join(LEASE))
                .map_err(|e| e.to_string())?,
        );
        Ok(staging)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) async fn prepare(
        &self,
        session: &Arc<SftpSession>,
        root_entry: &RemoteEntry,
        progress: &watch::Sender<DownloadProgress>,
    ) -> Result<Vec<(PathBuf, RemoteEntry)>, String> {
        let mut total = 0u64;
        let mut plan = Vec::new();
        let mut pending = vec![(PathBuf::new(), root_entry.clone())];
        while let Some((relative, entry)) = pending.pop() {
            tokio::task::consume_budget().await;
            match entry.kind {
                RemoteEntryKind::File => {
                    total = total.checked_add(entry.size).ok_or("拖出文件总大小溢出")?;
                }
                RemoteEntryKind::Directory => {
                    progress.send_modify(|state| {
                        state.current.clone_from(&entry.name);
                        state.total = None;
                    });
                    // Follow the link: a link to a folder is listed as a folder,
                    // and its contents are what the target expects to receive.
                    let metadata = session
                        .metadata(&entry.path)
                        .await
                        .map_err(|e| format!("读取目录 {} 失败：{e}", entry.path))?;
                    if !metadata.file_type().is_dir() {
                        return Err(format!("{} 已不再是普通目录，请刷新后重试", entry.path));
                    }
                    // read_dir closes its SFTP handle at the end of the listing.
                    // Let the in-flight listing close it even if this drag is cancelled.
                    let reader = session.clone();
                    let path = entry.path.clone();
                    let children =
                        tokio::spawn(async move { sftp::list_remote(&reader, &path).await })
                            .await
                            .map_err(|e| e.to_string())?
                            .map_err(|e| format!("读取目录 {} 失败：{e}", entry.path))?;
                    let mut names = HashSet::new();
                    for child in children.into_iter().rev() {
                        validate_name(&child.name)?;
                        if !names.insert(child.name.to_uppercase()) {
                            return Err(format!(
                                "目录 {} 中有 Windows 无法区分的同名文件：{}",
                                entry.path, child.name
                            ));
                        }
                        pending.push((relative.join(&child.name), child));
                    }
                }
                _ => {
                    return Err(format!(
                        "{} 的类型已变更，或是无法拖出的符号链接或特殊文件",
                        entry.path
                    ))
                }
            }
            plan.push((relative, entry));
        }
        progress.send_replace(DownloadProgress {
            current: root_entry.name.clone(),
            completed: 0,
            total: Some(total),
        });
        // The worker owns all local I/O. Synchronous filesystem calls finish
        // before cancellation can drop this future and remove the partial tree.
        let partial = self.root.join("partial");
        fs::create_dir(&partial).map_err(|e| e.to_string())?;
        let root = partial.join(&root_entry.name);
        let mut buffer = vec![0u8; 64 * 1024];
        for (relative, entry) in &plan {
            // A tree of empty directories otherwise has no await points here.
            tokio::task::yield_now().await;
            let local = if relative.as_os_str().is_empty() {
                root.clone()
            } else {
                root.join(relative)
            };
            if entry.kind == RemoteEntryKind::Directory {
                fs::create_dir(&local)
                    .map_err(|e| format!("创建 {} 失败：{e}", local.display()))?;
            } else {
                progress.send_modify(|state| state.current.clone_from(&entry.name));
                copy_file(session, entry, &local, &mut buffer, progress)
                    .await
                    .map_err(|e| format!("准备 {} 失败：{e}", entry.path))?;
            }
        }
        Ok(plan.into_iter().skip(1).collect())
    }

    pub(super) fn publish(&self) -> Result<(), String> {
        // One same-volume rename makes the entire selection available at the
        // path advertised during DragEnter, after the final cancellation check.
        fs::rename(self.root.join("partial"), self.root.join("files")).map_err(|e| e.to_string())
    }

    pub(super) fn discard(&self) -> Result<(), String> {
        for name in ["partial", "files"] {
            match fs::remove_dir_all(self.root.join(name)) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(format!("清理暂存文件失败：{e}")),
            }
        }
        Ok(())
    }

    pub(super) fn commit(&self) {
        self.committed.store(true, Ordering::Release);
    }
}

async fn copy_file(
    session: &Arc<SftpSession>,
    entry: &RemoteEntry,
    local: &Path,
    buffer: &mut [u8],
    progress: &watch::Sender<DownloadProgress>,
) -> rusth_core::Result<()> {
    // Follow the link, because opening the file below does the same.
    let metadata = session.metadata(&entry.path).await?;
    if !metadata.file_type().is_file() || metadata.len() != entry.size {
        return Err(CoreError::Channel(
            "文件类型或大小已变更，请刷新后重试".into(),
        ));
    }
    // If cancellation races OPEN, its reply still owns a File that sends CLOSE.
    let opener = session.clone();
    let path = entry.path.clone();
    let mut input = tokio::spawn(async move { opener.open(path).await })
        .await
        .map_err(|e| CoreError::Channel(e.to_string()))??;
    let mut output = File::create_new(local)?;
    let mut remaining = entry.size;
    loop {
        let count = input.read(buffer).await?;
        if count == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(count as u64)
            .ok_or_else(|| CoreError::Channel("远程内容超过预期大小".into()))?;
        output.write_all(&buffer[..count])?;
        progress.send_modify(|state| state.completed += count as u64);
    }
    if remaining != 0 {
        return Err(CoreError::Channel("远程文件提前结束".into()));
    }
    input.close().await?;
    output.flush()?;
    Ok(())
}

impl Drop for Staging {
    fn drop(&mut self) {
        let lease = self.lease.take();
        if self.committed.load(Ordering::Acquire) {
            // Some targets release IDataObject and consume only the copied path
            // later. Start the grace period when its last owner goes away.
            if let Some(file) = &lease {
                let _ = file.set_modified(SystemTime::now());
            }
            let root = self.root.clone();
            if let Some(rt) = self.runtime.as_ref() {
                rt.spawn(async move {
                    tokio::time::sleep(PATH_RETENTION).await;
                    let _ = tokio::fs::remove_dir_all(root).await;
                });
            }
        } else {
            drop(lease);
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

pub(crate) fn cleanup_stale() {
    let Ok(entries) = fs::read_dir(cache_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|ty| ty.is_dir())
            || Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err()
        {
            continue;
        }
        let root = entry.path();
        // Every active transfer holds the lease without file sharing, including
        // transfers started by another instance or running longer than the grace.
        let modified = match File::open(root.join(LEASE)) {
            Ok(file) => file.metadata().and_then(|info| info.modified()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                entry.metadata().and_then(|info| info.modified())
            }
            Err(_) => continue,
        };
        if modified
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= PATH_RETENTION)
        {
            let _ = fs::remove_dir_all(root);
        }
    }
}
