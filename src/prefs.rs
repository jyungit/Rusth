use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMode {
    Strict,
    #[default]
    Standard,
    Automation,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedHost {
    pub id: String,
    pub address: String,
    pub port: u16,
    pub user: String,
    pub updated_at: String,
}

impl From<&rusth_core::ConnectionInfo> for TrustedHost {
    fn from(host: &rusth_core::ConnectionInfo) -> Self {
        Self {
            id: host.id.clone(),
            address: host.host.clone(),
            port: host.port,
            user: host.username.clone(),
            updated_at: host.updated_at.clone(),
        }
    }
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpSettings {
    pub mode: McpMode,
    pub client_key: Option<[u8; 32]>,
    pub hosts: Vec<TrustedHost>,
    pub suspended: Vec<String>,
    pub upload_dirs: Vec<std::path::PathBuf>,
    pub download_dirs: Vec<std::path::PathBuf>,
    pub hour: bool,
    pub until: u64,
}

impl McpSettings {
    pub fn trusted(&self, client: Option<[u8; 32]>) -> bool {
        client.is_some() && self.client_key == client
    }

    pub fn visible(&self, host: &rusth_core::ConnectionInfo) -> bool {
        self.hosts.contains(&TrustedHost::from(host))
    }

    pub fn automatic(
        &self,
        host: &rusth_core::ConnectionInfo,
        signer: Option<[u8; 32]>,
    ) -> Option<std::time::Duration> {
        self.remaining().filter(|_| {
            self.trusted(signer) && self.visible(host) && !self.suspended.contains(&host.id)
        })
    }

    pub fn remaining(&self) -> Option<std::time::Duration> {
        if self.mode != McpMode::Automation {
            return None;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        let seconds = self
            .until
            .saturating_sub(now)
            .min(if self.hour { 3600 } else { 900 });
        (seconds > 0).then_some(std::time::Duration::from_secs(seconds))
    }
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Command {
    pub command: String,
    pub favorite: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub mcp_enabled: bool,
    pub mcp: McpSettings,
    pub theme: usize,
    pub cursor: usize,
    pub divider: usize,
    pub font: u8,
    pub width: f32,
    pub sidebar: bool,
    pub commands: bool,
    pub follow: bool,
    pub parent_single_click: bool,
    pub undo: u8,
    pub history: Vec<Command>,
    pub favorites: BTreeMap<String, Vec<String>>,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            mcp_enabled: false,
            mcp: McpSettings::default(),
            theme: 3,
            cursor: 0,
            divider: 2,
            font: 12,
            width: 360.,
            sidebar: true,
            commands: false,
            follow: true,
            parent_single_click: false,
            undo: 3,
            history: vec![],
            favorites: Default::default(),
        }
    }
}
impl Prefs {
    pub fn load(root: &Path) -> anyhow::Result<Self> {
        let file = root.join("gpui-settings.json");
        if !file.try_exists()? {
            return Ok(Self::default());
        }
        let mut p: Self = serde_json::from_slice(&std::fs::read(file)?)?;
        p.font = p.font.clamp(9, 26);
        p.width = p.width.clamp(288., 620.);
        p.undo = p.undo.min(10);
        Ok(p)
    }
    pub fn sidebar_width(&self) -> f32 {
        self.width
    }
    pub fn resize_sidebar(&mut self, width: f32) {
        self.width = width.clamp(288., 620.);
    }
    pub fn save(&self, root: &Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(root)?;
        let mut f = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer_pretty(&mut f, self)?;
        f.persist(root.join("gpui-settings.json"))?;
        Ok(())
    }
    pub fn record(&mut self, command: String) {
        if command.trim().is_empty()
            || command
                .chars()
                .any(|c| c.is_control() && c != '\t' && c != '\n')
        {
            return;
        }
        let favorite = self
            .history
            .iter()
            .any(|v| v.command == command && v.favorite);
        self.history.retain(|v| v.command != command);
        self.history.insert(0, Command { command, favorite });
        let mut index = 0;
        self.history.retain(|v| {
            index += 1;
            index <= 100 || v.favorite
        });
    }
}
pub fn valid_name(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains('/') && !s.chars().any(char::is_control)
}
pub fn resolve(base: &str, path: &str, home: &str) -> String {
    let path = path.trim();
    if path == "~" {
        home.into()
    } else if let Some(p) = path.strip_prefix("~/") {
        rusth_core::sftp::remote_join(home, p)
    } else if path.starts_with('/') {
        path.into()
    } else {
        rusth_core::sftp::remote_join(base, path)
    }
}
pub fn cd(path: &str) -> Option<String> {
    (!path.chars().any(char::is_control))
        .then(|| format!("cd -- '{}'\r", path.replace('\'', "'\\''")))
}
pub fn follow(cmd: &str, base: &str, home: &str, prev: &str) -> Option<String> {
    let c = cmd.trim();
    if matches!(c, "cd -" | "popd") {
        return (!prev.is_empty()).then(|| prev.to_owned());
    }
    if c == "cd" {
        return Some(home.to_owned());
    }
    let p = c
        .strip_prefix("cd ")
        .or_else(|| c.strip_prefix("pushd "))?
        .trim();
    let p = p.strip_prefix("-- ").unwrap_or(p);
    if p.contains(['$', '`', ';', '|', '&', '(', ')', '>', '<', '*', '?', '\n']) {
        return None;
    }
    let p = if p.len() >= 2
        && ((p.starts_with('\'') && p.ends_with('\'')) || (p.starts_with('"') && p.ends_with('"')))
    {
        &p[1..p.len() - 1]
    } else if p.contains([' ', '\t', '\\', '\'', '"']) {
        return None;
    } else {
        p
    };
    Some(resolve(base, p, home))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_profiles_default_to_standard_without_trust() {
        let mut old: Prefs = serde_json::from_str(r#"{"mcp_enabled":true}"#).unwrap();
        assert_eq!(old.mcp.mode, McpMode::Standard);
        assert!(old.mcp.hosts.is_empty() && old.mcp.client_key.is_none());
        old.mcp.mode = McpMode::Strict;
        old.mcp.upload_dirs.push(r"E:\build".into());
        let dir = tempfile::tempdir().unwrap();
        old.save(dir.path()).unwrap();
        assert!(Prefs::load(dir.path()).unwrap().mcp == old.mcp);
    }
    #[test]
    fn shell_paths() {
        assert_eq!(cd("/a'b").unwrap(), "cd -- '/a'\\''b'\r");
        assert!(cd("/bad\n").is_none());
        assert!(follow("cd $(mktemp -d)", "/", "/home", "").is_none());
        assert_eq!(
            follow("cd 'one two'", "/a", "/home", "").unwrap(),
            "/a/one two"
        );
        assert!(!valid_name(".."));
        assert!(!valid_name("a/b"))
    }
    #[test]
    fn parent_click_defaults_to_double_and_persists() {
        let mut p: Prefs = serde_json::from_str(r#"{"follow":false}"#).unwrap();
        assert!(!p.parent_single_click);
        p.parent_single_click = true;
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let saved = Prefs::load(dir.path()).unwrap();
        assert!(saved.parent_single_click);
        assert!(!saved.follow);
    }
    #[test]
    fn commands_and_files_share_the_saved_file_width() {
        let mut p: Prefs =
            serde_json::from_str(r#"{"width":410,"command_width":260,"commands":true}"#).unwrap();
        assert_eq!(p.sidebar_width(), 410.);
        p.resize_sidebar(190.);
        assert_eq!(p.sidebar_width(), 288.);
        p.commands = false;
        assert_eq!(p.sidebar_width(), 288.);
        p.resize_sidebar(340.);
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let mut loaded = Prefs::load(dir.path()).unwrap();
        assert_eq!(loaded.sidebar_width(), 340.);
        loaded.commands = true;
        assert_eq!(loaded.sidebar_width(), 340.);
    }
    #[test]
    fn keep_favorite() {
        let mut p = Prefs::default();
        p.record("pwd".into());
        p.history[0].favorite = true;
        for i in 0..200 {
            p.record(format!("echo {i}"))
        }
        assert_eq!(p.history.len(), 101);
        let d = tempfile::tempdir().unwrap();
        p.save(d.path()).unwrap();
        assert_eq!(Prefs::load(d.path()).unwrap().history, p.history)
    }
}
