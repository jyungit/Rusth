use crate::model::*;
use base64::Engine;
use russh::keys::PublicKeyOrCertificate;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct HostKeyFile(HashMap<String, String>);

#[derive(Debug, Clone, Copy, PartialEq)]
enum HostKeyStatus {
    Accepted,
    Unknown,
    Changed,
}

pub struct KnownHosts {
    path: PathBuf,
    keys: Mutex<HashMap<String, String>>,
    approved_fingerprint: Option<String>,
    observed: Mutex<Option<HostKeyInfo>>,
    status: Mutex<Option<HostKeyStatus>>,
}

impl KnownHosts {
    pub fn open_default() -> Result<Self> {
        let path = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Rusth")
            .join("known_hosts.json");
        Self::open(path)
    }

    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let keys = Self::read_keys(&path)?;
        Ok(Self {
            path,
            keys: Mutex::new(keys),
            approved_fingerprint: None,
            observed: Mutex::new(None),
            status: Mutex::new(None),
        })
    }

    fn read_keys(path: &Path) -> Result<HashMap<String, String>> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice::<HostKeyFile>(&bytes)?.0),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn approving_host_key(mut self, fingerprint: Option<String>) -> Self {
        self.approved_fingerprint = fingerprint;
        self
    }

    pub fn observed(&self) -> HostKeyInfo {
        self.observed
            .lock()
            .unwrap()
            .clone()
            .expect("SSH always provides a host key before this is called")
    }

    pub fn outcome(&self) -> ConnectOutcome {
        let info = self.observed();
        match self
            .status
            .lock()
            .unwrap()
            .unwrap_or(HostKeyStatus::Unknown)
        {
            HostKeyStatus::Changed => ConnectOutcome::HostKeyChanged { host_key: info },
            _ => ConnectOutcome::UnknownHost { host_key: info },
        }
    }

    fn verify(&self, host: &str, port: u16, key: &PublicKeyOrCertificate) -> Result<bool> {
        let public_key = key.public_key();
        let key_bytes = public_key
            .to_bytes()
            .map_err(|error| CoreError::Channel(format!("无法编码 SSH 主机密钥：{error}")))?;
        let digest = Sha256::digest(key_bytes);
        let fingerprint = format!(
            "SHA256:{}",
            base64::engine::general_purpose::STANDARD.encode(digest)
        );
        let algorithm = public_key.algorithm().as_str().to_string();
        let id = host_id(host, port);
        let saved = self.keys.lock().unwrap().get(&id).cloned();
        let old_fingerprint = saved
            .as_ref()
            .and_then(|value| value.split_whitespace().nth(1))
            .map(str::to_string);
        let info = HostKeyInfo {
            host: host.into(),
            port,
            algorithm: algorithm.clone(),
            fingerprint: fingerprint.clone(),
            old_fingerprint,
        };
        *self.observed.lock().unwrap() = Some(info);
        let value = format!("{algorithm} {fingerprint}");
        if saved.as_ref() != Some(&value) {
            if self.approved_fingerprint.as_deref() != Some(&fingerprint) {
                *self.status.lock().unwrap() =
                    Some(if saved.is_some() || self.approved_fingerprint.is_some() {
                        HostKeyStatus::Changed
                    } else {
                        HostKeyStatus::Unknown
                    });
                return Ok(false);
            }
            self.remember(&id, saved.as_deref(), &value)
                .map_err(|error| CoreError::Channel(format!("无法保存 SSH 主机密钥：{error}")))?;
        }
        *self.status.lock().unwrap() = Some(HostKeyStatus::Accepted);
        Ok(true)
    }

    fn remember(&self, id: &str, previous: Option<&str>, value: &str) -> Result<()> {
        // The desktop holds the profile lock. Concurrent logins in this process
        // still have independent snapshots, so serialize the entire read/merge/write.
        static WRITE: Mutex<()> = Mutex::new(());
        let _writer = WRITE.lock().unwrap();
        let mut latest = Self::read_keys(&self.path)?;
        let current = latest.get(id).map(String::as_str);
        if current != Some(value) {
            if current != previous {
                return Err(CoreError::Channel(
                    "此主机的指纹记录已更改，请重新连接并核对".into(),
                ));
            }
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            latest.insert(id.into(), value.into());
            let temporary = self.path.with_extension("json.tmp");
            std::fs::write(&temporary, serde_json::to_vec(&latest)?)?;
            std::fs::rename(temporary, &self.path)?;
        }
        *self.keys.lock().unwrap() = latest;
        Ok(())
    }
}

