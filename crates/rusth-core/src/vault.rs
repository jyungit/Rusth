use crate::model::*;
use crate::secrets;
use std::path::{Path, PathBuf};

pub struct Vault {
    path: PathBuf,
    data: VaultFile,
}

impl Vault {
    pub fn default_path() -> PathBuf {
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("Rusth").join("connections.json")
    }

    pub async fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let data = match tokio::fs::read(&path).await {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => VaultFile::default(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self { path, data })
    }

    pub async fn open_default() -> Result<Self> {
        Self::open(Self::default_path()).await
    }

    async fn persist(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let temporary = self.path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(&self.data)?;
        tokio::fs::write(&temporary, bytes).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600)).await?;
        }
        tokio::fs::rename(temporary, &self.path).await?;
        Ok(())
    }

    pub fn list(&self) -> Vec<ConnectionInfo> {
        self.data
            .connections
            .iter()
            .map(|connection| ConnectionInfo {
                id: connection.id.clone(),
                name: connection.name.clone(),
                host: connection.host.clone(),
                port: connection.port,
                username: connection.username.clone(),
                auth_method: connection.auth_method.clone(),
                has_saved_secret: connection.credential.is_some(),
                shell_integration: connection.shell_integration,
                key_path: connection.key_path.clone(),
                updated_at: connection.updated_at.clone(),
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Result<ConnectionInfo> {
        self.list()
            .into_iter()
            .find(|connection| connection.id == id)
            .ok_or_else(|| {
                CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "连接不存在",
                ))
            })
    }

    /// 取回一个连接已保存的凭据明文，用来在连接表单里回显。
    ///
    /// 这里只负责解密。“坐在电脑前的人就是这台机器的用户”由桌面层先用
    /// Windows Hello 验过，才会走到这一步。
    pub fn reveal_secret(&self, id: &str) -> Result<RevealedSecret> {
        let connection = self
            .data
            .connections
            .iter()
            .find(|connection| connection.id == id)
            .ok_or_else(|| {
                CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "连接不存在",
                ))
            })?;
        let credential = connection
            .credential
            .as_ref()
            .map(|value| secrets::unprotect(value))
            .transpose()?
            .and_then(|json| serde_json::from_str::<StoredCredential>(&json).ok())
            .unwrap_or_default();
        let value = match connection.auth_method {
            AuthMethod::Password => credential.password,
            AuthMethod::PrivateKey => credential.passphrase,
        }
        .filter(|value| !value.is_empty())
        .ok_or(CoreError::MissingSavedSecret)?;
        Ok(RevealedSecret {
            auth_method: connection.auth_method.clone(),
            value,
        })
    }

    pub async fn save(&mut self, input: &ConnectionInput) -> Result<ConnectionInfo> {
        validate(input)?;
        let id = input
            .id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let existing = self.data.connections.iter().find(|item| item.id == id);
        let previous_data = self.data.clone();

        let credential = if input.save_secret {
            let previous = existing
                .and_then(|item| item.credential.as_ref())
                .map(|value| secrets::unprotect(value))
                .transpose()?
                .and_then(|json| serde_json::from_str::<StoredCredential>(&json).ok())
                .unwrap_or_default();
            let credential = match input.auth_method {
                AuthMethod::Password => StoredCredential {
                    password: input.password.clone().or(previous.password),
                    ..Default::default()
                },
                AuthMethod::PrivateKey => StoredCredential {
                    password: None,
                    key_path: input
                        .key_path
                        .clone()
                        .filter(|path| !path.trim().is_empty())
                        .or(previous.key_path),
                    passphrase: input.passphrase.clone().or(previous.passphrase),
                },
            };
            let has_secret = credential.password.is_some()
                || credential.key_path.is_some()
                || credential.passphrase.is_some();
            has_secret
                .then(|| secrets::protect(&serde_json::to_string(&credential)?))
                .transpose()?
        } else {
            None
        };

        let key_path = (input.auth_method == AuthMethod::PrivateKey)
            .then(|| {
                input
                    .key_path
                    .clone()
                    .filter(|path| !path.trim().is_empty())
                    .or_else(|| {
                        existing.and_then(|item| item.key_path.clone()).or_else(|| {
                            existing
                                .and_then(|item| item.credential.as_ref())
                                .and_then(|value| secrets::unprotect(value).ok())
                                .and_then(|json| {
                                    serde_json::from_str::<StoredCredential>(&json).ok()
                                })
                                .and_then(|credential| credential.key_path)
                        })
                    })
            })
            .flatten();

        let stored = StoredConnection {
            id: id.clone(),
            name: input.name.trim().into(),
            host: input.host.trim().into(),
            port: input.port,
            username: input.username.trim().into(),
            auth_method: input.auth_method.clone(),
            key_path,
            credential,
            shell_integration: input.shell_integration,
            updated_at: utc_now(),
        };
        if let Some(index) = self.data.connections.iter().position(|item| item.id == id) {
            self.data.connections[index] = stored;
        } else {
            self.data.connections.push(stored);
        }
        if let Err(error) = self.persist().await {
            self.data = previous_data;
            return Err(error);
        }
        self.get(&id)
    }

    pub async fn delete(&mut self, id: &str) -> Result<()> {
        let previous_data = self.data.clone();
        self.data
            .connections
            .retain(|connection| connection.id != id);
        if let Err(error) = self.persist().await {
            self.data = previous_data;
            return Err(error);
        }
        Ok(())
    }

    pub fn credentials_for(&self, id: &str, input: &ConnectionInput) -> Result<Credentials> {
        let saved = self
            .data
            .connections
            .iter()
            .find(|connection| connection.id == id);
        let previous = saved
            .and_then(|connection| connection.credential.as_ref())
            .map(|value| secrets::unprotect(value))
            .transpose()?
            .and_then(|json| serde_json::from_str::<StoredCredential>(&json).ok())
            .unwrap_or_default();

        match input.auth_method {
            AuthMethod::Password => input
                .password
                .clone()
                .or(previous.password)
                .map(Credentials::Password)
                .ok_or(CoreError::MissingPassword),
            AuthMethod::PrivateKey => {
                let passphrase = input.passphrase.clone().or(previous.passphrase);
                // 三个来源（本次输入 / 已存连接 / 已存凭据）里取第一个真正填了的私钥路径，
                // 空串按“没填”处理（本次输入可能就是空的）。三个都没填才去碰默认身份。
                let filled = |path: String| (!path.trim().is_empty()).then_some(path);
                match input
                    .key_path
                    .clone()
                    .and_then(filled)
                    .or_else(|| {
                        saved
                            .and_then(|connection| connection.key_path.clone())
                            .and_then(filled)
                    })
                    .or_else(|| previous.key_path.and_then(filled))
                {
                    Some(path) => Ok(Credentials::PrivateKey {
                        path: PathBuf::from(path),
                        passphrase,
                    }),
                    // 没指名私钥：把 `~/.ssh` 下的默认身份整列交给认证阶段逐把试，
                    // 跟 cmd 里 `ssh host` 不写 `-i` 就能免密是同一回事。
                    None => match default_identity_paths() {
                        paths if paths.is_empty() => Err(CoreError::MissingKeyPath),
                        paths => Ok(Credentials::DefaultIdentities { paths, passphrase }),
                    },
                }
            }
        }
    }
}

