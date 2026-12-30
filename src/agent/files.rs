//! Operations run on the SSH connection of this grant. Never use the active tab.
use super::*;
use crate::agent_ipc::FileRequest;
use base64::{engine::general_purpose::STANDARD, Engine};
use russh_sftp::protocol::FileType;
use rusth_core::{sftp, UploadItem};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const PAGE: usize = 32 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Folder {
    pub path: PathBuf,
    pub download: bool,
}

impl Folder {
    pub fn permits(&self, path: &Path, download: bool) -> bool {
        self.download == download && path.starts_with(&self.path)
    }
}

// The UI owns the sender. Dismissing its dialog also denies the operation.
pub(crate) enum Approval {
    Direct,
    Wait(async_channel::Receiver<()>),
    Busy,
}

impl FileRequest {
    fn read_only(&self) -> bool {
        matches!(
            self,
            Self::RusthReadFile { .. }
                | Self::RusthListDirectory { .. }
                | Self::RusthFileInfo { .. }
        )
    }

    pub fn paths(&self) -> Option<(&str, &str, bool)> {
        match self {
            Self::LocalUpload {
                local_path,
                path,
                overwrite,
            }
            | Self::RusthUploadDirectory {
                local_path,
                path,
                overwrite,
            }
            | Self::RusthDownloadFile {
                local_path,
                path,
                overwrite,
            } => Some((local_path, path, *overwrite)),
            _ => None,
        }
    }
}

pub(super) struct Transfer(sftp::CancelFlag);
impl Drop for Transfer {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) struct FileJob {
    id: String,
    progress: Arc<Mutex<Value>>,
    cancel: sftp::CancelFlag,
    wake: Arc<tokio::sync::Notify>,
    finished: Arc<std::sync::atomic::AtomicBool>,
}

impl FileJob {
    fn cancel(&self) {
        if self.running() {
            self.cancel.store(true, Ordering::Release);
            self.wake.notify_one();
        }
    }
    fn snapshot(&self) -> Value {
        let mut value = self.progress.lock().unwrap().clone();
        value["transfer_id"] = json!(self.id);
        value["cancel_requested"] = json!(self.cancel.load(Ordering::Acquire));
        value
    }
    fn running(&self) -> bool {
        matches!(
            self.progress.lock().unwrap()["state"].as_str(),
            Some("pending_approval" | "uploading" | "downloading")
        )
    }
}
impl Drop for FileJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Agent {
    pub(crate) fn transfer_changed(&self) -> bool {
        self.file_job
            .as_ref()
            .is_some_and(|job| job.running() || job.finished.swap(false, Ordering::AcqRel))
    }
    pub(crate) fn transfer_busy(&self) -> bool {
        self.file_job.as_ref().is_some_and(FileJob::running)
    }
    pub(crate) fn transfer_status(&self) -> Option<Value> {
        self.file_job.as_ref().map(FileJob::snapshot)
    }
    pub fn cancel_transfer(&mut self) {
        if let Some(job) = &self.file_job {
            job.cancel();
        }
        self.transfer = None;
    }