pub fn host_id(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_host_approvals_merge_and_reject_stale_replacements() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts.json");
        let a = KnownHosts::open(&path).unwrap();
        let b = KnownHosts::open(&path).unwrap();
        let stale = KnownHosts::open(&path).unwrap();
        a.remember("a:22", None, "key-a").unwrap();
        b.remember("b:22", None, "key-b").unwrap();
        assert!(stale.remember("a:22", None, "other").is_err());
        let saved = KnownHosts::read_keys(&path).unwrap();
        assert_eq!(saved["a:22"], "key-a");
        assert_eq!(saved["b:22"], "key-b");
    }

    #[test]
    fn changed_host_key_requires_exact_fingerprint_approval() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("known-hosts.json");
        std::fs::write(&path, r#"{"example.test:22":"ssh-ed25519 SHA256:old"}"#).unwrap();
        let private =
            russh::keys::PrivateKey::random(&mut rand10::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap();
        let key = PublicKeyOrCertificate::PublicKey {
            key: private.public_key().clone(),
            hash_alg: None,
        };
        let original = std::fs::read(&path).unwrap();

        let rejected = KnownHosts::open(&path).unwrap();
        assert!(!rejected.verify("example.test", 22, &key).unwrap());
        assert!(matches!(
            rejected.outcome(),
            ConnectOutcome::HostKeyChanged { .. }
        ));
        assert_eq!(
            rejected.observed().old_fingerprint.as_deref(),
            Some("SHA256:old")
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let approved = KnownHosts::open(&path)
            .unwrap()
            .approving_host_key(Some("SHA256:wrong".into()));
        assert!(!approved.verify("example.test", 22, &key).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let fingerprint = rejected.observed().fingerprint;
        let accepted = KnownHosts::open(&path)
            .unwrap()
            .approving_host_key(Some(fingerprint));
        assert!(accepted.verify("example.test", 22, &key).unwrap());
        assert_ne!(std::fs::read(&path).unwrap(), original);
    }
}

pub struct ClientHandler {
    host: String,
    port: u16,
    event_hook: Arc<dyn Fn(SessionEvent) + Send + Sync>,
    known_hosts: Arc<KnownHosts>,
    terminal_channel: Arc<Mutex<Option<russh::ChannelId>>>,
}

impl ClientHandler {
    pub fn new(
        host: String,
        port: u16,
        event_hook: Arc<dyn Fn(SessionEvent) + Send + Sync>,
        known_hosts: Arc<KnownHosts>,
        terminal_channel: Arc<Mutex<Option<russh::ChannelId>>>,
    ) -> Self {
        Self {
            host,
            port,
            event_hook,
            known_hosts,
            terminal_channel,
        }
    }
}

impl russh::client::Handler for ClientHandler {
    type Error = CoreError;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        (self.event_hook)(SessionEvent::Stage {
            stage: ConnectionStage::TransportConnected,
        });
        let accepted = self.known_hosts.verify(&self.host, self.port, key)?;
        if accepted {
            (self.event_hook)(SessionEvent::Stage {
                stage: ConnectionStage::HostKeyVerified,
            });
        }
        Ok(accepted)
    }

    // russh 0.67 handles rekeys separately. Keep the existing known-hosts
    // approval policy instead of silently changing how key rotation is handled.
    async fn check_server_key_rekey(
        &mut self,
        key: russh::client::RekeyServerKey<'_>,
    ) -> Result<bool> {
        let accepted = self
            .known_hosts
            .verify(&self.host, self.port, key.presented)?;
        if accepted {
            (self.event_hook)(SessionEvent::Stage {
                stage: ConnectionStage::HostKeyVerified,
            });
        }
        Ok(accepted)
    }

    async fn data(
        &mut self,
        channel: russh::ChannelId,
        data: &[u8],
        _session: &mut russh::client::Session,
    ) -> Result<()> {
        if *self.terminal_channel.lock().unwrap() != Some(channel) {
            return Ok(());
        }
        let event = SessionEvent::Output {
            data: data.to_vec(),
        };
        (self.event_hook)(event);
        Ok(())
    }

    async fn extended_data(
        &mut self,
        channel: russh::ChannelId,
        _ext: u32,
        data: &[u8],
        _session: &mut russh::client::Session,
    ) -> Result<()> {
        if *self.terminal_channel.lock().unwrap() != Some(channel) {
            return Ok(());
        }
        let event = SessionEvent::Output {
            data: data.to_vec(),
        };
        (self.event_hook)(event);
        Ok(())
    }

    async fn exit_status(
        &mut self,
        channel: russh::ChannelId,
        exit_status: u32,
        _session: &mut russh::client::Session,
    ) -> Result<()> {
        if *self.terminal_channel.lock().unwrap() != Some(channel) {
            return Ok(());
        }
        let event = SessionEvent::Exit { code: exit_status };
        (self.event_hook)(event);
        Ok(())
    }
}

pub(crate) enum TerminalCommand {
    Data(Vec<u8>),
    Resize { columns: u32, rows: u32 },
}

#[derive(Clone)]
pub struct SshSession {
    pub handle: Arc<russh::client::Handle<ClientHandler>>,
    pub sftp: Arc<russh_sftp::client::SftpSession>,
    pub host_fingerprint: String,
    input: tokio::sync::mpsc::Sender<TerminalCommand>,
    close_watcher: tokio::task::AbortHandle,
}

/// Explicit, read-only lookups. No interactive command line or fragment is
/// ever interpreted by an exec channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameQuery {
    GitBranches(String),
    Containers { running: bool },
    Services { user: bool },
}