/// OpenSSH 客户端没拿到 `-i` 时在 `~/.ssh` 下找的身份文件名，按它自己的尝试顺序。
/// 这里只列能当普通私钥文件加载的那几把：`*-sk` 要接 agent，`id_dsa` 现代 sshd 默认已经不收。
const DEFAULT_IDENTITY_NAMES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];

/// 在某个“家目录”下收集默认私钥（只留真实存在的文件）；单独拆出来是为了能拿临时目录测。
fn default_identity_paths_in(home: &Path) -> Vec<PathBuf> {
    DEFAULT_IDENTITY_NAMES
        .iter()
        .map(|name| home.join(".ssh").join(name))
        .filter(|path| path.is_file())
        .collect()
}

/// 当前用户家目录下的默认私钥；拿不到家目录就当没有。
fn default_identity_paths() -> Vec<PathBuf> {
    dirs::home_dir()
        .map(|home| default_identity_paths_in(&home))
        .unwrap_or_default()
}

/// 保存前的基本校验。私钥路径不在这里要求非空：留空表示“用 ~/.ssh 下的默认身份”
/// （见 `credentials_for`），真的一把都没找到会在连接时报 `MissingKeyPath`。
fn validate(input: &ConnectionInput) -> Result<()> {
    if input.name.trim().is_empty()
        || input.host.trim().is_empty()
        || input.username.trim().is_empty()
        || input.port == 0
    {
        return Err(CoreError::Channel(
            "名称、主机、端口和用户名不能为空".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn failed_save_restores_previous_connection() {
        let temporary = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(temporary.path().join("connections.json"))
            .await
            .unwrap();
        let mut input = ConnectionInput {
            id: None,
            name: "Host".into(),
            host: "old.example".into(),
            port: 22,
            username: "tester".into(),
            auth_method: AuthMethod::Password,
            password: Some("secret".into()),
            key_path: None,
            passphrase: None,
            save_secret: false,
            shell_integration: ShellIntegration::Auto,
        };
        let saved = vault.save(&input).await.unwrap();
        assert_eq!(saved.shell_integration, ShellIntegration::Auto);
        let reopened = Vault::open(vault.path.clone()).await.unwrap();
        assert_eq!(reopened.list()[0].shell_integration, ShellIntegration::Auto);
        vault.path = temporary.path().join("blocked");
        std::fs::create_dir(&vault.path).unwrap();
        input.id = Some(saved.id);
        input.host = "new.example".into();
        assert!(vault.save(&input).await.is_err());
        assert_eq!(vault.list().len(), 1);
        assert_eq!(vault.list()[0].host, "old.example");
    }

    #[tokio::test]
    async fn legacy_connections_only_detect_shell_markers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connections.json");
        std::fs::write(&path, r#"{"connections":[{"id":"legacy","name":"legacy","host":"test","port":22,"username":"tester","auth_method":"password","updated_at":""}]}"#).unwrap();
        let vault = Vault::open(path).await.unwrap();
        assert_eq!(vault.list()[0].shell_integration, ShellIntegration::Detect);
    }

    #[tokio::test]
    async fn reveal_secret_returns_the_saved_password() {
        let temporary = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(temporary.path().join("connections.json"))
            .await
            .unwrap();
        let input = ConnectionInput {
            id: None,
            name: "Host".into(),
            host: "a.example".into(),
            port: 22,
            username: "tester".into(),
            auth_method: AuthMethod::Password,
            password: Some("s3cret".into()),
            key_path: None,
            passphrase: None,
            save_secret: true,
            shell_integration: Default::default(),
        };
        let Ok(saved) = vault.save(&input).await else {
            // 非 Windows 平台没有安全凭据存储，带凭据的保存会被直接拒掉。
            return;
        };
        assert!(saved.has_saved_secret);
        assert_eq!(vault.reveal_secret(&saved.id).unwrap().value, "s3cret");

        // 改成私钥认证后，已保存的是私钥而不是口令，就没东西可显示。
        let mut switched = input.clone();
        switched.id = Some(saved.id.clone());
        switched.auth_method = AuthMethod::PrivateKey;
        switched.key_path = Some("C:\\keys\\id_ed25519".into());
        vault.save(&switched).await.unwrap();
        assert_eq!(
            vault.reveal_secret(&saved.id).unwrap_err().to_string(),
            "此连接没有可显示的已保存凭据"
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn default_identity_passphrase_respects_save_preference_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connections.json");
        for save_secret in [true, false] {
            let mut vault = Vault::open(&path).await.unwrap();
            let input = ConnectionInput {
                id: None,
                name: "Host".into(),
                host: "test.example".into(),
                port: 22,
                username: "tester".into(),
                auth_method: AuthMethod::PrivateKey,
                password: None,
                key_path: None,
                passphrase: Some("test phrase".into()),
                save_secret,
                shell_integration: Default::default(),
            };
            let id = vault.save(&input).await.unwrap().id;
            let reopened = Vault::open(&path).await.unwrap();
            assert_eq!(reopened.get(&id).unwrap().has_saved_secret, save_secret);
            assert_eq!(
                reopened.reveal_secret(&id).ok().map(|s| s.value),
                save_secret.then(|| "test phrase".to_owned())
            );
            assert!(!std::fs::read_to_string(&path)
                .unwrap()
                .contains("test phrase"));
        }
    }

    #[test]
    fn default_identities_follow_the_openssh_order() {
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();

        // 只有 id_rsa 一把（本地 WSL 那种老配置）：候选就它。
        std::fs::write(ssh.join("id_rsa"), "key").unwrap();
        assert_eq!(
            default_identity_paths_in(home.path()),
            vec![ssh.join("id_rsa")]
        );

        // 再补上 ed25519 / ecdsa：顺序跟 OpenSSH 一致（新的先试），
        // 因为认证阶段会一把不行换下一把，这个顺序只影响多绕几次还是少绕几次。
        std::fs::write(ssh.join("id_ed25519"), "key").unwrap();
        std::fs::write(ssh.join("id_ecdsa"), "key").unwrap();
        assert_eq!(
            default_identity_paths_in(home.path()),
            vec![
                ssh.join("id_ed25519"),
                ssh.join("id_ecdsa"),
                ssh.join("id_rsa")
            ]
        );
    }

    #[test]
    fn default_identities_skip_nothing_there_and_directories() {
        let home = tempfile::tempdir().unwrap();
        // 什么都没有 → 空列表，连接时会报「需要私钥路径」。
        assert!(default_identity_paths_in(home.path()).is_empty());
        // `.ssh/id_rsa` 是个目录、或者只有一把不在此列的名字 → 都不当候选。
        std::fs::create_dir_all(home.path().join(".ssh").join("id_rsa")).unwrap();
        std::fs::write(home.path().join(".ssh").join("id_rsa.pub"), "pub").unwrap();
        assert!(default_identity_paths_in(home.path()).is_empty());
    }

    #[tokio::test]
    async fn private_key_path_falls_back_to_default_identities() {
        let temporary = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(temporary.path().join("connections.json"))
            .await
            .unwrap();
        let input = ConnectionInput {
            id: None,
            name: "Host".into(),
            host: "a.example".into(),
            port: 22,
            username: "tester".into(),
            auth_method: AuthMethod::PrivateKey,
            password: None,
            key_path: Some("C:\\keys\\id_ed25519".into()),
            passphrase: None,
            save_secret: false,
            shell_integration: Default::default(),
        };
        let request = ConnectionInput {
            key_path: None,
            ..input.clone()
        };

        // 没存过这条连接、本次也没带路径：拿 ~/.ssh 下的默认身份去试；
        // 家目录里确实一把都没有时才算真缺（CI 机器上就是这一路）。
        match vault.credentials_for("never-saved", &request) {
            Ok(Credentials::DefaultIdentities { paths, .. }) => assert!(!paths.is_empty()),
            Err(CoreError::MissingKeyPath) => {}
            other => panic!("要么默认身份、要么 MissingKeyPath，实际拿到 {other:?}"),
        }

        // 存过并填了路径：本次不带路径也用存着的那把，不去碰 ~/.ssh。
        let saved = vault.save(&input).await.unwrap();
        let credentials = vault.credentials_for(&saved.id, &request).unwrap();
        assert!(matches!(
            credentials,
            Credentials::PrivateKey { path, .. } if path.as_path() == Path::new("C:\\keys\\id_ed25519")
        ));

        // 编辑时把路径框清空：save 沿用已存的那把（和「密码留空表示沿用」同一套语义），
        // 所以连接时仍用那把，不会突然改换成默认身份。
        let cleared = ConnectionInput {
            key_path: Some("".into()),
            ..input.clone()
        };
        vault.save(&cleared).await.unwrap();
        assert!(matches!(
            vault.credentials_for(&saved.id, &request).unwrap(),
            Credentials::PrivateKey { .. }
        ));
    }
}
