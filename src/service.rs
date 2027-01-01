use crate::{
    consent,
    local_edits::{self, LocalEdits, PendingLocalEdit},
    virtual_drag,
};
use async_channel::Sender;
use rusth_core::{
    performance::{ProbeError, Snapshot},
    sftp,
    ssh::{KnownHosts, NameQuery, Sessions, SshSession},
    *,
};
use std::result::Result;
use std::{
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, Mutex};

pub struct AppState {
    pub sessions: Sessions,
    pub vault: Mutex<Vault>,
    pub local_edits: LocalEdits,
    pub dir: PathBuf,
    pub runtime: tokio::runtime::Handle,
}
pub type Id = u64;

pub type Sample = Result<Box<Snapshot>, ProbeError>;

// Only the foreground performance panel owns a worker. The UI clock drives
// requests, so neither a slow SSH round trip nor a stalled UI queues samples.
pub struct Monitor {
    pub id: Id,
    pub token: uuid::Uuid,
    pub busy: bool,
    started: Option<Instant>,
    requests: mpsc::Sender<bool>,
    task: tokio::task::AbortHandle,
}

impl Monitor {
    pub fn request(&mut self, manual: bool, error: Option<ProbeError>) {
        let delay = if error.is_some() { 10 } else { 2 };
        if self.busy
            || (!manual
                && self.started.is_some_and(|at| {
                    error == Some(ProbeError::Unsupported)
                        || at.elapsed() < Duration::from_secs(delay)
                }))
        {
            return;
        }
        if self.requests.try_send(manual).is_ok() {
            self.started = Some(Instant::now());
            self.busy = true;
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub enum Input {
    Bytes(Vec<u8>),
    Size(u32, u32),
}
type SaveResult = Result<
    (
        Vec<ConnectionInfo>,
        Option<(ConnectionInfo, Option<String>)>,
    ),
    String,
>;
pub enum Inspection {
    Properties(String, RemoteProperties),
    Delete(Vec<String>, usize, usize),
}
pub enum Lookup {
    Directory { path: String, fragment: String },
    Names(NameQuery),
}
pub enum Suggestions {
    Directory(DirectoryMatches),
    Names(NameQuery, Vec<String>),
}
// These partial, name-only results must never replace the file browser's
// complete directory snapshots.
pub struct DirectoryMatches {
    pub path: String,
    pub fragment: String,
    pub entries: Vec<(String, bool)>,
}
impl DirectoryMatches {
    async fn read(sftp: &Arc<sftp::SftpSession>, path: String, fragment: String) -> Option<Self> {
        let mut entries = Vec::new();
        let mut links = tokio::task::JoinSet::new();
        // Let read_dir close its server-side handle. For /usr/bin and similar
        // directories, avoid a sequential round trip for every symlink.
        for file in sftp.read_dir(&path).await.ok()? {
            let raw = file.file_name();
            let Ok(name) = std::str::from_utf8(raw.as_bytes()) else {
                continue;
            };
            if !name.starts_with(&fragment)
                || name.starts_with('-')
                || (name.starts_with('.') && !fragment.starts_with('.'))
                || name.contains('/')
                || name.chars().any(char::is_control)
            {
                continue;
            }
            if file.file_type().is_symlink() && links.len() < 8 {
                let sftp = sftp.clone();
                let index = entries.len();
                let target = file.path();
                links.spawn(async move {
                    let directory = sftp.metadata(target).await.is_ok_and(|m| m.is_dir());
                    (index, directory)
                });
            }
            entries.push((name.to_owned(), file.file_type().is_dir()));
            if entries.len() == 4096 {
                break;
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(result) = links.join_next().await {
                if let Ok((index, directory)) = result {
                    entries[index].1 = directory;
                }
            }
        })
        .await;
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Some(Self {
            path,
            fragment,
            entries,
        })
    }
}
pub enum Msg {
    Agent(uuid::Uuid, uuid::Uuid, crate::agent::Event),
    Ssh(Id, SessionEvent),
    Connected(Id, mpsc::UnboundedSender<Input>, Option<String>),
    Latency(Id, Option<u64>),
    Performance(Id, uuid::Uuid, Sample),
    Suggestions(Id, uuid::Uuid, Option<Suggestions>),
    Trust(Id, HostKeyInfo, bool),
    Failed(Id, String),
    Saved(SaveResult),
    Reveal(String, u64, bool, Result<(String, Option<String>), String>),
    List(Id, u64, Result<(String, Vec<RemoteEntry>), String>),
    ShellPath(Id, u64, Option<String>),
    Edits(Id, Vec<PendingLocalEdit>),
    Progress(Id, String, Option<u64>),
    OpenReady(Id, tokio::sync::oneshot::Sender<()>),
    Done(Id, Result<Completion, String>),
    Inspected(Id, u64, Result<Inspection, String>),
    Transfer(Id, Job),
    PickKey(u64, String),
    Tick,
}
pub enum Completion {
    Finished(String),
    Cancelled(String),
}
#[derive(Clone)]
pub enum Job {
    Mkdir(String),
    Rename(String, String),
    Chmod(String, u32, u32),
    Delete(Vec<String>, usize),
    Upload(Vec<UploadItem>),
    Download(Vec<DownloadItem>),
    Drag(usize, RemoteEntry),
    Open(String, bool),
    Return(String),
    Discard(String),
}
impl Job {
    pub fn title(&self) -> String {
        let (name, path) = match self {
            Self::Mkdir(path) => ("新建文件夹", path),
            Self::Rename(_, path) => ("重命名", path),
            Self::Chmod(path, ..) => ("修改权限", path),
            Self::Delete(paths, _) if paths.len() == 1 => ("删除", &paths[0]),
            Self::Delete(paths, _) => return format!("删除 {} 项", paths.len()),
            Self::Open(path, _) => ("本地打开", path),
            Self::Return(path) => ("上传更改", path),
            Self::Discard(path) => ("放弃更改", path),
            Self::Download(items) if items.len() == 1 => ("下载", &items[0].remote_path),
            Self::Download(items) => return format!("下载 {} 项", items.len()),
            Self::Upload(items) if items.len() == 1 => ("上传", &items[0].remote_path),
            Self::Upload(items) => return format!("上传 {} 项", items.len()),
            Self::Drag(_, entry) => ("拖出", &entry.path),
        };
        format!("{name} {}", path.rsplit('/').next().unwrap_or(path))
    }
    pub fn initial_status(&self) -> String {
        let (verb, path) = match self {
            Self::Mkdir(path) => ("正在新建文件夹", path),
            Self::Rename(_, path) => ("正在重命名为", path),
            Self::Chmod(path, ..) => ("正在修改权限", path),
            Self::Delete(paths, _) => return format!("准备删除 {} 项…", paths.len()),
            Self::Open(path, _) => ("正在打开", path),
            Self::Return(path) => ("正在上传更改", path),
            Self::Discard(path) => ("正在放弃更改", path),
            Self::Download(items) => return format!("准备下载 {} 项…", items.len()),
            Self::Drag(_, entry) => ("正在准备拖出", &entry.path),
            Self::Upload(items) => return format!("准备上传 {} 项…", items.len()),
        };
        format!("{verb} {}…", path.rsplit('/').next().unwrap_or(path))
    }
    pub fn cancellable(&self) -> bool {
        matches!(
            self,
            Self::Upload(_) | Self::Download(_) | Self::Delete(..) | Self::Open(..)
        )
    }
}
pub fn spec(c: &ConnectionInfo, secret: Option<String>) -> ConnectionInput {
    let key = c.auth_method == AuthMethod::PrivateKey;
    ConnectionInput {
        id: Some(c.id.clone()),
        name: c.name.clone(),
        host: c.host.clone(),
        port: c.port,
        username: c.username.clone(),
        auth_method: c.auth_method.clone(),
        password: if key { None } else { secret.clone() },
        key_path: c.key_path.clone(),
        passphrase: if key { secret } else { None },
        save_secret: c.has_saved_secret,
        shell_integration: c.shell_integration,
    }
}
async fn monitor_latency(id: Id, ssh: &SshSession, tx: &Sender<Msg>) {
    let mut ticks = tokio::time::interval(Duration::from_secs(5));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticks.tick().await;
        let start = Instant::now();
        let ping = ssh.handle.send_ping();
        tokio::pin!(ping);
        let result = tokio::time::timeout(Duration::from_secs(3), &mut ping).await;
        let ms = (matches!(result, Ok(Ok(()))) && !ssh.handle.is_closed())
            .then(|| start.elapsed().as_millis() as u64);
        if tx.try_send(Msg::Latency(id, ms)).is_err() {
            return;
        }
        // russh queues global replies in order. Never accumulate unanswered probes.
        if result.is_err() {
            let _ = ping.await;
        }
    }
}

impl AppState {
    pub async fn open(dir: PathBuf, edits: PathBuf) -> anyhow::Result<Self> {
        let vault = Vault::open(dir.join("connections.json")).await?;
        Ok(Self {
            vault: Mutex::new(vault),
            sessions: Sessions::default(),
            local_edits: LocalEdits::new(edits),
            dir,
            runtime: tokio::runtime::Handle::current(),
        })
    }
    pub fn run(self: &Arc<Self>, work: impl std::future::Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(work);
    }
    pub async fn disconnect(&self, id: Id) {
        let s = id.to_string();
        self.local_edits.unregister(&s).await;
        let _ = self.sessions.remove(&s).await;
    }

    pub fn monitor(self: &Arc<Self>, id: Id, tx: Sender<Msg>) -> Monitor {
        let state = self.clone();
        let token = uuid::Uuid::new_v4();
        let (requests, mut rx) = mpsc::channel(1);
        let task = self.runtime.spawn(async move {
            let mut probe = None;
            while let Some(manual) = rx.recv().await {
                let result = async {
                    let source = match &mut probe {
                        Some(source) => source,
                        None => {
                            let ssh = state
                                .sessions
                                .get(&id.to_string())
                                .await
                                .map_err(|_| ProbeError::Channel)?;
                            probe.insert(ssh.performance_probe().await?)
                        }
                    };
                    source.sample(manual).await.map(Box::new)
                }
                .await;
                if result.is_err() {
                    probe = None;
                }
                if tx.try_send(Msg::Performance(id, token, result)).is_err() {
                    break;
                }
            }
        });
        Monitor {
            id,
            token,
            requests,
            task: task.abort_handle(),
            busy: false,
            started: None,
        }
    }

    pub async fn login(
        self: Arc<Self>,
        id: Id,
        c: ConnectionInfo,
        secret: Option<String>,
        approval: Option<String>,
        tx: Sender<Msg>,
        cancel: sftp::CancelFlag,
    ) {
        let result = async {
            let credentials = self
                .vault
                .lock()
                .await
                .credentials_for(&c.id, &spec(&c, secret))?;
            let out = tx.clone();
            let hosts = Arc::new(
                KnownHosts::open(self.dir.join("known_hosts.json"))?.approving_host_key(approval),
            );
            let connecting = SshSession::connect_with_shell(
                c.host.clone(),
                c.port,
                c.username.clone(),
                credentials,
                hosts,
                c.shell_integration,
                Arc::new(move |e| {
                    let _ = out.try_send(Msg::Ssh(id, e));
                }),
            );
            let ssh = tokio::select! {
                result = connecting => result?,
                _ = sftp::wait_for_cancel(&cancel) => return Ok(()),
            };
            if cancel.load(Ordering::Acquire) {
                let _ = ssh.disconnect().await;
                return Ok(());
            }
            let key = id.to_string();
            self.local_edits
                .register(
                    &key,
                    &c.id,
                    &c.host,
                    c.port,
                    &c.username,
                    &ssh.host_fingerprint,
                )
                .await;
            self.sessions.insert(key, ssh.clone()).await;
            if cancel.load(Ordering::Acquire) {
                self.disconnect(id).await;
                return Ok(());
            }
            let (input, mut rx) = mpsc::unbounded_channel();
            let scope = crate::prefs::command_scope(&c, &ssh.host_fingerprint);
            if tx.try_send(Msg::Connected(id, input, Some(scope))).is_err() {
                self.disconnect(id).await;
                return Ok(());
            }
            // A single writer preserves ordering of keystrokes, terminal replies and resizes.
            let writer = async {
                while let Some(event) = rx.recv().await {
                    match event {
                        Input::Bytes(bytes) => ssh.write(bytes).await?,
                        Input::Size(x, y) => ssh.resize(x, y).await?,
                    }
                }
                Ok::<_, CoreError>(())
            };
            // Drop the monitor (including any pending ping) when the writer stops.
            let result = tokio::select! {
                result = writer => result,
                _ = monitor_latency(id, &ssh, &tx) => Ok(()),
            };
            self.disconnect(id).await;
            result
        }
        .await;
        if let Err(err) = result {
            let _ = tx.try_send(match err {
                CoreError::HostKey(ConnectOutcome::UnknownHost { host_key }) => {
                    Msg::Trust(id, host_key, false)
                }
                CoreError::HostKey(ConnectOutcome::HostKeyChanged { host_key }) => {
                    Msg::Trust(id, host_key, true)
                }
                e => Msg::Failed(id, e.to_string()),
            });
        }
    }
    pub async fn reveal(&self, id: &str) -> Result<(String, Option<String>), String> {
        let result = consent::verify("Rusth 需要验证你的 Windows 身份，才能显示已保存的凭据。")
            .await
            .map_err(|e| {
                if e.cancelled {
                    String::new()
                } else {
                    e.message
                }
            })?;
        let note = match result {
            consent::Consent::Verified => None,
            consent::Consent::Unavailable(s) => Some(format!("{s}，已通过当前用户的 DPAPI 解密")),
        };
        let secret = self
            .vault
            .lock()
            .await
            .reveal_secret(id)
            .map_err(crate::string_error)?;
        Ok((secret.value, note))
    }
    pub async fn list(
        &self,
        id: Id,
        path: String,
        cancel: &sftp::CancelFlag,
    ) -> rusth_core::Result<(String, Vec<RemoteEntry>)> {
        let s = self.sessions.get(&id.to_string()).await?.sftp;
        let canonical = s.canonicalize(&path).await?.to_string();
        let entries = sftp::list_remote_cancellable(&s, &canonical, cancel).await?;
        Ok((canonical, entries))
    }
    pub async fn lookup(&self, id: Id, query: Lookup) -> Option<Suggestions> {
        let ssh = self.sessions.get(&id.to_string()).await.ok()?;
        match query {
            Lookup::Names(query) => {
                let names = ssh.completion_names(&query).await?;
                Some(Suggestions::Names(query, names))
            }
            Lookup::Directory { path, fragment } => {
                let files = DirectoryMatches::read(&ssh.sftp, path, fragment).await?;
                Some(Suggestions::Directory(files))
            }
        }
    }
    pub async fn job(
        &self,
        id: Id,
        op: Job,
        cancel: sftp::CancelFlag,
        tx: Sender<Msg>,
    ) -> anyhow::Result<Completion> {
        let key = id.to_string();
        let ssh = self.sessions.get(&key).await?;
        let s = &ssh.sftp;
        let updates = tx.clone();
        let progress = move |label: String, percent| {
            let _ = updates.try_send(Msg::Progress(id, label, percent));
        };
        Ok(Completion::Finished(match op {
            Job::Mkdir(path) => {
                s.create_dir(path).await?;
                "已新建文件夹".into()
            }
            Job::Rename(old, new) => {
                s.rename(old, new).await?;
                "已重命名".into()
            }
            Job::Chmod(path, mode, old) => {
                sftp::set_remote_permissions(s, &path, mode, old).await?;
                "权限已更新".into()
            }
            Job::Delete(paths, total) => {
                let mut removed = 0;
                for path in paths {
                    let result = sftp::delete_remote_tree(s, &path, None, &cancel, |p| {
                        let done = removed + p.removed;
                        progress(
                            format!("删除中  {done}/{total}  {}", p.current),
                            (total > 0).then(|| percent(done as u64, total as u64)),
                        )
                    })
                    .await
                    .map_err(|e| anyhow::anyhow!("删除 {path} 失败，已删除 {removed} 项：{e}"))?;
                    removed += result.removed;
                    if result.cancelled {
                        return Ok(Completion::Cancelled(format!(
                            "已取消，已删除 {removed} 项"
                        )));
                    }
                }
                format!("已删除 {removed} 项")
            }
            Job::Upload(items) => {
                let r = sftp::upload_batch(s, &items, &cancel, move |p| {
                    let (text, value) = transfer_status(
                        "上传",
                        p.file_index,
                        p.file_count,
                        &p.file_name,
                        p.transferred,
                        p.total,
                    );
                    progress(text, value)
                })
                .await?;
                if r.cancelled {
                    return Ok(Completion::Cancelled(format!(
                        "已取消，已上传 {} 个文件",
                        r.file_count
                    )));
                }
                if r.skipped > 0 {
                    format!(
                        "已上传 {} 个文件，跳过 {} 个 Windows 设备名条目",
                        r.file_count, r.skipped
                    )
                } else {
                    format!("已上传 {} 个文件", r.file_count)
                }
            }
            Job::Download(items) => {
                let r = sftp::download_batch_with_summary(s, &items, &cancel, move |p| {
                    let (text, value) = transfer_status(
                        "下载",
                        p.file_index,
                        p.file_count,
                        &p.file_name,
                        p.transferred,
                        p.total,
                    );
                    progress(text, value)
                })
                .await?;
                if r.cancelled {
                    return Ok(Completion::Cancelled(format!(
                        "已取消，已下载 {} 个文件",
                        r.file_count
                    )));
                }
                format!("已下载 {} 个文件", r.file_count)
            }
            Job::Drag(hwnd, entry) => {
                let ok = virtual_drag::start(
                    hwnd,
                    s.clone(),
                    entry,
                    Arc::new(move || progress("正在下载到本地…".into(), None)),
                )
                .await
                .map_err(anyhow::Error::msg)?;
                if ok {
                    "已复制到本地".into()
                } else {
                    return Ok(Completion::Cancelled(String::new()));
                }
            }
            Job::Open(path, choose) => {
                let name = path.rsplit('/').next().unwrap_or_default().to_owned();
                let mut last_update: Option<Instant> = None;
                let result = local_edits::open_remote_locally(
                    &self.local_edits,
                    &key,
                    s,
                    path,
                    &cancel,
                    |p| {
                        if p.transferred != p.total
                            && last_update.is_some_and(|t| t.elapsed() < Duration::from_millis(100))
                        {
                            return;
                        }
                        last_update = Some(Instant::now());
                        let done = format_size(p.transferred);
                        if p.total > 0 {
                            let value = percent(p.transferred, p.total);
                            progress(
                                format!(
                                    "正在打开 {value}% · {done} / {}  {name}",
                                    format_size(p.total)
                                ),
                                Some(value),
                            );
                        } else {
                            progress(format!("已下载 {done} · {name}"), None);
                        }
                    },
                    async move |path| {
                        // The UI resolves any last cancel click before handing off to Windows.
                        let (ready, proceed) = tokio::sync::oneshot::channel();
                        tx.try_send(Msg::OpenReady(id, ready))
                            .map_err(|_| CoreError::Cancelled)?;
                        proceed.await.map_err(|_| CoreError::Cancelled)?;
                        local_edits::launch(path, choose)
                            .await
                            .map_err(CoreError::Channel)
                    },
                )
                .await;
                if matches!(result, Err(CoreError::Cancelled)) {
                    return Ok(Completion::Cancelled("已取消打开文件".into()));
                }
                result?;
                String::new()
            }
            Job::Return(path) => {
                local_edits::upload_local_edit(self, key, path)
                    .await
                    .map_err(anyhow::Error::msg)?;
                "更改已上传".into()
            }
            Job::Discard(path) => {
                local_edits::discard_local_edit(self, key, path)
                    .await
                    .map_err(anyhow::Error::msg)?;
                "已放弃本地更改".into()
            }
        }))
    }
}
fn transfer_status(
    verb: &str,
    index: usize,
    count: usize,
    name: &str,
    done: u64,
    total: u64,
) -> (String, Option<u64>) {
    if total == 0 {
        return (
            format!("{verb} {index}/{count} · {}  {name}", format_size(done)),
            None,
        );
    }
    let value = percent(done, total);
    (
        format!("{verb} {index}/{count} · {value}%  {name}"),
        Some(value),
    )
}

fn percent(x: u64, n: u64) -> u64 {
    x.saturating_mul(100).checked_div(n).unwrap_or(0).min(100)
}

pub fn format_size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut x = n as f64;
    let mut u = "KB";
    for unit in ["KB", "MB", "GB", "TB"] {
        x /= 1024.;
        u = unit;
        if x < 1024. {
            break;
        }
    }
    format!("{x:.1} {u}")
}

#[cfg(test)]
mod tests {
    use super::transfer_status;

    #[test]
    fn transfer_status_only_reports_known_percentages() {
        assert_eq!(
            transfer_status("上传", 1, 2, "a", 36, 100),
            ("上传 1/2 · 36%  a".into(), Some(36))
        );
        assert_eq!(
            transfer_status("下载", 2, 3, "b", 1024, 0),
            ("下载 2/3 · 1.0 KB  b".into(), None)
        );
    }
}