fn shell_startup() -> String {
    let script = include_str!("shell/start.sh")
        .replace("@BASH@", include_str!("shell/init.bash"))
        .replace("@ZSH@", include_str!("shell/init.zsh"))
        .replace("\r\n", "\n");
    format!("exec sh -c '{}'", script.replace('\'', "'\\''"))
}

pub(crate) async fn request_accepted(channel: &mut russh::Channel<russh::client::Msg>) -> bool {
    // OpenSSH may adjust the initial window before acknowledging exec.
    while let Some(msg) = channel.wait().await {
        match msg {
            russh::ChannelMsg::Success => return true,
            russh::ChannelMsg::Failure | russh::ChannelMsg::Close | russh::ChannelMsg::Eof => {
                return false
            }
            _ => continue,
        }
    }
    false
}

/// A fresh Bash shell with per-command markers for the Agent terminal.
pub fn agent_shell(nonce: uuid::Uuid) -> String {
    // PS0 is expanded after reading a complete command, before execution.
    // PROMPT_COMMAND captures $? before the next interactive prompt.
    format!(
        r#"env HISTFILE=/dev/null 'PS1=\u@\h:\w\$ ' 'PS0=\e]777;{nonce};C\a' 'PROMPT_COMMAND=printf "\033]777;{nonce};D;%d\007" "$?"' bash --noprofile --norc -i"#
    )
}

/// Secondary PTYs own their channel reader. ClientHandler only forwards the
/// primary terminal, so these bytes never reach the user's original tab.
pub struct AgentPty(russh::Channel<russh::client::Msg>);

impl SshSession {
    pub async fn agent_pty(&self, nonce: uuid::Uuid) -> Result<AgentPty> {
        let mut ch = self.handle.channel_open_session().await?;
        ch.request_pty(true, "xterm-256color", 100, 30, 0, 0, &[])
            .await?;
        if !matches!(ch.wait().await, Some(russh::ChannelMsg::Success)) {
            let _ = ch.close().await;
            return Err(CoreError::Channel("服务器拒绝了独立 PTY".into()));
        }
        ch.exec(true, format!("exec {}", agent_shell(nonce)))
            .await?;
        Ok(AgentPty(ch))
    }
}

impl AgentPty {
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>> {
        use russh::ChannelMsg;
        loop {
            match self.0.wait().await {
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    return Ok(Some(data.to_vec()))
                }
                Some(ChannelMsg::Failure) => {
                    return Err(CoreError::Channel("服务器拒绝启动 Agent Shell".into()))
                }
                Some(
                    ChannelMsg::Close
                    | ChannelMsg::Eof
                    | ChannelMsg::ExitStatus { .. }
                    | ChannelMsg::ExitSignal { .. },
                )
                | None => return Ok(None),
                _ => (),
            }
        }
    }
    pub async fn write(&self, data: Vec<u8>) -> Result<()> {
        self.0.data_bytes(data).await?;
        Ok(())
    }
    pub async fn resize(&self, columns: u32, rows: u32) -> Result<()> {
        self.0.window_change(columns, rows, 0, 0).await?;
        Ok(())
    }
    pub async fn close(&self) {
        let _ = self.0.close().await;
    }
}

