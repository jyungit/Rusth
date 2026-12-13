use crate::{
    consent,
    local_edits::{self, LocalEdits, PendingLocalEdit},
    virtual_drag,
};
use async_channel::Sender;
use rusth_core::{
    sftp,
    ssh::{KnownHosts, Sessions, SshSession},
    *,
};
use std::result::Result;
use std::{
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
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
pub enum Msg {
    Ssh(Id, SessionEvent),
    Connected(Id, mpsc::UnboundedSender<Input>),
    Trust(Id, HostKeyInfo, bool),
    Failed(Id, String),
    Saved(SaveResult),
    Reveal(String, u64, bool, Result<(String, Option<String>), String>),
    List(Id, u64, Result<(String, Vec<RemoteEntry>), String>),
    ShellPath(Id, u64, u64, Option<String>),
    Edits(Id, Vec<PendingLocalEdit>),
    Progress(Id, String, Option<u64>),
    Done(Id, Result<String, String>),
    Inspect(Id, RemoteEntry, RemoteProperties),
    ConfirmDelete(Id, RemoteEntry, usize, usize),
    Transfer(Id, Job),
    PickKey(u64, String),
    Tick,
    Error(String),
}
#[derive(Clone)]
pub enum Job {
    Mkdir(String),
    Rename(String, String),
    Chmod(String, u32, u32),
    Delete(String, usize),
    Upload(Vec<UploadItem>),
    Download(DownloadItem),
    Drag(usize, RemoteEntry),
    Open(String, bool),
    Return(String),
    Discard(String),
}
impl Job {
    pub fn cancellable(&self) -> bool {
        matches!(self, Self::Upload(_) | Self::Delete(..))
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
            let connecting = SshSession::connect_with_known_hosts(
                c.host.clone(),
                c.port,
                c.username.clone(),
                credentials,
                hosts,
                Arc::new(move |e| {
                    let _ = out.try_send(Msg::Ssh(id, e));
                }),
            );
            let ssh = tokio::select! {
                result = connecting => result?,
                _ = async {
                    while !cancel.load(Ordering::Acquire) {
                        tokio::time::sleep(std::time::Duration::from_millis(75)).await;
                    }
                } => return Ok(()),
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
            if tx.try_send(Msg::Connected(id, input)).is_err() {
                self.disconnect(id).await;
                return Ok(());
            }
            // A single writer preserves ordering of keystrokes, terminal replies and resizes.
            while let Some(event) = rx.recv().await {
                let res = match event {
                    Input::Bytes(bytes) => ssh.write(bytes).await,
                    Input::Size(x, y) => ssh.resize(x, y).await,
                };
                if let Err(e) = res {
                    self.disconnect(id).await;
                    return Err(e);
                }
            }
            self.disconnect(id).await;
            Ok::<_, CoreError>(())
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
    pub async fn list(&self, id: Id, path: String) -> anyhow::Result<(String, Vec<RemoteEntry>)> {
        let s = self.sessions.get(&id.to_string()).await?.sftp;
        let canonical = s.canonicalize(&path).await?.to_string();
        let entries = sftp::list_remote(&s, &canonical).await?;
        Ok((canonical, entries))
    }
    pub async fn job(
        &self,
        id: Id,
        op: Job,
        cancel: sftp::CancelFlag,
        tx: Sender<Msg>,
    ) -> anyhow::Result<String> {
        let key = id.to_string();
        let ssh = self.sessions.get(&key).await?;
        let s = &ssh.sftp;
        let progress = move |label: String, percent| {
            let _ = tx.try_send(Msg::Progress(id, label, percent));
        };
        Ok(match op {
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
            Job::Delete(path, n) => {
                let r = sftp::delete_remote_tree(s, &path, Some(n), &cancel, move |p| {
                    progress(
                        format!("删除中  {}/{}  {}", p.removed, p.total, p.current),
                        (p.total > 0).then(|| percent(p.removed as u64, p.total as u64)),
                    )
                })
                .await?;
                format!(
                    "{}删除 {} 项",
                    if r.cancelled {
                        "已取消，已"
                    } else {
                        "已"
                    },
                    r.removed
                )
            }
            Job::Upload(items) => {
                let r = sftp::upload_batch(s, &items, &cancel, move |p| {
                    let value = percent(p.transferred, p.total);
                    progress(
                        format!(
                            "上传 {}/{} · {value}%  {}",
                            p.file_index, p.file_count, p.file_name
                        ),
                        (p.total > 0).then_some(value),
                    )
                })
                .await?;
                format!(
                    "{} · 已上传 {} 个文件",
                    if r.cancelled {
                        "已取消"
                    } else {
                        "上传完成"
                    },
                    r.file_count
                )
            }
            Job::Download(item) => {
                let r = sftp::download_batch(s, &[item], move |p| {
                    let value = percent(p.transferred, p.total);
                    progress(
                        format!(
                            "下载 {}/{} · {value}%  {}",
                            p.file_index, p.file_count, p.file_name
                        ),
                        (p.total > 0).then_some(value),
                    )
                })
                .await?;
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
                    String::new()
                }
            }
            Job::Open(path, choose) => {
                local_edits::open_remote_locally(self, key, path, Some(choose))
                    .await
                    .map_err(anyhow::Error::msg)?;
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
        })
    }
}
fn percent(x: u64, n: u64) -> u64 {
    x.saturating_mul(100).checked_div(n).unwrap_or(0).min(100)
}
