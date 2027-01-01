use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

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
    // Legacy "hosts" only shared metadata with a specific client. Never
    // silently upgrade that list to full access for every local MCP client.
    pub full_access_hosts: Vec<TrustedHost>,
}

impl McpSettings {
    pub fn allows(&self, host: &rusth_core::ConnectionInfo) -> bool {
        self.full_access_hosts.contains(&TrustedHost::from(host))
    }
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Command {
    pub command: String,
    pub favorite: bool,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub last_used: i64,
    #[serde(default)]
    pub directory: Option<String>,
}

// A saved connection may change destination, account or host key. None of
// those changes should silently carry its old commands to the new server.
pub fn command_scope(host: &rusth_core::ConnectionInfo, fingerprint: &str) -> String {
    let key = format!(
        "{}\0{}\0{}\0{}\0{}",
        host.id, host.host, host.port, host.username, fingerprint
    );
    hex::encode(Sha256::digest(key.as_bytes()))
}
pub fn directory_key(path: &str) -> Option<String> {
    (!path.is_empty()).then(|| hex::encode(Sha256::digest(path.as_bytes())))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarView {
    #[default]
    Files,
    Commands,
    Performance,
}

fn sidebar_view<'de, D: serde::Deserializer<'de>>(d: D) -> Result<SidebarView, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Current(SidebarView),
        Commands(bool),
    }
    Ok(match Saved::deserialize(d)? {
        Saved::Current(view) => view,
        Saved::Commands(true) => SidebarView::Commands,
        Saved::Commands(false) => SidebarView::Files,
    })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub mcp_enabled: bool,
    pub mcp: McpSettings,
    pub theme: usize,
    /// Marker for theme indices stored in the current Midnight-first order.
    /// Absent in files from released builds (serde default false), so load()
    /// maps their 系统/深色/浅色/灰色 indices to the new list exactly once.
    #[serde(default)]
    pub theme2: bool,
    pub cursor: usize,
    pub autocomplete: bool,
    pub divider: usize,
    pub font: u8,
    pub width: f32,
    pub sidebar: bool,
    #[serde(alias = "commands", deserialize_with = "sidebar_view")]
    pub sidebar_view: SidebarView,
    pub library_list: bool,
    pub simple_icons: bool,
    pub host_icons: BTreeMap<String, usize>,
    pub follow: bool,
    pub parent_single_click: bool,
    pub undo: u8,
    // Preserve the old profile's unscoped data in place for rollback only.
    #[serde(rename = "history", skip_serializing_if = "Vec::is_empty")]
    legacy_history: Vec<Command>,
    pub host_history: BTreeMap<String, Vec<Command>>,
    pub favorites: BTreeMap<String, Vec<String>>,
}
pub const DEFAULT_FONT: u8 = 15;

