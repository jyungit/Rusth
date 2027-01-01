use super::*;

fn directory_error(error: rusth_core::CoreError) -> String {
    use russh_sftp::{client::error::Error, protocol::StatusCode};
    if let rusth_core::CoreError::Sftp(e) = &error {
        match e {
            Error::Status(s) if s.status_code == StatusCode::NoSuchFile => {
                return "目录不存在".into()
            }
            Error::Status(s) if s.status_code == StatusCode::PermissionDenied => {
                return "没有访问权限".into()
            }
            Error::Timeout => return "服务器响应超时".into(),
            _ => (),
        }
    }
    error.to_string()
}

impl Rusth {
    pub(super) fn select(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.terminal() {
            t.prediction.hide();
        }
        self.help = None;
        self.active = id;
        self.poll_performance(false);
        if let Some(index) = self.sessions.iter().position(|t| t.id == id) {
            self.tab_scroll.scroll_to_item(index);
        }
        self.popup = None;
        self.filter_open = false;
        self.editing_path = false;
        self.filter.update(cx, |f, c| f.set("", c));
        w.focus(&self.focus, cx);
        if let Some((h, changed)) = self.get(id).and_then(|s| s.trust.clone()) {
            self.show(Modal::Host(id, h, changed), w, cx)
        }
        cx.notify()
    }
    pub(super) fn close(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.sessions.iter().position(|s| s.id == id) else {
            return;
        };
        self.stop_children(id);
        self.sessions.remove(index);
        if self.active == id {
            let next = self.sessions.get(index).or_else(|| self.sessions.last());
            self.select(next.map_or(0, |s| s.id), w, cx)
        }
    }
    pub(super) fn request_close(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .get(id)
            .is_some_and(|s| s.term.online || s.pending.is_some() || s.job.is_some())
        {
            self.show(Modal::Close(id), w, cx)
        } else {
            self.close(id, w, cx)
        }
    }
    pub(super) fn start(
        &mut self,
        mut c: ConnectionInfo,
        secret: Option<String>,
        target: Option<LoginTarget>,
        approved: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A duplicate tab or reconnect can carry an old copy of the profile.
        // Never carry an opt-in to a changed or deleted destination.
        c.shell_integration = self
            .connections
            .iter()
            .find(|saved| agent_control::same_host(saved, &c))
            .map(|saved| saved.shell_integration)
            .unwrap_or_default();
        if c.auth_method == AuthMethod::Password && !c.has_saved_secret && secret.is_none() {
            self.show(Modal::Password(c, target), w, cx);
            return;
        }
        self.serial += 1;
        let id = self.serial;
        let mut tab = Session::new(id, c.clone(), secret.clone());
        tab.term.set_integration(c.shell_integration);
        let banner = format!("\x1b[90mRusth SSH · {}\x1b[0m\r\n\r\n", tab.host());
        tab.term.write(banner.as_bytes(), &self.prefs, self.p);
        let cancel = tab.cancel.clone();
        if let Some(LoginTarget::Replace(old_id)) = target {
            let Some(index) = self.sessions.iter().position(|s| s.id == old_id) else {
                return;
            };
            let old = &mut self.sessions[index];
            // Fingerprint approval and explicit retries replace the login tab.
            tab.open_agent_on_connect = old.open_agent_on_connect;
            if old.failed.is_some() {
                tab.reconnecting = true;
                std::mem::swap(&mut tab.term, &mut old.term);
                tab.term.reset(&self.prefs, self.p);
                tab.term.set_integration(c.shell_integration);
            }
            self.sessions[index] = tab
        } else {
            if let Some(LoginTarget::Agent(launch)) = target {
                tab.open_agent_on_connect = Some(launch);
            }
            self.sessions.push(tab)
        }
        if self
            .get(id)
            .is_some_and(|t| t.open_agent_on_connect.is_none_or(|l| l.switch))
            || matches!(target, Some(LoginTarget::Replace(old)) if old == self.active)
        {
            self.select(id, w, cx);
        }
        self.state.run(
            self.state
                .clone()
                .login(id, c, secret, approved, self.tx.clone(), cancel),
        );
    }
    pub(super) fn saved_login(&self) -> Option<&ConnectionInfo> {
        let Some(Modal::Form(Some(id))) = &self.modal else {
            return None;
        };
        self.connections
            .iter()
            .find(|h| h.id == *id && h.has_saved_secret)
    }

    pub(super) fn matching_login(&self) -> Option<&ConnectionInfo> {
        self.saved_login()
            .filter(|h| (h.auth_method == AuthMethod::PrivateKey) == self.key)
    }

    pub(super) fn update_secret_hint(&self, cx: &mut Context<Self>) {
        let hint = if self.save && self.matching_login().is_some() {
            "留空保留已保存的凭据"
        } else {
            "输入凭据"
        };
        self.fields[4].update(cx, |f, c| f.set_placeholder(hint, c));
    }

