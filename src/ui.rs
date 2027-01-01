use crate::{
    icons::icon,
    input::TextInput,
    local_edits::PendingLocalEdit,
    prefs::{self, Prefs, SidebarView},
    service::{format_size, AppState, Completion, Id, Inspection, Job, Msg},
    terminal::Terminal,
};
use async_channel::Sender;
use files::{DirectoryHistory, Listing, Navigate, Selection};
use gpui::{prelude::*, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rusth_core::{
    sftp, AuthMethod, ConnectionInfo, ConnectionInput, ConnectionStage, DownloadItem, HostKeyInfo,
    RemoteEntry, RemoteEntryKind, SessionEvent, ShellIntegration, UploadItem,
};
use std::{
    ops::Range,
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
pub(crate) mod theme;
pub use theme::Palette;

struct TaskRecord {
    title: String,
    started: chrono::DateTime<chrono::Local>,
    result: Result<Completion, String>,
    retry: Option<Job>,
    dismissed: bool,
}
struct RunningJob {
    started: chrono::DateTime<chrono::Local>,
    op: Job,
    cancel: sftp::CancelFlag,
    cancellable: bool,
    status: String,
    percent: Option<u64>,
    flow: Option<motion::Flow>,
}
impl RunningJob {
    fn new(op: Job) -> Self {
        Self {
            started: chrono::Local::now(),
            cancel: sftp::new_cancel_flag(),
            cancellable: op.cancellable(),
            status: op.initial_status(),
            percent: None,
            flow: motion::Flow::for_job(&op),
            op,
        }
    }
}
struct PendingDelete {
    job: Job,
    name: String,
    deadline: Instant,
    delay: Duration,
}
struct PendingCwd {
    path: String,
    // A manual browse after this point takes priority over the shell's delayed reply.
    listing_seq: u64,
}
struct Session {
    agent: Option<crate::agent::Agent>,
    open_agent_on_connect: Option<Launch>,
    id: Id,
    c: ConnectionInfo,
    secret: Option<String>,
    term: Terminal,
    command_scope: Option<String>,
    latency_ms: Option<u64>,
    stage: usize,
    reconnecting: bool,
    failed: Option<String>,
    trust: Option<(HostKeyInfo, bool)>,
    cancel: sftp::CancelFlag,
    home: String,
    cwd: String,
    previous: String,
    path: String,
    seq: u64,
    shell_seq: u64,
    pending_cwd: Option<PendingCwd>,
    files: Arc<[RemoteEntry]>,
    selection: Selection,
    directories: DirectoryHistory,
    listing: Option<Listing>,
    inspection_seq: u64,
    inspecting: Option<(String, bool)>,
    refresh_after_list: bool,
    fs_error: Option<(String, String, Navigate)>,
    edits: Vec<PendingLocalEdit>,
    job: Option<RunningJob>,
    tasks: std::collections::VecDeque<TaskRecord>,
    tasks_open: bool,
    pending: Option<PendingDelete>,
    scroll: UniformListScrollHandle,
    performance: performance::State,
}
impl Session {
    fn history_scope(&self) -> Option<&str> {
        self.command_scope
            .as_deref()
            .filter(|_| self.agent.is_none())
    }
    fn ssh_id(&self) -> Id {
        self.agent.as_ref().map_or(self.id, |a| a.parent)
    }
    fn host(&self) -> String {
        format!("{}@{}:{}", self.c.username, self.c.host, self.c.port)
    }
    fn changing_directory(&self) -> bool {
        self.listing
            .as_ref()
            .is_some_and(|target| target.path != self.path)
    }
    fn at_terminal_directory(&self) -> bool {
        self.path == self.cwd && !self.changing_directory() && self.pending_cwd.is_none()
    }
    fn file_activity(&self, follow: bool) -> Option<String> {
        if let Some((path, delete)) = &self.inspecting {
            let verb = if *delete {
                "正在统计待删除项"
            } else {
                "正在读取属性"
            };
            return Some(format!(
                "{verb} · {}",
                path.rsplit('/').next().unwrap_or(path)
            ));
        }
        if let Some(list) = &self.listing {
            let target = &list.path;
            return Some(if target == "." && self.path.is_empty() {
                "正在读取远程目录…".into()
            } else if list.cached {
                "已显示缓存，正在刷新…".into()
            } else if target == &self.path {
                "正在刷新当前目录…".into()
            } else {
                format!(
                    "正在打开 {}…",
                    target.rsplit('/').find(|v| !v.is_empty()).unwrap_or("/")
                )
            });
        }
        (follow
            && self
                .pending_cwd
                .as_ref()
                .is_some_and(|pending| pending.listing_seq == self.seq))
        .then(|| "正在确认终端目录…".into())
    }
    fn locked(&self, path: &str) -> bool {
        matches!(self.pending.as_ref().map(|d| &d.job), Some(Job::Delete(paths, _))
            if paths.iter().any(|s| path == s || path.starts_with(&format!("{s}/"))))
    }
    fn new(id: Id, c: ConnectionInfo, secret: Option<String>) -> Self {
        Self {
            agent: None,
            open_agent_on_connect: None,
            id,
            c,
            secret,
            term: Terminal::new(),
            command_scope: None,
            latency_ms: None,
            stage: 0,
            reconnecting: false,
            failed: None,
            trust: None,
            cancel: sftp::new_cancel_flag(),
            home: String::new(),
            cwd: String::new(),
            previous: String::new(),
            path: String::new(),
            seq: 0,
            shell_seq: 0,
            pending_cwd: None,
            files: Arc::default(),
            selection: Selection::default(),
            directories: DirectoryHistory::default(),
            listing: None,
            inspection_seq: 0,
            inspecting: None,
            refresh_after_list: false,
            fs_error: None,
            edits: vec![],
            job: None,
            tasks: Default::default(),
            tasks_open: false,
            pending: None,
            scroll: UniformListScrollHandle::new(),
            performance: Default::default(),
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Release)
        }
    }
}
#[derive(Clone, Copy)]
enum LoginTarget {
    Agent(Launch),
    Replace(Id),
}
#[derive(Clone)]
enum Modal {
    About {
        previous: Option<FocusHandle>,
    },
    McpSettings(Box<prefs::McpSettings>),
    FileAccess(Box<mcp_settings::Consent>),
    Access(Box<mcp::Access>),
    EnableMcp(ConnectionInfo, Option<Id>),
    Form(Option<String>),
    Password(ConnectionInfo, Option<LoginTarget>),
    AgentGuide {
        bridge: Option<String>,
        copied: Option<&'static str>,
    },
    Host(Id, HostKeyInfo, bool),
    Remove(ConnectionInfo),
    Close(Id),
    Quit,
    Name(Id, Option<String>),
    Confirm(Id, Job, String),
    Properties(Id, String, String, Option<u32>),
    Paste(Id),
    Snippet(Id, Option<String>),
}
#[derive(Clone)]
enum Popup {
    Connection,
    Mcp,
    Settings(Option<&'static str>),
    Themes,
    Add,
    Files,
    Ancestors(usize),
    Entry(RemoteEntry),
    Selection,
    Command(String),
    Card(ConnectionInfo),
    Terminal,
    Tab(Id),
}
#[derive(Clone, Copy)]
enum MenuAnchor {
    Pointer(Point<Pixels>),
    Button(Bounds<Pixels>),
}
type Field = Entity<TextInput>;
pub struct Rusth {
    mcp: Option<crate::agent::Server>,
    peers: mcp::Peers,
    state: Arc<AppState>,
    tx: Sender<Msg>,
    prefs: Prefs,
    p: Palette,
    logo_hover: motion::LogoHover,
    focus: FocusHandle,
    file_focus: FocusHandle,
    tab_scroll: ScrollHandle,
    tab_layout: tabs::Layout,
    vault_scroll: ScrollHandle,
    help: Option<help::Help>,
    connections: Vec<ConnectionInfo>,
    sessions: Vec<Session>,
    active: Id,
    serial: Id,
    modal: Option<Modal>,
    update_status: crate::update::Status,
    popup: Option<(Popup, MenuAnchor)>,
    fields: Vec<Field>,
    query: Field,
    filter: Field,
    path_input: Field,
    editing_path: bool,
    filter_open: bool,
    fav_index: Option<usize>,
    key: bool,
    shell_integration: ShellIntegration,
    save: bool,
    checked: bool,
    revealed: bool,
    form_no: u64,
    form_error: String,
    saving: bool,
    toast: Option<(String, Instant, bool)>,
    side_drag: bool,
    file_drag: Option<(Point<Pixels>, RemoteEntry)>,
    refresh: u8,
    monitor: Option<crate::service::Monitor>,
    window_visible: bool,
}
impl Rusth {
    fn field(cx: &mut Context<Self>, text: &str, hint: &str, masked: bool) -> Field {
        let f = cx.new(|c| TextInput::new(c, text, hint, masked));
        cx.observe(&f, |_, _, cx| cx.notify()).detach();
        f
    }
    fn text(&self, index: usize, cx: &App) -> String {
        self.fields
            .get(index)
            .map(|f| f.read(cx).content.to_string())
            .unwrap_or_default()
    }
    pub fn new(
        w: &mut Window,
        cx: &mut Context<Self>,
        state: Arc<AppState>,
        connections: Vec<ConnectionInfo>,
        prefs: Prefs,
    ) -> Self {
        let (tx, rx) = async_channel::unbounded();
        let focus = cx.focus_handle();
        motion::sync_preference(cx);
        cx.observe_window_activation(w, |_, w, cx| {
            if w.is_window_active() {
                motion::sync_preference(cx);
            }
        })
        .detach();
        cx.observe_window_visibility(w, |app, visibility, _, cx| {
            app.window_visible = visibility.is_visible();
            app.poll_performance(false);
            if visibility.is_visible() {
                cx.notify();
            }
        })
        .detach();
        #[cfg(feature = "smoke")]
        Self::smoke(w, cx);
        #[cfg(feature = "smoke")]
        Self::wsl_test(w, cx);
        w.focus(&focus, cx);
        cx.spawn_in(w, async move |weak, cx| {
            while let Ok(msg) = rx.recv().await {
                if weak
                    .update_in(cx, |this, w, cx| {
                        let mut redraw = false;
                        for m in std::iter::once(msg)
                            .chain(std::iter::from_fn(|| rx.try_recv().ok()).take(128))
                        {
                            redraw |= match &m {
                                Msg::Tick => {
                                    this.toast.as_ref().is_some_and(|(_, _, error)| !error)
                                        || this.sessions.iter().any(|t| {
                                            t.pending.is_some()
                                                || t.term.jump.is_some()
                                                || (t.id == this.active
                                                    && t.agent.as_ref().is_some_and(|a| {
                                                        a.locked()
                                                            && (a.output.running
                                                                || a.transfer_changed())
                                                    }))
                                        })
                                }
                                Msg::Latency(id, ms) => {
                                    this.current()
                                        .is_some_and(|t| t.term.online && t.ssh_id() == *id)
                                        && this.get(*id).is_some_and(|t| t.latency_ms != *ms)
                                }
                                Msg::Progress(id, _, _) => this.active == *id,
                                Msg::Edits(id, edits) => {
                                    this.get(*id).is_some_and(|t| &t.edits != edits)
                                }
                                Msg::Ssh(id, SessionEvent::Output { .. }) => this.active == *id,
                                _ => true,
                            };
                            this.receive(m, w, cx);
                        }
                        if redraw {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let timer = tx.clone();
        state.run(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                if timer.send(Msg::Tick).await.is_err() {
                    break;
                }
            }
        });
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                if this.sessions.is_empty() {
                    true
                } else {
                    this.modal = Some(Modal::Quit);
                    cx.notify();
                    false
                }
            })
            .unwrap_or(true)
        });
        let mut app = Self {
            mcp: None,
            peers: Default::default(),
            state,
            tx,
            p: theme::resolve(prefs.theme, w.appearance()),
            logo_hover: Default::default(),
            prefs,
            focus,
            file_focus: cx.focus_handle(),
            tab_scroll: ScrollHandle::new(),
            tab_layout: Default::default(),
            vault_scroll: ScrollHandle::new(),
            help: None,
            connections,
            sessions: vec![],
            active: 0,
            serial: 0,
            modal: None,
            update_status: Default::default(),
            popup: None,
            fields: vec![],
            query: Self::field(cx, "", "搜索名称、主机或用户名", false),
            filter: Self::field(cx, "", "搜索…", false),
            path_input: Self::field(cx, "", "输入路径…", false),
            editing_path: false,
            filter_open: false,
            fav_index: None,
            key: false,
            shell_integration: ShellIntegration::default(),
            save: false,
            checked: false,
            revealed: false,
            form_no: 0,
            form_error: String::new(),
            saving: false,
            toast: None,
            side_drag: false,
            file_drag: None,
            refresh: 0,
            monitor: None,
            window_visible: w.is_visible(),
        };
        app.sync_host_icons();
        if app.prefs.mcp_enabled {
            app.enable_mcp();
        }
        app
    }
    fn current(&self) -> Option<&Session> {
        self.get(self.active)
    }
    fn commands(&self) -> &[prefs::Command] {
        self.current()
            .and_then(Session::history_scope)
            .map(|scope| self.prefs.history(scope))
            .unwrap_or_default()
    }
    fn commands_mut(&mut self) -> Option<&mut Vec<prefs::Command>> {
        let session = self.sessions.iter().find(|s| s.id == self.active)?;
        self.prefs.host_history.get_mut(session.history_scope()?)
    }
    fn get(&self, id: Id) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }
    fn tab(&mut self, id: Id) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }
    fn terminal(&mut self) -> Option<&mut Terminal> {
        self.tab(self.active).map(|s| &mut s.term)
    }
    fn note(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        // Keep errors visible until dismissed, even when a background job finishes.
        if !msg.is_empty() && !matches!(self.toast, Some((_, _, true))) {
            self.toast = Some((msg, Instant::now(), false))
        }
    }
    fn error(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.modal.is_some() {
            self.form_error = msg
        } else {
            self.toast = Some((msg, Instant::now(), true))
        }
    }
    fn store(&mut self) {
        if let Err(e) = self.prefs.save(&self.state.dir) {
            self.error(format!("设置未保存：{e}"))
        }
    }
}

mod about;
mod actions;
mod agent_control;
mod controls;
mod files;
mod help;
mod library;
mod mcp;
mod mcp_settings;
mod motion;
use mcp::Launch;
mod panels;
mod performance;
mod settings;
mod tabs;
mod tasks;
mod theme_picker;
mod views;

#[cfg(feature = "smoke")]
mod smoke;
#[cfg(feature = "smoke")]
mod wsl_test;

fn remote_time(value: Option<&str>, pattern: &str) -> String {
    value
        .and_then(|v| v.strip_prefix("unix:"))
        .and_then(|v| v.parse().ok())
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format(pattern)
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}