/// 逐把试私钥。`skip_unloadable` 给“没指名私钥、按 ~/.ssh 默认身份来”那一路：
/// 列表里读不了的那把（格式不认识、没权限）跳过接着试下一把，不该拉爆整次连接；
/// 用户明确填了路径时读不了就直接报错——那个原因才是他要看的。
/// 一把都没能加载时回传最后一次的加载错误，而不是含糊的「身份验证失败」。
async fn authenticate_with_identities(
    session: &mut russh::client::Handle<ClientHandler>,
    username: &str,
    paths: &[PathBuf],
    passphrase: Option<&str>,
    skip_unloadable: bool,
) -> Result<bool> {
    let hash = session.best_supported_rsa_hash().await?.flatten();
    let mut attempted = false;
    let mut load_error: Option<CoreError> = None;
    for path in paths {
        let key = match russh::keys::load_secret_key(path, passphrase) {
            Ok(key) => key,
            Err(error) => {
                if !skip_unloadable {
                    return Err(error.into());
                }
                load_error = Some(error.into());
                continue;
            }
        };
        attempted = true;
        let outcome = session
            .authenticate_publickey(
                username,
                russh::keys::PrivateKeyWithHashAlg::new(Arc::new(key), hash),
            )
            .await?;
        if outcome.success() {
            return Ok(true);
        }
    }
    if let Some(error) = load_error.filter(|_| !attempted) {
        return Err(error);
    }
    Ok(false)
}

impl SshSession {
    pub async fn connect(
        host: String,
        port: u16,
        username: String,
        credentials: Credentials,
        approved_host_key: Option<String>,
        event_hook: Arc<dyn Fn(SessionEvent) + Send + Sync>,
    ) -> Result<Self> {
        let known_hosts =
            Arc::new(KnownHosts::open_default()?.approving_host_key(approved_host_key));
        Self::connect_with_known_hosts(host, port, username, credentials, known_hosts, event_hook)
            .await
    }

    pub async fn connect_with_known_hosts(
        host: String,
        port: u16,
        username: String,
        credentials: Credentials,
        known_hosts: Arc<KnownHosts>,
        event_hook: Arc<dyn Fn(SessionEvent) + Send + Sync>,
    ) -> Result<Self> {
        Self::connect_with_shell(
            host,
            port,
            username,
            credentials,
            known_hosts,
            ShellIntegration::Detect,
            event_hook,
        )
        .await
    }

