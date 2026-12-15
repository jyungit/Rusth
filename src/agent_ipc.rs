//! The only data contract shared by the GUI and the stdio bridge.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io, path::Path};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Connect,
    Access {
        source: String,
        connection: String,
        purpose: String,
    },
    Execute {
        command: String,
    },
    Status,
    Interrupt,
    Release,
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
    Ok(format!(r"\\.\pipe\Rusth.Agent.{digest:x}"))
}

const LIMIT: usize = 256 * 1024;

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