    pub(super) fn show(&mut self, m: Modal, w: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.form_no += 1;
        self.form_error.clear();
        self.fields.clear();
        self.checked = false;
        self.revealed = false;
        self.saving = false;
        match &m {
            Modal::Form(id) => {
                let c = self.connections.iter().find(|c| Some(&c.id) == id.as_ref());
                self.shell_integration = c.map(|c| c.shell_integration).unwrap_or_default();
                self.save = c.is_some_and(|c| c.has_saved_secret);
                self.key = c.is_some_and(|c| c.auth_method == AuthMethod::PrivateKey);
                self.fields = vec![
                    Self::field(cx, c.map_or("", |c| &c.name), "默认使用主机地址", false),
                    Self::field(cx, c.map_or("", |c| &c.host), "主机名或 IP 地址", false),
                    Self::field(cx, &c.map_or(22, |c| c.port).to_string(), "22", false),
                    Self::field(cx, c.map_or("", |c| &c.username), "用户名", false),
                    Self::field(cx, "", "输入凭据", true),
                    Self::field(
                        cx,
                        c.and_then(|c| c.key_path.as_deref()).unwrap_or(""),
                        "留空使用 ~/.ssh 默认私钥",
                        false,
                    ),
                ];
            }
            Modal::Password(..) => self
                .fields
                .push(Self::field(cx, "", "仅用于本次连接", true)),
            Modal::Host(_, _, true) => {
                self.fields
                    .push(Self::field(cx, "", "输入新的完整指纹", false))
            }
            Modal::Name(_, path) => self.fields.push(Self::field(
                cx,
                path.as_ref()
                    .and_then(|s| s.rsplit('/').next())
                    .unwrap_or(""),
                "输入名称",
                false,
            )),
            Modal::Properties(_, _, _, Some(mode)) => {
                self.fields
                    .push(Self::field(cx, &format!("{mode:03o}"), "八进制权限", false))
            }
            Modal::Snippet(_, command) => self.fields.push(Self::field(
                cx,
                command.as_deref().unwrap_or_default(),
                "输入常用命令",
                false,
            )),
            _ => (),
        }
        if matches!(m, Modal::Name(_, Some(_))) {
            self.fields[0].update(cx, |f, c| f.select_filename(c));
        }
        self.modal = Some(m);
        if matches!(self.modal, Some(Modal::Form(_))) && self.save {
            self.update_secret_hint(cx);
        }
        let handle = self
            .fields
            .first()
            .map(|f| f.read(cx).focus_handle.clone())
            .unwrap_or_else(|| self.focus.clone());
        w.focus(&handle, cx);
        cx.notify()
    }
    pub(super) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let previous = match self.modal.take() {
            Some(Modal::About { previous }) => previous,
            Some(Modal::Name(..) | Modal::Properties(..)) => Some(self.file_focus.clone()),
            _ => None,
        };
        self.popup = None;
        self.fields.clear();
        self.form_error.clear();
        self.saving = false;
        w.focus(previous.as_ref().unwrap_or(&self.focus), cx);
        cx.notify()
    }
    pub(super) fn cancel_modal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if let Some(Modal::Paste(id)) = self.modal {
            if let Some(t) = self.tab(id) {
                t.term.pasted = None;
            }
        }
        if let Some(Modal::Host(id, ..)) = self.modal {
            self.close(id, w, cx)
        }
        self.dismiss(w, cx)
    }
    pub(super) fn confirm(&mut self, connect: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(m) = self.modal.clone() else { return };
        let first = self.text(0, cx);
        let tx = self.tx.clone();
        let st = self.state.clone();
        match m {
            Modal::Form(id) => {
                let host = self.text(1, cx).trim().to_string();
                let name = if first.trim().is_empty() {
                    host.clone()
                } else {
                    first
                };
                let Some(port) = self
                    .text(2, cx)
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|&port| port > 0)
                else {
                    w.focus(&self.fields[2].read(cx).focus_handle.clone(), cx);
                    self.error("请输入 1–65535 的端口");
                    return;
                };
                let username = self.text(3, cx);
                if host.is_empty() || username.trim().is_empty() {
                    let (index, message) = if host.is_empty() {
                        (1, "请输入主机名或 IP 地址")
                    } else {
                        (3, "请输入用户名")
                    };
                    w.focus(&self.fields[index].read(cx).focus_handle.clone(), cx);
                    self.error(message);
                    return;
                }
                if !self.checked
                    && self.saved_login().is_some()
                    && (!self.save || self.matching_login().is_none())
                {
                    self.checked = true;
                    self.error("保存后将移除原有凭据。再次保存以确认。");
                    return;
                }
                let secret = Some(self.text(4, cx)).filter(|s| !s.is_empty());
                let key = self.key;
                let input = ConnectionInput {
                    id,
                    name,
                    host,
                    port,
                    username,
                    auth_method: if key {
                        AuthMethod::PrivateKey
                    } else {
                        AuthMethod::Password
                    },
                    key_path: Some(self.text(5, cx)).filter(|s| key && !s.trim().is_empty()),
                    password: if !key { secret.clone() } else { None },
                    passphrase: if key { secret.clone() } else { None },
                    save_secret: self.save,
                    shell_integration: self.shell_integration,
                };
                self.saving = true;
                self.state.run(async move {
                    let mut v = st.vault.lock().await;
                    let r = v
                        .save(&input)
                        .await
                        .map(|c| (v.list(), connect.then_some((c, secret))))
                        .map_err(crate::string_error);
                    let _ = tx.try_send(Msg::Saved(r));
                });
                return;
            }
            Modal::Remove(c) => {
                self.saving = true;
                self.state.run(async move {
                    let mut v = st.vault.lock().await;
                    let r = v
                        .delete(&c.id)
                        .await
                        .map(|_| (v.list(), None))
                        .map_err(crate::string_error);
                    let _ = tx.try_send(Msg::Saved(r));
                });
                return;
            }
            Modal::McpSettings(settings) => return self.save_mcp_settings(*settings, w, cx),
            Modal::FileAccess(approval) => return self.approve_files(*approval, w, cx),
            Modal::Access(request) => {
                self.approve_access(*request, w, cx);
                return;
            }
            Modal::EnableMcp(host, parent) => {
                self.dismiss(w, cx);
                if self.enable_mcp() {
                    self.store();
                    if let Some(parent) = parent {
                        self.open_agent(parent, w, cx)
                    } else {
                        self.open_host_agent(host, w, cx)
                    }
                }
                return;
            }
            Modal::About { .. } | Modal::AgentGuide { .. } => (),
            Modal::Password(c, target) => {
                if first.is_empty() && c.auth_method == AuthMethod::Password {
                    self.error("请输入密码");
                    return;
                }
                self.dismiss(w, cx);
                self.start(c, Some(first), target, None, w, cx);
                return;
            }
            Modal::Host(id, h, changed) => {
                if changed && (!self.checked || first != h.fingerprint) {
                    self.error("请核实新指纹，勾选确认并完整输入指纹");
                    return;
                }
                let Some(s) = self.get(id) else { return };
                let (c, secret) = (s.c.clone(), s.secret.clone());
                self.dismiss(w, cx);
                self.start(
                    c,
                    secret,
                    Some(LoginTarget::Replace(id)),
                    Some(h.fingerprint),
                    w,
                    cx,
                );
                return;
            }
            Modal::Quit => {
                self.sessions.clear();
                w.remove_window();
                return;
            }
            Modal::Close(id) => self.close(id, w, cx),
            Modal::Name(id, old) => {
                if !prefs::valid_name(&first) {
                    self.error("名称不能为空、.、.. 或包含斜线和控制字符");
                    return;
                }
                let Some(t) = self.get(id) else { return };
                let dir = old
                    .as_deref()
                    .map(sftp::remote_parent)
                    .unwrap_or_else(|| t.path.clone());
                let path = sftp::remote_join(&dir, &first);
                if old.as_deref() == Some(path.as_str()) {
                    self.dismiss(w, cx);
                    return;
                }
                if t.locked(&path) || old.as_ref().is_some_and(|a| t.locked(a)) {
                    self.error("此路径正在等待删除，请先撤销");
                    return;
                }
                if t.files.iter().any(|e| e.path == path) {
                    self.error("已存在同名文件或目录");
                    return;
                }
                let op = if let Some(s) = old {
                    Job::Rename(s, path)
                } else {
                    Job::Mkdir(path)
                };
                if !self.job(id, op) {
                    return;
                }
            }
            Modal::Properties(id, path, _, Some(old)) => {
                let Ok(mode) = u32::from_str_radix(first.trim(), 8) else {
                    self.error("请输入八进制权限，例如 644");
                    return;
                };
                if mode > 0o7777 {
                    self.error("无效的权限");
                    return;
                }
                if mode != old && !self.job(id, Job::Chmod(path, mode, old)) {
                    return;
                }
            }
            Modal::Properties(..) => (),
            Modal::Confirm(id, job, _) => {
                if let Job::Delete(ref paths, _) = job {
                    if self.prefs.undo > 0 {
                        let delay = Duration::from_secs(self.prefs.undo.into());
                        let name = if paths.len() == 1 {
                            paths[0].clone()
                        } else {
                            format!("{} 项", paths.len())
                        };
                        if let Some(t) = self.tab(id) {
                            if t.pending.is_some() || t.job.is_some() {
                                self.error("请等待当前操作完成");
                                return;
                            }
                            t.pending = Some(PendingDelete {
                                job,
                                name,
                                deadline: Instant::now() + delay,
                                delay,
                            })
                        }
                        self.dismiss(w, cx);
                        return;
                    }
                }
                if !self.job(id, job) {
                    return;
                }
            }
            Modal::Paste(id) => {
                if let Some(t) = self.tab(id) {
                    if let Some(s) = t.term.pasted.take() {
                        t.term.raw(s.replace('\n', "\r"))
                    }
                }
            }
            Modal::Snippet(id, original) => {
                if first.trim().is_empty() || first.chars().any(char::is_control) {
                    self.error("请输入一条有效命令");
                    return;
                }
                let Some((scope, cwd)) = self
                    .sessions
                    .iter()
                    .find(|s| s.id == id && self.active == id)
                    .and_then(|s| Some((s.history_scope()?, s.cwd.as_str())))
                else {
                    self.error("请先连接主机");
                    return;
                };
                if let Some(command) = original.filter(|cmd| *cmd != first) {
                    if let Some(history) = self.prefs.host_history.get_mut(scope) {
                        history.retain(|entry| entry.command != command);
                    }
                }
                if let Some(entry) = self.prefs.record(scope, cwd, first) {
                    entry.favorite = true;
                }
                self.store()
            }
        }
        self.dismiss(w, cx)
    }
    pub(super) fn follow_terminal(&mut self) {
        let Some(t) = self.current() else { return };
        let change_dir = t.path != t.cwd || t.changing_directory();
        let (id, cwd) = (t.id, t.cwd.clone());
        // Manual browsing doesn't turn off following. Rejoin before offering to disable it.
        let follow = !t.at_terminal_directory() || !self.prefs.follow;
        if follow != self.prefs.follow {
            self.prefs.follow = follow;
            self.store();
        }
        if change_dir && !cwd.is_empty() {
            self.browse(id, cwd);
        }
        if let Some(t) = self.tab(id) {
            if let Some(pending) = &mut t.pending_cwd {
                pending.listing_seq = t.seq;
            }
        }
    }
    pub(super) fn browse(&mut self, id: Id, path: String) {
        self.navigate(id, path, Navigate::Open)
    }
    pub(super) fn navigate(&mut self, id: Id, path: String, direction: Navigate) {
        let active = self.active == id;
        let Some(t) = self.tab(id) else { return };
        if !t.term.online || t.listing.as_ref().is_some_and(|l| l.path == path) {
            return;
        }
        let changing = t.path != path;
        let cancel = t.begin_list(&path, direction);
        let seq = t.seq;
        if changing {
            t.inspecting = None;
            if active {
                self.file_drag = None;
                if matches!(
                    self.popup,
                    Some((
                        Popup::Entry(_) | Popup::Files | Popup::Ancestors(_) | Popup::Selection,
                        _
                    ))
                ) {
                    self.popup = None;
                }
            }
        }
        let st = self.state.clone();
        let tx = self.tx.clone();
        self.state.run(async move {
            let r = st.list(id, path, &cancel).await.map_err(directory_error);
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let _ = tx.try_send(Msg::List(id, seq, r));
        })
    }
    pub(super) fn refresh_files(&mut self, id: Id) {
        if let Some(t) = self.get(id) {
            if t.listing.is_some() {
                return;
            }
            self.browse(
                id,
                if t.path.is_empty() {
                    ".".into()
                } else {
                    t.path.clone()
                },
            )
        }
    }
    // A rejected submission must leave the dialog and its input intact.
    pub(super) fn job(&mut self, id: Id, op: Job) -> bool {
        let Some(t) = self.tab(id) else { return false };
        if t.job.is_some() || t.pending.is_some() {
            self.error("请先完成或撤销当前操作");
            return false;
        }
        t.retire_retries(&op);
        let job = RunningJob::new(op.clone());
        let flag = job.cancel.clone();
        t.job = Some(job);
        let st = self.state.clone();
        let tx = self.tx.clone();
        self.state.run(async move {
            let result = st
                .job(id, op, flag, tx.clone())
                .await
                .map_err(|e| e.to_string());
            let _ = tx.try_send(Msg::Done(id, result));
        });
        true
    }
    pub(super) fn inspect(&mut self, id: Id, e: RemoteEntry, delete: bool) {
        self.inspect_entries(id, vec![e], delete);
    }
    pub(super) fn inspect_entries(&mut self, id: Id, entries: Vec<RemoteEntry>, delete: bool) {
        let Some(t) = self.tab(id) else { return };
        let Some(e) = entries.first() else { return };
        if entries.iter().any(|entry| t.locked(&entry.path)) {
            self.error("此项正在等待删除");
            return;
        }
        let target = (
            if entries.len() == 1 {
                e.path.clone()
            } else {
                format!("{} 项", entries.len())
            },
            delete,
        );
        if t.inspecting.is_some() || t.changing_directory() || !t.term.online {
            return;
        }
        t.inspection_seq += 1;
        let seq = t.inspection_seq;
        t.inspecting = Some(target);
        let tx = self.tx.clone();
        let st = self.state.clone();
        self.state.run(async move {
            let r = async {
                let ssh = st.sessions.get(&id.to_string()).await?;
                if delete {
                    let (mut files, mut dirs) = (0, 0);
                    let mut paths = Vec::with_capacity(entries.len());
                    for entry in entries {
                        let (f, d) = sftp::remote_tree_stats(&ssh.sftp, &entry.path).await?;
                        files += f;
                        dirs += d;
                        paths.push(entry.path);
                    }
                    Ok::<_, rusth_core::CoreError>(Inspection::Delete(paths, files, dirs))
                } else {
                    let e = entries.into_iter().next().unwrap();
                    let mut p = sftp::remote_properties(&ssh.sftp, &e.path).await?;
                    if let Some(uid) = p.uid {
                        if p.owner.is_none() {
                            p.owner = ssh.remote_owner_name(uid).await
                        }
                    }
                    if let Some(gid) = p.gid {
                        if p.group.is_none() {
                            p.group = ssh.remote_group_name(gid).await
                        }
                    }
                    Ok(Inspection::Properties(e.path, p))
                }
            }
            .await;
            let _ = tx.try_send(Msg::Inspected(id, seq, r.map_err(|e| e.to_string())));
        })
    }
    pub(super) fn open_entry(&mut self, id: Id, e: RemoteEntry) {
        if e.kind == RemoteEntryKind::Directory {
            self.browse(id, e.path)
        } else {
            self.job(id, Job::Open(e.path, false));
        }
    }
    pub(super) fn upload(&mut self, paths: Vec<PathBuf>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.current() else { return };
        if t.changing_directory() {
            self.error("正在切换目录，请等目录打开后再上传");
            return;
        }
        if t.path.is_empty() || paths.is_empty() {
            return;
        }
        let items: Vec<_> = paths
            .iter()
            .filter_map(|p| {
                let name = p.file_name()?.to_str()?;
                Some(UploadItem {
                    local_path: p.to_str()?.into(),
                    remote_path: sftp::remote_join(&t.path, name),
                    overwrite: false,
                })
            })
            .collect();
        if items.len() != paths.len() {
            self.error("文件路径无效");
            return;
        }
        self.transfer(t.id, Job::Upload(items), w, cx)
    }
    fn transfer(&mut self, id: Id, mut op: Job, w: &mut Window, cx: &mut Context<Self>) {
        if id != self.active || self.modal.is_some() {
            return;
        }
        let Some(t) = self.get(id) else { return };
        let mut conflicts = vec![];
        match &mut op {
            Job::Upload(items) => {
                for i in items {
                    if i.overwrite || t.files.iter().any(|e| e.path == i.remote_path) {
                        i.overwrite = true;
                        conflicts.push(i.remote_path.clone())
                    }
                }
            }
            Job::Download(items) => {
                for item in items {
                    item.overwrite = std::path::Path::new(&item.local_path).exists();
                    if item.overwrite {
                        conflicts.push(item.local_path.clone());
                    }
                }
            }
            _ => (),
        }
        if conflicts.is_empty() {
            self.job(id, op);
        } else {
            self.show(
                Modal::Confirm(
                    id,
                    op,
                    format!("以下目标已存在，是否覆盖？\n{}", conflicts.join("\n")),
                ),
                w,
                cx,
            )
        }
    }
    pub(super) fn download(&mut self, id: Id, e: RemoteEntry) {
        self.download_entries(id, vec![e]);
    }
    pub(super) fn download_entries(&mut self, id: Id, entries: Vec<RemoteEntry>) {
        let Some(first) = entries.first() else { return };
        let folder = entries.len() > 1 || first.kind == RemoteEntryKind::Directory;
        if folder {
            for e in &entries {
                if let Err(msg) = sftp::validate_download_name(&e.name) {
                    self.error(msg);
                    return;
                }
            }
        }
        let tx = self.tx.clone();
        self.state.run(async move {
            let dialog = rfd::AsyncFileDialog::new();
            let dest = if folder {
                dialog.pick_folder().await
            } else {
                dialog.set_file_name(&entries[0].name).save_file().await
            };
            if let Some(dest) = dest {
                let items = entries
                    .into_iter()
                    .map(|e| {
                        let local = if folder {
                            dest.path().join(e.name)
                        } else {
                            dest.path().to_owned()
                        };
                        DownloadItem {
                            remote_path: e.path,
                            local_path: local.to_string_lossy().into_owned(),
                            overwrite: false,
                        }
                    })
                    .collect();
                let _ = tx.try_send(Msg::Transfer(id, Job::Download(items)));
            }
        })
    }
    pub(super) fn retry_transfer(
        &mut self,
        id: Id,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.get(id) else { return };
        let Some(op) = t.tasks.get(index).and_then(|r| r.retry.clone()) else {
            return;
        };
        if !t.term.online {
            self.error("会话已断开");
            return;
        }
        self.toast = None;
        self.transfer(id, op, w, cx);
    }
    pub(super) fn send(&mut self, s: &str) {
        if let Some(term) = self.terminal() {
            term.input(s)
        }
    }
    pub(super) fn paste(&mut self, text: String, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.terminal() {
            if !t.paste(&text) {
                self.show(Modal::Paste(self.active), w, cx)
            }
        }
    }
    pub(super) fn receive(&mut self, m: Msg, w: &mut Window, cx: &mut Context<Self>) {
        match m {
            Msg::Agent(server, client, event) => self.agent_event(server, client, event, w, cx),
            Msg::Ssh(id, event) => {
                let Some(t) = self.sessions.iter_mut().find(|t| t.id == id) else {
                    return;
                };
                match event {
                    SessionEvent::Output { data } => {
                        if let Some(agent) = &mut t.agent {
                            if agent.control == crate::agent::Control::Stopped {
                                return;
                            }
                            let was_running = agent.output.running;
                            agent.feed(&data);
                            // Dedicated PTYs never alter the clipboard, SFTP or saved history.
                            t.term.write(&data, &self.prefs, self.p);
                            t.term.completed = None;
                            if was_running && !agent.output.running && self.active != id {
                                cx.notify();
                            }
                            return;
                        }
                        let (path, clip) = t.term.write(&data, &self.prefs, self.p);
                        let completed = t.term.completed.take();
                        if let (Some(command), Some(scope)) = (&completed, &t.command_scope) {
                            self.prefs.record(scope, &t.cwd, command.clone());
                        }
                        if let Some(text) = clip {
                            if id == self.active {
                                cx.write_to_clipboard(ClipboardItem::new_string(text))
                            }
                        }
                        if let Some(path) = path {
                            // Explicit OSC 7 reports supersede any in-flight shell guesses.
                            t.shell_seq += 1;
                            t.pending_cwd = None;
                            if t.cwd != path {
                                t.previous = std::mem::replace(&mut t.cwd, path.clone());
                                if self.prefs.follow {
                                    self.browse(id, path)
                                }
                            }
                        } else if let Some(path) = completed.as_deref().and_then(|command| {
                            prefs::follow(
                                command,
                                t.pending_cwd.as_ref().map_or(&t.cwd, |p| &p.path),
                                &t.home,
                                &t.previous,
                            )
                        }) {
                            // A submitted cd can fail. Confirm the target before changing
                            // either cwd or OLDPWD, even with sidebar following disabled.
                            t.shell_seq += 1;
                            let change = t.shell_seq;
                            t.pending_cwd = Some(PendingCwd {
                                path: path.clone(),
                                listing_seq: t.seq,
                            });
                            let st = self.state.clone();
                            let out = self.tx.clone();
                            self.state.run(async move {
                                let resolved = async {
                                    let ssh = st.sessions.get(&id.to_string()).await.ok()?;
                                    let dest = ssh.sftp.canonicalize(&path).await.ok()?;
                                    ssh.sftp
                                        .metadata(&dest)
                                        .await
                                        .ok()?
                                        .is_dir()
                                        .then(|| dest.to_string())
                                }
                                .await;
                                let _ = out.try_send(Msg::ShellPath(id, change, resolved));
                            });
                        }
                        if completed.is_some() {
                            self.store();
                        }
                    }
                    SessionEvent::Stage { stage } => {
                        t.stage = match stage {
                            ConnectionStage::TransportConnected => 1,
                            ConnectionStage::HostKeyVerified => 2,
                            ConnectionStage::AuthenticationStarted => 2,
                            ConnectionStage::AuthenticationCompleted => 3,
                            ConnectionStage::SessionReady => 4,
                        }
                    }
                    SessionEvent::Exit { code } => {
                        self.receive(Msg::Failed(id, format!("会话已退出，退出码 {code}")), w, cx)
                    }
                    SessionEvent::Error { message } => {
                        self.receive(Msg::Failed(id, message), w, cx)
                    }
                }
            }
            Msg::Trust(id, h, changed) => {
                if let Some(t) = self.tab(id) {
                    t.trust = Some((h.clone(), changed));
                    if (t.open_agent_on_connect.is_some() || self.active == id)
                        && self.modal.is_none()
                    {
                        self.show(Modal::Host(id, h, changed), w, cx)
                    }
                }
            }
            Msg::Failed(id, err) => {
                self.stop_children(id);
                if let Some(t) = self.tab(id) {
                    if let Some(agent) = &mut t.agent {
                        if agent.control == crate::agent::Control::Stopped {
                            return;
                        }
                        agent.end(&mut t.term, true);
                    }
                    t.term.writer = None;
                    t.term.online = false;
                    t.latency_ms = None;
                    t.seq += 1;
                    t.listing = None;
                    t.inspecting = None;
                    t.refresh_after_list = false;
                    t.pending_cwd = None;
                    t.secret = None;
                    t.open_agent_on_connect = None;
                    t.failed = Some(err);
                    t.pending = None;
                    t.tasks_open = false;
                }
                if id == self.active {
                    self.monitor = None;
                }
            }
            Msg::Latency(id, ms) => {
                if let Some(t) = self.tab(id).filter(|t| t.term.online) {
                    t.latency_ms = ms;
                }
            }
            Msg::Connected(id, input, scope) => {
                if let Some(t) = self.tab(id) {
                    if t.failed.is_some()
                        || t.agent
                            .as_ref()
                            .is_some_and(|a| a.control == crate::agent::Control::Stopped)
                    {
                        return;
                    }
                    t.secret = None;
                    t.stage = 4;
                    t.command_scope = scope;
                    t.term.writer = Some(input);
                    t.term.online = true;
                    t.term.resized();
                    t.reconnecting = false;
                    if t.agent.is_some() {
                        return;
                    }
                    let open_agent = std::mem::take(&mut t.open_agent_on_connect);
                    let host = t.host();
                    let path = if !t.cwd.is_empty() && self.prefs.follow {
                        self.get(id).unwrap().cwd.clone()
                    } else {
                        ".".into()
                    };
                    self.browse(id, path);
                    self.note(format!("已连接 {host}"));
                    if let Some(launch) = open_agent {
                        self.launch_agent(id, launch, w, cx);
                    }
                    self.poll_performance(false);
                }
            }
            Msg::ShellPath(id, change, resolved) => {
                let follow = self.prefs.follow;
                let Some(t) = self.tab(id) else { return };
                if change != t.shell_seq || !t.term.online {
                    return;
                }
                let Some(pending) = t.pending_cwd.take() else {
                    return;
                };
                if let Some(path) = resolved {
                    if t.cwd != path {
                        t.previous = std::mem::replace(&mut t.cwd, path.clone());
                    }
                    if follow && pending.listing_seq == t.seq {
                        self.browse(id, path)
                    }
                }
            }
            Msg::List(id, seq, r) => {
                if self.tab(id).is_some_and(|t| t.finish_list(seq, r)) {
                    self.refresh_files(id);
                }
            }
            Msg::Suggestions(id, token, result) => {
                if id != self.active || !self.prefs.autocomplete {
                    return;
                }
                let Some(session) = self.tab(id) else { return };
                let failed = result.is_none();
                if session.term.receive_prediction(token, result) && failed {
                    self.note("无法获取远端候选，可用 Tab 尝试 Shell 补全");
                }
            }
            Msg::Saved(r) => {
                self.saving = false;
                match r {
                    Ok((list, c)) => {
                        self.connections = list;
                        self.refresh_mcp_hosts();
                        self.dismiss(w, cx);
                        if self.sync_host_icons() {
                            self.store();
                        }
                        if let Some((c, secret)) = c {
                            self.start(c, secret, None, None, w, cx)
                        } else {
                            self.note("连接库已更新")
                        }
                    }
                    Err(e) => self.error(e),
                }
            }
            Msg::Reveal(id, form, key, r) => {
                if self.form_no == form
                    && self.key == key
                    && !self.saving
                    && !self.revealed
                    && self.text(4, cx).is_empty()
                    && matches!(&self.modal,Some(Modal::Form(Some(c))) if *c==id)
                {
                    match r {
                        Ok((secret, note)) => {
                            self.revealed = true;
                            self.fields[4].update(cx, |f, c| {
                                f.masked = false;
                                f.set(&secret, c)
                            });
                            if let Some(s) = note {
                                self.form_error = s
                            }
                        }
                        Err(e) => self.error(e),
                    }
                }
            }
            Msg::PickKey(seq, path) => {
                if self.form_no == seq && matches!(self.modal, Some(Modal::Form(_))) {
                    self.fields[5].update(cx, |f, c| f.set(&path, c))
                }
            }
            Msg::Edits(id, edits) => {
                if let Some(t) = self.tab(id) {
                    t.edits = edits
                }
            }
            Msg::Performance(id, token, result) => self.receive_performance(id, token, result),
            Msg::Progress(id, status, percent) => {
                if let Some(job) = self.tab(id).and_then(|t| t.job.as_mut()) {
                    if matches!(job.op, Job::Drag(..)) && job.flow.is_none() {
                        job.flow = Some(motion::Flow::Download);
                    }
                    job.status = status;
                    job.percent = percent
                }
            }
            Msg::OpenReady(id, ready) => {
                let Some(job) = self.tab(id).and_then(|t| t.job.as_mut()) else {
                    return;
                };
                let Job::Open(_, choose) = job.op else { return };
                if job.cancel.load(Ordering::Acquire) {
                    return;
                }
                job.cancellable = false;
                job.flow = None;
                job.percent = None;
                job.status = if choose {
                    "请选择打开方式…"
                } else {
                    "正在启动本地程序…"
                }
                .into();
                let _ = ready.send(());
            }
            Msg::Done(id, r) => {
                if let Some(t) = self.tab(id) {
                    let Some(job) = t.job.take() else { return };
                    let refresh = !matches!(
                        job.op,
                        Job::Download(_) | Job::Open(..) | Job::Drag(..) | Job::Discard(_)
                    );
                    let title = job.op.title();
                    let retry = (matches!(job.op, Job::Download(_) | Job::Upload(_))
                        && !matches!(r, Ok(Completion::Finished(_))))
                    .then_some(job.op);
                    let (message, error) = match &r {
                        Ok(Completion::Finished(msg) | Completion::Cancelled(msg)) => {
                            (msg.clone(), false)
                        }
                        Err(msg) => (msg.clone(), true),
                    };
                    t.tasks.push_front(TaskRecord {
                        title,
                        started: job.started,
                        result: r,
                        retry,
                        dismissed: false,
                    });
                    t.tasks.truncate(40);
                    let inline = t.agent.is_none() && t.transfer_failure().is_some();
                    let host = t.c.name.clone();
                    if refresh {
                        t.directories.invalidate();
                        t.term.prediction.refresh_directory();
                        if t.listing.is_some() {
                            t.refresh_after_list = true;
                        } else {
                            self.refresh_files(id);
                        }
                    }
                    let scoped = |msg: String| {
                        if id != self.active && !msg.is_empty() {
                            format!("{host} · {msg}")
                        } else {
                            msg
                        }
                    };
                    if error {
                        if !inline || self.active != id {
                            self.toast = Some((scoped(message), Instant::now(), true));
                        }
                    } else {
                        self.note(scoped(message));
                    }
                }
            }
            Msg::Transfer(id, job) => self.transfer(id, job, w, cx),
            Msg::Inspected(id, seq, result) => {
                let Some(t) = self.tab(id) else { return };
                if t.inspection_seq != seq || t.inspecting.take().is_none() {
                    return;
                }
                if self.active != id || self.modal.is_some() {
                    return;
                }
                match result {
                    Ok(Inspection::Properties(path, p)) => {
                        let body = format!(
                            "{}\n大小    {} 字节\n修改    {}\n访问    {}\n所有者    {} ({})    ·    组    {} ({})\n权限    {}",
                            path, p.size.unwrap_or_default(),
                            remote_time(p.modified_at.as_deref(), "%Y-%m-%d %H:%M:%S"),
                            remote_time(p.accessed_at.as_deref(), "%Y-%m-%d %H:%M:%S"),
                            p.owner.unwrap_or_default(), p.uid.unwrap_or_default(),
                            p.group.unwrap_or_default(), p.gid.unwrap_or_default(),
                            p.permissions.unwrap_or_default()
                        );
                        self.show(Modal::Properties(id, path, body, p.mode), w, cx)
                    }
                    Ok(Inspection::Delete(paths, f, d)) => {
                        let hint = if self.prefs.undo == 0 {
                            "确认后立刻删除，无法撤销".to_owned()
                        } else {
                            format!("确认后 {} 秒内可以撤销", self.prefs.undo)
                        };
                        let targets = if paths.len() == 1 {
                            format!("{}？", paths[0])
                        } else {
                            format!("选中的 {} 项？\n{}", paths.len(), paths.join("\n"))
                        };
                        let msg = format!("删除 {targets}\n共 {f} 个文件、{d} 个目录。{hint}。");
                        self.show(Modal::Confirm(id, Job::Delete(paths, f + d), msg), w, cx)
                    }
                    Err(e) => self.error(e),
                }
            }
            Msg::Tick => {
                self.expire_access(w, cx);
                if self
                    .toast
                    .as_ref()
                    .is_some_and(|(_, t, err)| !err && t.elapsed().as_millis() > 3200)
                {
                    self.toast = None
                }
                let mut due = vec![];
                self.poll_performance(false);
                for t in &mut self.sessions {
                    if let Some(a) = &mut t.agent {
                        if a.locked()
                            && !a.output.ready
                            && a.started.elapsed() >= Duration::from_secs(15)
                        {
                            let dedicated = a.parent != t.id;
                            a.end(&mut t.term, dedicated);
                            let msg = "未收到 Bash 就绪标记，请检查远端 Bash 和 PTY 支持";
                            if dedicated {
                                t.failed = Some(msg.into());
                            } else {
                                self.toast = Some((msg.into(), Instant::now(), true));
                            }
                            cx.notify();
                        }
                    }
                    if t.term
                        .jump
                        .is_some_and(|(_, time)| time.elapsed().as_millis() > 1400)
                    {
                        t.term.jump = None;
                    }
                    if t.pending
                        .as_ref()
                        .is_some_and(|d| Instant::now() >= d.deadline)
                    {
                        due.push((t.id, t.pending.take().unwrap().job))
                    }
                }
                for (id, j) in due {
                    self.job(id, j);
                }
                self.refresh = (self.refresh + 1) % 4;
                if self.refresh == 0
                    && self
                        .current()
                        .is_some_and(|s| s.term.online && s.agent.is_none())
                {
                    let id = self.active;
                    let st = self.state.clone();
                    let tx = self.tx.clone();
                    self.state.run(async move {
                        if let Ok(edits) =
                            crate::local_edits::list_local_edits(&st, id.to_string()).await
                        {
                            let _ = tx.try_send(Msg::Edits(id, edits));
                        }
                    })
                }
            }
        }
    }
}