    pub async fn connect_with_shell(
        host: String,
        port: u16,
        username: String,
        credentials: Credentials,
        known_hosts: Arc<KnownHosts>,
        integration: ShellIntegration,
        event_hook: Arc<dyn Fn(SessionEvent) + Send + Sync>,
    ) -> Result<Self> {
        let terminal_channel = Arc::new(Mutex::new(None));
        let handler = ClientHandler::new(
            host.clone(),
            port,
            event_hook.clone(),
            known_hosts.clone(),
            terminal_channel.clone(),
        );
        // An idle shell is silent by design, so silence must never close the
        // session: keepalives hold NAT mappings open, and only unanswered ones
        // (keepalive_max consecutive) count as a dead server.
        let mut config = russh::client::Config::default();
        config.keepalive_interval = Some(std::time::Duration::from_secs(60));
        config.keepalive_max = 3;
        let config = Arc::new(config);
        let connect = russh::client::connect(config, (host.as_str(), port), handler);
        let mut session =
            match tokio::time::timeout(std::time::Duration::from_secs(20), connect).await {
                Ok(result) => match result {
                    Ok(session) => session,
                    Err(CoreError::Ssh(russh::Error::UnknownKey)) => {
                        return Err(CoreError::HostKey(known_hosts.outcome()));
                    }
                    Err(error) => return Err(error),
                },
                Err(_) => return Err(CoreError::Channel("SSH 连接在 20 秒后超时".into())),
            };

        (event_hook)(SessionEvent::Stage {
            stage: ConnectionStage::AuthenticationStarted,
        });
        let authenticated = match credentials {
            Credentials::Password(password) => session
                .authenticate_password(username, password)
                .await?
                .success(),
            Credentials::PrivateKey { path, passphrase } => {
                authenticate_with_identities(
                    &mut session,
                    &username,
                    std::slice::from_ref(&path),
                    passphrase.as_deref(),
                    false,
                )
                .await?
            }
            Credentials::DefaultIdentities { paths, passphrase } => {
                authenticate_with_identities(
                    &mut session,
                    &username,
                    &paths,
                    passphrase.as_deref(),
                    true,
                )
                .await?
            }
        };
        if !authenticated {
            return Err(CoreError::AuthenticationFailed);
        }
        (event_hook)(SessionEvent::Stage {
            stage: ConnectionStage::AuthenticationCompleted,
        });

        let handle = Arc::new(session);
        let mut channel = handle.channel_open_session().await?;
        *terminal_channel.lock().unwrap() = Some(channel.id());
        channel
            .request_pty(true, "xterm-256color", 100, 30, 0, 0, &[])
            .await?;
        if integration == ShellIntegration::Auto {
            // Never type setup commands into a live PTY (it may be reading a password).
            // Only start the wrapper after the PTY is accepted. An exec refusal
            // leaves the server free to close the channel, so retry on a fresh one.
            let accepted = tokio::time::timeout(Duration::from_secs(15), async {
                if !request_accepted(&mut channel).await {
                    return Ok::<_, russh::Error>(false);
                }
                channel.exec(true, shell_startup()).await?;
                Ok(request_accepted(&mut channel).await)
            })
            .await
            .map_err(|_| CoreError::Channel("Shell 集成启动超时，请改用「仅检测」重试".into()))??;
            if !accepted {
                *terminal_channel.lock().unwrap() = None;
                let _ = channel.close().await;
                channel = handle.channel_open_session().await?;
                *terminal_channel.lock().unwrap() = Some(channel.id());
                channel
                    .request_pty(true, "xterm-256color", 100, 30, 0, 0, &[])
                    .await?;
                channel.request_shell(true).await?;
            }
        } else {
            channel.request_shell(true).await?;
        }
        let (incoming, terminal_writer) = channel.split();
        // ClientHandler already forwards PTY output and exit status. russh also
        // queues each message for this reader before calling the handler. Keeping
        // an unread receiver alive would stall the entire SSH connection when full.
        drop(incoming);
        let (input, mut receiver) = tokio::sync::mpsc::channel::<TerminalCommand>(64);
        let writer_hook = event_hook.clone();
        tokio::spawn(async move {
            while let Some(command) = receiver.recv().await {
                let result = match command {
                    TerminalCommand::Data(data) => terminal_writer.data(data.as_slice()).await,
                    TerminalCommand::Resize { columns, rows } => {
                        terminal_writer.window_change(columns, rows, 0, 0).await
                    }
                };
                if let Err(error) = result {
                    (writer_hook)(SessionEvent::Error {
                        message: format!("终端写入失败：{error}"),
                    });
                    break;
                }
            }
        });

        let sftp_channel = handle.channel_open_session().await?;
        sftp_channel.request_subsystem(true, "sftp").await?;
        let sftp =
            Arc::new(russh_sftp::client::SftpSession::new(sftp_channel.into_stream()).await?);
        (event_hook)(SessionEvent::Stage {
            stage: ConnectionStage::SessionReady,
        });

        let watch_handle = handle.clone();
        let close_watcher = tokio::spawn(async move {
            while !watch_handle.is_closed() {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            (event_hook)(SessionEvent::Error {
                message: "SSH 连接已关闭".into(),
            });
        })
        .abort_handle();

        Ok(Self {
            handle,
            close_watcher,
            sftp,
            host_fingerprint: known_hosts.observed().fingerprint,
            input,
        })
    }

    pub async fn write(&self, data: Vec<u8>) -> Result<()> {
        self.input
            .send(TerminalCommand::Data(data))
            .await
            .map_err(|_| CoreError::Channel("终端输入通道已关闭".into()))
    }

    pub async fn resize(&self, columns: u32, rows: u32) -> Result<()> {
        self.input
            .send(TerminalCommand::Resize { columns, rows })
            .await
            .map_err(|_| CoreError::Channel("终端输入通道已关闭".into()))
    }

    pub async fn remote_owner_name(&self, uid: u32) -> Option<String> {
        self.lookup_account_name("passwd", uid).await
    }

    pub async fn remote_group_name(&self, gid: u32) -> Option<String> {
        self.lookup_account_name("group", gid).await
    }

    /// Query the remote account database on a separate channel from the terminal.
    async fn lookup_account_name(&self, database: &str, id: u32) -> Option<String> {
        let command = format!("getent {database} {id} | cut -d: -f1,3");
        self.read_lookup(&command, None, 4096, 2)
            .await?
            .lines()
            .find_map(|line| {
                let (name, found_id) = line.split_once(':')?;
                (found_id.parse::<u32>().ok()? == id
                    && !name.is_empty()
                    && !name.chars().any(char::is_control))
                .then(|| name.to_owned())
            })
    }

    pub async fn completion_names(&self, query: &NameQuery) -> Option<Vec<String>> {
        let mut stdin = None;
        let command = match query {
            NameQuery::GitBranches(dir) => {
                if !dir.starts_with('/') || dir.len() > 4096 || dir.chars().any(char::is_control) {
                    return None;
                }
                // Supply the directory as data, even when it contains shell syntax.
                stdin = Some(format!("{dir}\n"));
                r#"sh -c 'IFS= read -r dir && git --no-pager -C "$dir" for-each-ref --format="%(refname:short)" refs/heads/'"#
            }
            NameQuery::Containers { running: true } => "docker ps --format '{{.Names}}'",
            NameQuery::Containers { running: false } => "docker ps -a --format '{{.Names}}'",
            NameQuery::Services { user: true } => "systemctl --user list-unit-files --type=service --no-pager --no-legend --plain --no-ask-password",
            NameQuery::Services { user: false } => "systemctl list-unit-files --type=service --no-pager --no-legend --plain --no-ask-password",
        };
        let output = self
            .read_lookup(command, stdin.as_deref(), 256 * 1024, 5)
            .await?;
        Some(
            output
                .lines()
                .filter_map(|line| {
                    let name = match query {
                        NameQuery::Services { .. } => {
                            let unit = line.split_ascii_whitespace().next()?;
                            if !unit.ends_with(".service") {
                                return None;
                            }
                            unit
                        }
                        _ => line,
                    };
                    (!name.is_empty()
                        && name.len() <= 255
                        && !name.starts_with('-')
                        && name
                            .chars()
                            .all(|c| c.is_alphanumeric() || "-_./+@".contains(c)))
                    .then(|| name.to_owned())
                })
                .take(4096)
                .collect(),
        )
    }

    async fn read_lookup(
        &self,
        command: &str,
        stdin: Option<&str>,
        limit: usize,
        seconds: u64,
    ) -> Option<String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        let mut channel = tokio::time::timeout_at(deadline, self.handle.channel_open_session())
            .await
            .ok()?
            .ok()?;
        let result = tokio::time::timeout_at(deadline, async {
            channel.exec(true, command).await.ok()?;
            if let Some(data) = stdin {
                if !request_accepted(&mut channel).await {
                    return None;
                }
                channel.data(data.as_bytes()).await.ok()?;
                channel.eof().await.ok()?;
            }
            let mut output = Vec::new();
            let mut succeeded = false;
            while let Some(message) = channel.wait().await {
                match message {
                    russh::ChannelMsg::Data { data } => {
                        if output.len() + data.len() > limit {
                            return None;
                        }
                        output.extend_from_slice(&data);
                    }
                    russh::ChannelMsg::ExitStatus { exit_status: 0 } => succeeded = true,
                    russh::ChannelMsg::Failure | russh::ChannelMsg::ExitStatus { .. } => {
                        return None
                    }
                    russh::ChannelMsg::Close => break,
                    _ => {}
                }
            }
            if !succeeded {
                return None;
            }
            String::from_utf8(output).ok()
        })
        .await
        .ok()
        .flatten();
        let _ = tokio::time::timeout(Duration::from_millis(100), channel.close()).await;
        result
    }