    fn begin_job(
        &mut self,
        state: Arc<AppState>,
        grant: Grant,
        request: FileRequest,
        approval: Approval,
    ) -> Value {
        let download = matches!(request, FileRequest::RusthDownloadFile { .. });
        let running = if download { "downloading" } else { "uploading" };
        let status = if matches!(approval, Approval::Wait(_)) {
            "pending_approval"
        } else {
            running
        };
        let job = FileJob {
            id: Uuid::new_v4().to_string(),
            progress: Arc::new(Mutex::new(
                json!({"state":status,"transferred":0,"total":null}),
            )),
            cancel: sftp::new_cancel_flag(),
            wake: Arc::new(tokio::sync::Notify::new()),
            finished: Default::default(),
        };
        let finished = job.finished.clone();
        let response = job.snapshot();
        let progress = job.progress.clone();
        let wake = job.wake.clone();
        let cancel = job.cancel.clone();
        self.file_job = Some(job);
        let parent = self.parent;
        state.runtime.clone().spawn(async move {
            let result: rusth_core::Result<()> = async {
                if let Approval::Wait(answer) = approval {
                    tokio::select! {
                        _=wake.notified()=>return Err(CoreError::Cancelled),
                        received=tokio::time::timeout(Duration::from_secs(120),answer.recv())=>{
                            if !matches!(received,Ok(Ok(()))) {return Err(CoreError::Cancelled);}
                        }
                    }
                }
                check(grant, &cancel)?;
                progress.lock().unwrap()["state"] = json!(running);
                let ssh = state.sessions.get(&parent.to_string()).await?;
                check(grant, &cancel)?;
                run_job(&ssh.sftp, request, grant, &cancel, &progress).await
            }
            .await;
            let mut status = progress.lock().unwrap();
            match result {
                Ok(()) => status["state"] = json!(if download { "downloaded" } else { "uploaded" }),
                Err(CoreError::Cancelled) => status["state"] = json!("cancelled"),
                Err(e) => {
                    status["state"] = json!("failed");
                    status["error"] = json!(e.to_string());
                }
            }
            finished.store(true, Ordering::Release);
        });
        response
    }

    pub fn start_transfer(
        &mut self,
        state: Arc<AppState>,
        client: Uuid,
        online: bool,
        request: FileRequest,
        reply: oneshot::Sender<Value>,
        approval: Approval,
    ) {
        let Some(grant) = self.grant.filter(|g| g.client == client && !g.expired()) else {
            let _ = reply.send(json!({"error":"当前客户端没有有效授权"}));
            return;
        };
        if let FileRequest::RusthTransferStatus { transfer_id }
        | FileRequest::RusthCancelTransfer { transfer_id } = &request
        {
            let result = match self.file_job.as_ref().filter(|u| u.id == *transfer_id) {
                Some(u) => {
                    if matches!(request, FileRequest::RusthCancelTransfer { .. }) {
                        u.cancel();
                    }
                    u.snapshot()
                }
                None => json!({"error":"找不到此传输任务"}),
            };
            let _ = reply.send(result);
            return;
        }
        if self.control != Control::Active || !online || !self.output.ready {
            let _ = reply.send(json!({"error":"终端未就绪或已暂停"}));
            return;
        }
        if !request.read_only() && (self.transfer_busy() || self.output.running) {
            let _ = reply.send(json!({"error":"请等待命令或传输完成","code":"busy"}));
            return;
        }
        if !request.validate() {
            let _ = reply.send(json!({"error":"文件路径、偏移量或内容无效"}));
            return;
        }
        if matches!(approval, Approval::Busy) {
            let _ = reply.send(json!({"error":"Rusth 正在处理其他请求","code":"busy"}));
            return;
        }
        if request.paths().is_some() || matches!(approval, Approval::Wait(_)) {
            let _ = reply.send(self.begin_job(state, grant, request, approval));
            return;
        }
        let parent = self.parent;
        let cancel = sftp::new_cancel_flag();
        self.transfer = Some(Transfer(cancel.clone()));
        state.runtime.clone().spawn(async move {
            let result = async {
                let ssh = state.sessions.get(&parent.to_string()).await?;
                check(grant, &cancel)?;
                inline(&ssh.sftp, request, &cancel).await
            }
            .await;
            let response = if check(grant, &cancel).is_err() {
                json!({"error":"文件操作已取消或授权已结束，请检查远程文件状态"})
            } else {
                result.unwrap_or_else(|e| json!({"error":e.to_string()}))
            };
            let _ = reply.send(response);
        });
    }
}

fn check(grant: Grant, cancel: &sftp::CancelFlag) -> rusth_core::Result<()> {
    if grant.expired() || cancel.load(Ordering::Acquire) {
        return Err(CoreError::Cancelled);
    }
    Ok(())
}