impl Default for Prefs {
    fn default() -> Self {
        Self {
            mcp_enabled: false,
            mcp: McpSettings::default(),
            theme: 0,
            theme2: true,
            cursor: 0,
            autocomplete: true,
            divider: 1,
            font: DEFAULT_FONT,
            width: 360.,
            sidebar: true,
            sidebar_view: SidebarView::Files,
            library_list: false,
            simple_icons: false,
            host_icons: BTreeMap::new(),
            follow: true,
            parent_single_click: false,
            undo: 3,
            legacy_history: vec![],
            host_history: BTreeMap::new(),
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
        if !p.theme2 {
            // 0=系统 1=深色 2=浅色 3=灰色 → 午夜0 墨松1 檀木2 晨山3.
            p.theme = [1, 1, 3, 2][p.theme.min(3)];
            p.theme2 = true;
        }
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
    pub fn history(&self, scope: &str) -> &[Command] {
        self.host_history
            .get(scope)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn record(&mut self, scope: &str, cwd: &str, command: String) -> Option<&mut Command> {
        if command.trim().is_empty()
            || command
                .chars()
                .any(|c| c.is_control() && c != '\t' && c != '\n')
        {
            return None;
        }
        let history = self.host_history.entry(scope.to_owned()).or_default();
        let mut entry = match history.iter().position(|v| v.command == command) {
            Some(i) => history.remove(i),
            None => Command {
                command,
                favorite: false,
                count: 0,
                last_used: 0,
                directory: None,
            },
        };
        entry.count = entry.count.saturating_add(1);
        entry.last_used = chrono::Utc::now().timestamp_millis();
        entry.directory = directory_key(cwd);
        history.insert(0, entry);
        let mut index = 0;
        history.retain(|v| {
            index += 1;
            index <= 100 || v.favorite
        });
        history.first_mut()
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
    let path = crate::shell_word::word(p)?;
    if path.multiple || path.quote.is_some() || path.value.is_empty() {
        return None;
    }
    if path.tilde {
        if path.value != "~" && !path.value.starts_with("~/") {
            return None;
        }
        Some(resolve(base, &path.value, home))
    } else if path.value.starts_with('/') {
        Some(path.value)
    } else {
        Some(rusth_core::sftp::remote_join(base, &path.value))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appearance_settings_preserve_existing_choices() {
        let dir = tempfile::tempdir().unwrap();
        let fresh = Prefs::load(dir.path()).unwrap();
        assert_eq!(
            (fresh.theme, fresh.divider, fresh.font),
            (0, 1, DEFAULT_FONT)
        );
        std::fs::write(
            dir.path().join("gpui-settings.json"),
            r#"{"theme2":true,"theme":2,"divider":2,"font":12,"sidebar":false}"#,
        )
        .unwrap();
        let mut old = Prefs::load(dir.path()).unwrap();
        assert_eq!((old.theme, old.divider, old.font), (2, 2, 12));
        assert!(!old.library_list && !old.simple_icons && !old.sidebar);
        old.library_list = true;
        old.simple_icons = true;
        old.divider = 3;
        old.save(dir.path()).unwrap();
        let loaded = Prefs::load(dir.path()).unwrap();
        assert!(loaded.library_list && loaded.simple_icons && !loaded.sidebar);
        assert_eq!((loaded.theme, loaded.divider, loaded.font), (2, 3, 12));
    }

    #[test]
    fn old_profiles_require_explicit_full_access() {
        let host = TrustedHost {
            id: "id".into(),
            address: "demo".into(),
            port: 22,
            user: "test".into(),
            updated_at: "1".into(),
        };
        let mut prefs: Prefs = serde_json::from_str(r#"{"mcp_enabled":true}"#).unwrap();
        assert!(prefs.mcp.full_access_hosts.is_empty());
        for mode in ["strict", "standard", "automation"] {
            prefs = serde_json::from_value(serde_json::json!({
                "mcp_enabled":true,
                "mcp":{"mode":mode,"client_key":vec![1; 32],"hosts":[host]}
            }))
            .unwrap();
            assert!(prefs.mcp_enabled && prefs.mcp.full_access_hosts.is_empty());
        }
        prefs.mcp.full_access_hosts.push(host);
        let dir = tempfile::tempdir().unwrap();
        prefs.save(dir.path()).unwrap();
        assert!(Prefs::load(dir.path()).unwrap().mcp == prefs.mcp);
        let saved = serde_json::to_value(&prefs.mcp).unwrap();
        assert_eq!(saved.as_object().unwrap().len(), 1);
        assert!(saved["full_access_hosts"].is_array());
    }
    #[test]
    fn theme_index_migrates_once_to_the_reordered_list() {
        let dir = tempfile::tempdir().unwrap();
        for (old, new) in [(0, 1), (1, 1), (2, 3), (3, 2)] {
            let old: Prefs = serde_json::from_str(&format!(r#"{{"theme":{old}}}"#)).unwrap();
            assert!(!old.theme2);
            old.save(dir.path()).unwrap();
            assert_eq!(Prefs::load(dir.path()).unwrap().theme, new);
            assert_eq!(Prefs::load(dir.path()).unwrap().theme, new);
        }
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
    fn follows_only_literal_shell_paths() {
        for (command, expected) in [
            (r"cd 中文\ 目录/", "/base/中文 目录/"),
            (r"cd -- 'a'\''b'", "/base/a'b"),
            ("cd ~/repo", "/home/repo"),
            ("pushd '~/repo'", "/base/~/repo"),
            (r"cd \$(invalid)", ""),
            (r#"cd "A \$d""#, "/base/A $d"),
            ("cd '/var/a; b'", "/var/a; b"),
            ("cd '/a' && echo ok", ""),
            ("cd ~other", ""),
            ("cd $HOME", ""),
            ("cd 'unfinished", ""),
            ("cd a\\", ""),
        ] {
            assert_eq!(
                follow(command, "/base", "/home", "").as_deref(),
                (!expected.is_empty()).then_some(expected),
                "{command:?}"
            );
        }
    }
    #[test]
    fn history_scope_tracks_the_connection_and_verified_destination() {
        let mut host = rusth_core::ConnectionInfo {
            id: "saved-a".into(),
            name: "demo".into(),
            host: "example.org".into(),
            port: 22,
            username: "test".into(),
            auth_method: rusth_core::AuthMethod::Password,
            has_saved_secret: false,
            shell_integration: Default::default(),
            key_path: None,
            updated_at: "1".into(),
        };
        let original = command_scope(&host, "key");
        host.name = "renamed".into();
        host.updated_at = "2".into();
        host.has_saved_secret = true;
        assert_eq!(command_scope(&host, "key"), original);
        assert_ne!(command_scope(&host, "new key"), original);
        for different in [
            rusth_core::ConnectionInfo {
                id: "saved-b".into(),
                ..host.clone()
            },
            rusth_core::ConnectionInfo {
                host: "example.net".into(),
                ..host.clone()
            },
            rusth_core::ConnectionInfo {
                port: 2222,
                ..host.clone()
            },
            rusth_core::ConnectionInfo {
                username: "other".into(),
                ..host.clone()
            },
        ] {
            assert_ne!(command_scope(&different, "key"), original);
        }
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
    fn sidebar_migrates_the_commands_flag_and_shares_one_width() {
        let mut p: Prefs =
            serde_json::from_str(r#"{"width":410,"command_width":260,"commands":true}"#).unwrap();
        assert_eq!(p.sidebar_view, SidebarView::Commands);
        assert_eq!(p.sidebar_width(), 410.);
        p.resize_sidebar(190.);
        assert_eq!(p.sidebar_width(), 288.);
        p.sidebar_view = SidebarView::Files;
        assert_eq!(p.sidebar_width(), 288.);
        p.resize_sidebar(340.);
        p.sidebar_view = SidebarView::Performance;
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let mut loaded = Prefs::load(dir.path()).unwrap();
        assert_eq!(loaded.sidebar_width(), 340.);
        assert_eq!(loaded.sidebar_view, SidebarView::Performance);
        loaded.sidebar_view = SidebarView::Commands;
        assert_eq!(loaded.sidebar_width(), 340.);
        for json in ["{}", r#"{"commands":false}"#] {
            assert_eq!(
                serde_json::from_str::<Prefs>(json).unwrap().sidebar_view,
                SidebarView::Files
            );
        }
    }
    #[test]
    fn legacy_history_only_predicts_after_use_and_tracks_hosts_separately() {
        let mut p: Prefs =
            serde_json::from_str(r#"{"history":[{"command":"pwd","favorite":true}]}"#).unwrap();
        assert!(p.autocomplete && p.host_history.is_empty());
        assert!(p.legacy_history[0].favorite);
        p.autocomplete = false;
        for (host, cwd) in [("a", "/home"), ("b", "/var"), ("a", "/srv")] {
            p.record(host, cwd, "pwd".into());
        }
        p.host_history.get_mut("a").unwrap()[0].favorite = true;
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let saved = Prefs::load(dir.path()).unwrap();
        assert!(!saved.autocomplete);
        assert_eq!(saved.legacy_history, p.legacy_history);
        assert!(saved.history("third").is_empty());
        let a = &saved.history("a")[0];
        let b = &saved.history("b")[0];
        assert!(a.favorite && !b.favorite);
        assert_eq!(a.count, 2);
        assert_eq!(a.directory, directory_key("/srv"));
        assert_eq!(b.count, 1);
        assert_eq!(b.directory, directory_key("/var"));
        assert!(!serde_json::to_string(a).unwrap().contains("/srv"));
    }
    #[test]
    fn keep_favorite() {
        let mut p = Prefs::default();
        p.record("a", "", "pwd".into()).unwrap().favorite = true;
        p.record("b", "", "ls".into());
        for i in 0..200 {
            p.record("a", "", format!("echo {i}"));
        }
        assert_eq!(p.history("a").len(), 101);
        assert_eq!(p.history("b").len(), 1);
        let d = tempfile::tempdir().unwrap();
        p.save(d.path()).unwrap();
        assert_eq!(Prefs::load(d.path()).unwrap().host_history, p.host_history)
    }
}
