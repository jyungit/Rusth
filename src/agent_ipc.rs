//! The only data contract shared by the GUI and the stdio bridge.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io, path::Path};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello,
    ListConnections,
    Connect,
    Access {
        source: String,
        connection: String,
        purpose: String,
    },
    Execute {
        command: String,
    },
    ExecuteScript {
        script: String,
    },
    GetOutput {
        #[serde(default)]
        offset: u64,
        #[serde(default)]
        command_id: Option<String>,
    },
    File {
        transfer: FileRequest,
    },
    Status,
    Interrupt,
    Release,
    ForceRelease,
}

pub const UPLOAD_LIMIT: usize = 128 * 1024;
pub const SCRIPT_LIMIT: usize = 64 * 1024;

// The configured client key and the per-session recovery key never leave the
// bridge. Each signature is bound to a fresh server challenge and session.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub session: [u8; 32],
    pub signature: Vec<u8>,
    pub client: Option<([u8; 32], Vec<u8>)>,
}

pub fn challenge(nonce: &[u8; 32], session: &[u8; 32]) -> Vec<u8> {
    [b"Rusth MCP session v1".as_slice(), nonce, session].concat()
}

pub fn valid_script(script: &str) -> bool {
    !script.trim().is_empty()
        && script.len() <= SCRIPT_LIMIT
        && !script
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
}

pub fn valid_local_path(path: &str) -> bool {
    valid_text(path, 4096)
        && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && matches!(path.as_bytes().get(1..3), Some(b":\\") | Some(b":/"))
        && !path[2..].contains(':')
        && path[3..].split(['/', '\\']).all(|component| {
            !component.is_empty()
                && !component.ends_with(['.', ' '])
                && !component.contains(['<', '>', '"', '|', '?', '*'])
        })
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case", deny_unknown_fields)]
pub enum FileRequest {
    RusthTransferStatus {
        transfer_id: String,
    },
    RusthCancelTransfer {
        transfer_id: String,
    },
    LocalUpload {
        path: String,
        local_path: String,
        #[serde(default)]
        overwrite: bool,
    },
    RusthUploadDirectory {
        path: String,
        local_path: String,
        #[serde(default)]
        overwrite: bool,
    },
    RusthDownloadFile {
        path: String,
        local_path: String,
        #[serde(default)]
        overwrite: bool,
    },
    RusthListDirectory {
        path: String,
        #[serde(default)]
        offset: usize,
    },
    RusthFileInfo {
        path: String,
    },
    RusthReadFile {
        path: String,
        #[serde(default)]
        offset: u64,
    },
    RusthUploadFile {
        path: String,
        content: String,
        #[serde(default)]
        encoding: Encoding,
        #[serde(default)]
        overwrite: bool,
    },
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encoding {
    #[default]
    Utf8,
    Base64,
}

impl FileRequest {
    pub fn validate(&self) -> bool {
        let path = match self {
            Self::RusthTransferStatus { transfer_id }
            | Self::RusthCancelTransfer { transfer_id } => {
                return uuid::Uuid::parse_str(transfer_id).is_ok()
            }
            Self::LocalUpload {
                path, local_path, ..
            }
            | Self::RusthDownloadFile {
                path, local_path, ..
            }
            | Self::RusthUploadDirectory {
                path, local_path, ..
            } if valid_local_path(local_path) => path,
            Self::RusthListDirectory { path, .. } | Self::RusthFileInfo { path } => {
                return path.starts_with('/') && valid_text(path, 4096)
            }
            Self::RusthReadFile { path, offset } if *offset <= i64::MAX as u64 => path,
            Self::RusthUploadFile {
                path,
                content,
                encoding,
                ..
            } if decode(content, encoding).is_some() => path,
            _ => return false,
        };
        path.starts_with('/') && !path.ends_with('/') && valid_text(path, 4096)
    }
}

pub fn decode(content: &str, encoding: &Encoding) -> Option<Vec<u8>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if content.len() > UPLOAD_LIMIT.div_ceil(3) * 4 {
        return None;
    }
    let bytes = match encoding {
        Encoding::Utf8 => content.as_bytes().to_vec(),
        Encoding::Base64 => STANDARD.decode(content).ok()?,
    };
    (bytes.len() <= UPLOAD_LIMIT).then_some(bytes)
}

pub fn valid_text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= limit
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

pub fn pipe_name(dir: &Path) -> io::Result<String> {
    let digest = Sha256::digest(
        dir.canonicalize()?
            .to_string_lossy()
            .to_lowercase()
            .as_bytes(),
    );
    Ok(format!(r"\\.\pipe\Rusth.Agent.{}", hex::encode(digest)))
}

const LIMIT: usize = 1024 * 1024; // Includes JSON escaping of UTF-8 uploads.

pub async fn read<T: DeserializeOwned>(io: &mut (impl AsyncReadExt + Unpin)) -> io::Result<T> {
    let len = io.read_u32().await? as usize;
    if len > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; len];
    io.read_exact(&mut data).await?;
    Ok(serde_json::from_slice(&data)?)
}
pub async fn write(
    io: &mut (impl AsyncWriteExt + Unpin),
    value: &impl Serialize,
) -> io::Result<()> {
    let data = serde_json::to_vec(value)?;
    if data.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    io.write_u32(data.len() as u32).await?;
    io.write_all(&data).await
}