    pub async fn disconnect(&self) -> Result<()> {
        self.close_watcher.abort();
        self.handle
            .disconnect(
                russh::Disconnect::ByApplication,
                "Rusth 已关闭会话",
                "zh-CN",
            )
            .await?;
        Ok(())
    }
}

pub struct Sessions {
    sessions: tokio::sync::Mutex<HashMap<String, SshSession>>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            sessions: tokio::sync::Mutex::new(HashMap::new()),
        }
    }
}

impl Sessions {
    pub async fn insert(&self, id: String, session: SshSession) {
        self.sessions.lock().await.insert(id, session);
    }

    pub async fn get(&self, id: &str) -> Result<SshSession> {
        let sessions = self.sessions.lock().await;
        let session = sessions.get(id).ok_or(CoreError::SessionNotFound)?;
        Ok(session.clone())
    }

    pub async fn remove(&self, id: &str) -> Result<()> {
        let session = self
            .sessions
            .lock()
            .await
            .remove(id)
            .ok_or(CoreError::SessionNotFound)?;
        session.disconnect().await
    }

    pub async fn ids(&self) -> Vec<String> {
        self.sessions.lock().await.keys().cloned().collect()
    }

    pub async fn disconnect_all(&self) {
        for id in self.ids().await {
            let _ = self.remove(&id).await;
        }
    }
}
