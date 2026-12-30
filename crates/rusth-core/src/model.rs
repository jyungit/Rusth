use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Ssh(#[from] russh::Error),
    #[error("{0}")]
    Sftp(#[from] russh_sftp::client::error::Error),
    #[error("{0}")]
    RusshKey(#[from] russh::keys::Error),
    #[error("{0}")]
    Base64(#[from] base64::DecodeError),
    #[error("SSH 主机密钥需要验证")]
    HostKey(ConnectOutcome),
    #[error("{0}")]
    Channel(String),
    #[error("会话不存在或已断开")]
    SessionNotFound,
    #[error("已取消")]
    Cancelled,
    #[error("此连接需要已保存的密码")]
    MissingPassword,
    #[error("此连接没有可显示的已保存凭据")]
    MissingSavedSecret,
    #[error("SSH 身份验证失败")]
    AuthenticationFailed,
    #[error("需要私钥路径：~/.ssh 里也没找到 id_ed25519 / id_ecdsa / id_rsa")]
    MissingKeyPath,
    #[error("当前平台不支持安全凭据存储")]
    UnsupportedCredentialStorage,
    #[error("Windows DPAPI 操作失败：{0}")]
    Dpapi(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum AuthMethod {
    Password,
    PrivateKey,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ShellIntegration {
    Off,
    #[default]
    Detect,
    Auto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInput {
    pub id: Option<String>,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: AuthMethod,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default)]
    pub save_secret: bool,
    #[serde(default)]
    pub shell_integration: ShellIntegration,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: AuthMethod,
    pub has_saved_secret: bool,
    #[serde(default)]
    pub shell_integration: ShellIntegration,
    pub key_path: Option<String>,
    pub updated_at: String,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct StoredCredential {
    pub(crate) password: Option<String>,
    pub(crate) key_path: Option<String>,
    pub(crate) passphrase: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredConnection {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) auth_method: AuthMethod,
    #[serde(default)]
    pub(crate) key_path: Option<String>,
    pub(crate) credential: Option<String>,
    #[serde(default)]
    pub(crate) shell_integration: ShellIntegration,
    pub(crate) updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct VaultFile {
    #[serde(default)]
    pub(crate) connections: Vec<StoredConnection>,
}

/// 用户在连接表单里点「显示密码」时取回的明文。
///
/// 调用方必须先用系统级身份验证拦住别人，这个结构才会被送到前端。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevealedSecret {
    pub auth_method: AuthMethod,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyInfo {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    #[serde(default)]
    pub old_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ConnectOutcome {
    Connected { session_id: String },
    UnknownHost { host_key: HostKeyInfo },
    HostKeyChanged { host_key: HostKeyInfo },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStage {
    TransportConnected,
    HostKeyVerified,
    AuthenticationStarted,
    AuthenticationCompleted,
    SessionReady,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionEvent {
    Output { data: Vec<u8> },
    Exit { code: u32 },
    Error { message: String },
    Stage { stage: ConnectionStage },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteEntryKind {
    Directory,
    File,
    Symlink,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub kind: RemoteEntryKind,
    /// The entry is a link; `kind` already describes the target it points at.
    pub is_symlink: bool,
    pub size: u64,
    pub modified_at: Option<String>,
    pub permissions: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProperties {
    pub kind: RemoteEntryKind,
    pub size: Option<u64>,
    pub modified_at: Option<String>,
    pub accessed_at: Option<String>,
    pub owner: Option<String>,
    pub uid: Option<u32>,
    pub group: Option<String>,
    pub gid: Option<u32>,
    pub permissions: Option<String>,
    pub mode: Option<u32>,
    pub link_target: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferKind {
    Upload,
    Download,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgress {
    pub transfer_id: String,
    pub kind: TransferKind,
    pub file_name: String,
    pub transferred: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadItem {
    pub local_path: String,
    pub remote_path: String,
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadBatchResult {
    pub file_count: usize,
    /// Windows device entries that could not be opened as regular files.
    pub skipped: usize,
    pub total_bytes: u64,
    /// The user pressed 取消 before the batch ran out. `fileCount` and
    /// `totalBytes` then describe only what crossed whole; the half-written
    /// remote file was removed again.
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadBatchProgress {
    pub file_name: String,
    pub file_index: usize,
    pub file_count: usize,
    pub transferred: u64,
    pub total: u64,
}

/// One update from a recursive delete. A directory walk is one SFTP round trip
/// per entry, so a big folder takes minutes and has to say so while it runs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProgress {
    /// The path the delete was asked for, so a listener can tell its own walk
    /// apart from one another pane started on the same session.
    pub root: String,
    /// Name of the entry that went last; the line the walk is busy with.
    pub current: String,
    pub removed: usize,
    /// How many entries the walk has to remove, or 0 when nobody counted — the
    /// bar then has no percentage to show.
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    /// Entries actually removed. `cancelled` means the rest of the tree is
    /// still on the server, so this is a partial count.
    pub removed: usize,
    /// The user pressed 取消 mid-walk.
    pub cancelled: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    pub remote_path: String,
    pub local_path: String,
    pub overwrite: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadBatchResult {
    pub file_count: usize,
    pub total_bytes: u64,
    /// On cancellation the counts include only files published at the destination.
    pub cancelled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadBatchProgress {
    pub file_name: String,
    pub file_index: usize,
    pub file_count: usize,
    pub transferred: u64,
    pub total: u64,
}

#[derive(Debug, Clone)]
pub enum Credentials {
    Password(String),
    PrivateKey {
        path: PathBuf,
        passphrase: Option<String>,
    },
    /// 没指名私钥时按 OpenSSH 客户端的习惯收集出的默认身份（`~/.ssh/id_*`）。
    /// 认证阶段逐把试，一把不被接受就换下一把——跟 `ssh host` 不指定 `-i` 时的行为一致。
    DefaultIdentities {
        paths: Vec<PathBuf>,
        passphrase: Option<String>,
    },
}

pub fn utc_now() -> String {
    chrono_lite_now()
}

fn chrono_lite_now() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("unix:{seconds}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_stage_uses_camel_case_fields() {
        let event = serde_json::to_value(SessionEvent::Stage {
            stage: ConnectionStage::SessionReady,
        })
        .unwrap();
        assert_eq!(event["type"], "stage");
        assert_eq!(event["stage"], "sessionReady");
    }

    #[test]
    fn connect_outcome_uses_camel_case_fields() {
        let unknown = serde_json::to_value(ConnectOutcome::UnknownHost {
            host_key: HostKeyInfo {
                host: "example.test".into(),
                port: 22,
                algorithm: "ssh-ed25519".into(),
                fingerprint: "SHA256:test".into(),
                old_fingerprint: None,
            },
        })
        .unwrap();
        assert_eq!(unknown["status"], "unknownHost");
        assert_eq!(unknown["hostKey"]["host"], "example.test");
        assert!(unknown.get("host_key").is_none());

        let changed = serde_json::to_value(ConnectOutcome::HostKeyChanged {
            host_key: HostKeyInfo {
                host: "example.test".into(),
                port: 22,
                algorithm: "ssh-ed25519".into(),
                fingerprint: "SHA256:new".into(),
                old_fingerprint: Some("SHA256:old".into()),
            },
        })
        .unwrap();
        assert_eq!(changed["hostKey"]["oldFingerprint"], "SHA256:old");

        let connected = serde_json::to_value(ConnectOutcome::Connected {
            session_id: "session-1".into(),
        })
        .unwrap();
        assert_eq!(connected["sessionId"], "session-1");
    }
}