// No traversal through local links or junctions, including ancestors of a
// destination which does not exist yet. Run this only after consent.
async fn checked_path(path: &str, download: bool, directory: bool) -> rusth_core::Result<PathBuf> {
    if !agent_ipc::valid_local_path(path)
        || path[3..]
            .split(['/', '\\'])
            .any(|v| sftp::validate_download_name(v).is_err())
    {
        return Err(CoreError::Channel("请使用有效的本机绝对路径".into()));
    }
    let path = PathBuf::from(path);
    let mut component = PathBuf::new();
    for part in path.components() {
        component.push(part);
        if !matches!(part, std::path::Component::Normal(_)) {
            continue;
        }
        let last = component == path;
        let meta = match tokio::fs::symlink_metadata(&component).await {
            Err(e) if download && last && e.kind() == io::ErrorKind::NotFound => break,
            other => other?,
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(CoreError::Channel("不允许通过重解析点传输本机文件".into()));
            }
        }
        if (last && !directory && !meta.is_file()) || ((!last || directory) && !meta.is_dir()) {
            return Err(CoreError::Channel("本机文件或目录类型无效".into()));
        }
    }
    Ok(path)
}

async fn run_job(
    remote: &sftp::SftpSession,
    request: FileRequest,
    grant: Grant,
    cancel: &sftp::CancelFlag,
    progress: &Arc<Mutex<Value>>,
) -> rusth_core::Result<()> {
    let Some((local, path, overwrite)) = request.paths() else {
        let result = inline(remote, request, cancel).await?;
        let mut status = progress.lock().unwrap();
        status["total"] = result["bytes"].clone();
        status["transferred"] = result["bytes"].clone();
        return Ok(());
    };
    let download = matches!(request, FileRequest::RusthDownloadFile { .. });
    let directory = matches!(request, FileRequest::RusthUploadDirectory { .. });
    let local = checked_path(local, download, directory).await?;
    check(grant, cancel)?;
    let updates = progress.clone();
    let stop = cancel.clone();
    let update = move |done: u64, total: u64, index: usize, count: usize| {
        if grant.expired() {
            stop.store(true, Ordering::Release);
        }
        let mut status = updates.lock().unwrap();
        status["transferred"] = json!(done);
        status["total"] = json!(total);
        status["file_index"] = json!(index);
        status["file_count"] = json!(count);
    };
    if directory {
        let item = UploadItem {
            local_path: local.display().to_string(),
            remote_path: path.to_owned(),
            overwrite,
        };
        let result = sftp::upload_batch(remote, &[item], cancel, move |p| {
            update(p.transferred, p.total, p.file_index, p.file_count)
        })
        .await?;
        if result.cancelled {
            return Err(CoreError::Cancelled);
        }
        let mut status = progress.lock().unwrap();
        status["skipped"] = json!(result.skipped);
        status["file_count"] = json!(result.file_count);
        status["file_index"] = json!(result.file_count);
        status["total"] = json!(result.total_bytes);
        status["transferred"] = json!(result.total_bytes);
    } else {
        let emit = move |p: rusth_core::TransferProgress| update(p.transferred, p.total, 1, 1);
        if download {
            let attrs = remote.metadata(path).await?;
            if attrs.file_type() != FileType::File {
                return Err(CoreError::Channel("只能下载普通文件".into()));
            }
            progress.lock().unwrap()["total"] = json!(attrs.len());
            check(grant, cancel)?;
            sftp::download_cancellable(remote, path, &local, overwrite, cancel, emit).await?;
        } else {
            let size = tokio::fs::metadata(&local).await?.len();
            progress.lock().unwrap()["total"] = json!(size);
            check(grant, cancel)?;
            sftp::upload(remote, &local, path, overwrite, cancel, emit).await?;
        }
    }
    Ok(())
}

async fn inline(
    remote: &sftp::SftpSession,
    request: FileRequest,
    cancel: &sftp::CancelFlag,
) -> rusth_core::Result<Value> {
    match request {
        FileRequest::RusthListDirectory { path, offset } => {
            let items = sftp::list_remote_cancellable(remote, &path, cancel).await?;
            let total = items.len();
            if offset > total {
                return Err(CoreError::Channel("目录偏移量超出范围".into()));
            }
            let mut entries = Vec::new();
            let mut bytes = 0;
            for item in items.iter().skip(offset).take(100) {
                let value = json!(item);
                let size = value.to_string().len();
                if bytes + size > 256 * 1024 {
                    if entries.is_empty() {
                        return Err(CoreError::Channel("目录条目过长".into()));
                    }
                    break;
                }
                bytes += size;
                entries.push(value);
            }
            let end = offset + entries.len();
            Ok(json!({"entries":entries,"total":total,"next_offset":(end<total).then_some(end)}))
        }
        FileRequest::RusthFileInfo { path } => {
            Ok(json!(sftp::remote_properties(remote, &path).await?))
        }
        FileRequest::RusthReadFile { path, offset } => {
            if remote.metadata(&path).await?.file_type() != FileType::File {
                return Err(CoreError::Channel("只能读取普通文件".into()));
            }
            let mut file = remote.open(&path).await?;
            file.seek(io::SeekFrom::Start(offset)).await?;
            let mut bytes = Vec::with_capacity(PAGE + 1);
            file.take((PAGE + 1) as u64).read_to_end(&mut bytes).await?;
            Ok(page(bytes, offset))
        }
        FileRequest::RusthUploadFile {
            path,
            content,
            encoding,
            overwrite,
        } => {
            let bytes = agent_ipc::decode(&content, &encoding)
                .ok_or_else(|| CoreError::Channel("上传内容无效".into()))?;
            let local = tempfile::NamedTempFile::new()?.into_temp_path();
            tokio::fs::write(&local, &bytes).await?;
            sftp::upload(remote, &local, &path, overwrite, cancel, |_| {}).await?;
            Ok(json!({"state":"uploaded","bytes":bytes.len()}))
        }
        _ => unreachable!("only inline operations reach transfer"),
    }
}

fn page(mut bytes: Vec<u8>, offset: u64) -> Value {
    let more = bytes.len() > PAGE;
    bytes.truncate(PAGE);
    if more {
        if let Err(e) = std::str::from_utf8(&bytes) {
            if e.error_len().is_none() {
                bytes.truncate(e.valid_up_to());
            }
        }
    }
    let (encoding, content) = match std::str::from_utf8(&bytes) {
        Ok(text) if !text.contains('\0') => ("utf8", text.to_owned()),
        _ => ("base64", STANDARD.encode(&bytes)),
    };
    json!({"encoding":encoding,"content":content,"bytes":bytes.len(),"next_offset":more.then_some(offset + bytes.len() as u64)})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_waits_for_cleanup_before_reusing_upload_slot() {
        let upload = FileJob {
            id: Uuid::new_v4().to_string(),
            progress: Arc::new(std::sync::Mutex::new(
                json!({"state":"uploading","transferred":65536}),
            )),
            cancel: sftp::new_cancel_flag(),
            wake: Arc::new(tokio::sync::Notify::new()),
            finished: Default::default(),
        };
        assert_eq!(upload.snapshot()["cancel_requested"], false);
        upload.cancel();
        assert!(upload.running());
        assert_eq!(upload.snapshot()["cancel_requested"], true);
        assert_eq!(upload.snapshot()["transferred"], 65536);
        upload.progress.lock().unwrap()["state"] = json!("cancelled");
        assert!(!upload.running());
    }

    #[test]
    fn pages_keep_utf8_characters_intact_and_report_byte_offsets() {
        let mut data = vec![b'a'; PAGE - 1];
        data.extend("你".as_bytes());
        let first = page(data, 10);
        assert_eq!(first["encoding"], "utf8");
        assert_eq!(first["next_offset"], PAGE + 9);
        assert_eq!(first["bytes"], PAGE - 1);
        assert_eq!(page(vec![], 0)["next_offset"], Value::Null);
    }

    #[test]
    fn binary_page_round_trips() {
        let data = vec![0, 255, 1];
        let result = page(data.clone(), 0);
        assert_eq!(result["encoding"], "base64");
        assert_eq!(
            agent_ipc::decode(
                result["content"].as_str().unwrap(),
                &agent_ipc::Encoding::Base64
            ),
            Some(data)
        );
    }
}
