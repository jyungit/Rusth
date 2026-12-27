use super::{controls::*, *};
use crate::{
    agent::{
        files::{Approval, Folder},
        Agent,
    },
    agent_ipc::FileRequest,
    prefs::{McpMode, McpSettings, TrustedHost},
};
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Consent {
    pub owner: Uuid,
    pub details: String,
    pub folder: Option<Folder>,
    pub allow: async_channel::Sender<()>,
}

pub(super) fn file_permission(
    request: &FileRequest,
    session: &Session,
    agent: &Agent,
    settings: &McpSettings,
    signer: Option<[u8; 32]>,
    client: Uuid,
    busy: bool,
) -> (Approval, Option<Box<Consent>>) {
    let strict = settings.mode == McpMode::Strict;
    let (message, folder) = if let Some((local, path, overwrite)) = request.paths() {
        let download = matches!(request, FileRequest::RusthDownloadFile { .. });
        let directory = matches!(request, FileRequest::RusthUploadDirectory { .. });
        let local_path = std::path::Path::new(local);
        if settings.automatic(&session.c, signer).is_some()
            || (!strict
                && agent
                    .folders
                    .iter()
                    .any(|f| f.permits(local_path, download)))
        {
            return (Approval::Direct, None);
        }
        let verb = if download {
            "下载到本机"
        } else if directory {
            "递归上传目录及全部子项"
        } else {
            "从本机上传"
        };
        let details = format!(
            "{verb}\n本机路径：{local}\n远程主机：{}\n远程路径：{path}\n{}",
            session.host(),
            if overwrite {
                "允许覆盖目标中的同名文件"
            } else {
                "不覆盖已有文件"
            }
        );
        let root = if directory {
            Some(local_path)
        } else {
            local_path.parent()
        };
        let folder = root
            .filter(|dir| !strict && dir.file_name().is_some())
            .map(|dir| Folder {
                path: dir.to_owned(),
                download,
            });
        (details, folder)
    } else if let FileRequest::RusthUploadFile {
        path,
        overwrite: true,
        ..
    } = request
    {
        if !strict {
            return (Approval::Direct, None);
        }
        (
            format!(
                "允许写入并覆盖远程文件？\n远程主机：{}\n远程路径：{path}",
                session.host()
            ),
            None,
        )
    } else {
        return (Approval::Direct, None);
    };
    if busy {
        return (Approval::Busy, None);
    }
    let (allow, answer) = async_channel::bounded(1);
    (
        Approval::Wait(answer),
        Some(Box::new(Consent {
            owner: client,
            details: message,
            folder,
            allow,
        })),
    )
}

impl Rusth {
    pub(super) fn refresh_mcp_hosts(&mut self) {
        let settings = &mut self.prefs.mcp;
        let original = settings.hosts.len();
        settings.hosts.retain(|host| {
            self.connections
                .iter()
                .any(|c| *host == TrustedHost::from(c))
        });
        if original == settings.hosts.len() {
            return;
        }
        for tab in &mut self.sessions {
            if settings.visible(&tab.c) {
                continue;
            }
            if let Some(agent) = &mut tab.agent {
                if agent.grant.is_some_and(|g| g.automated) {
                    agent.end(&mut tab.term, false);
                }
            }
            if tab
                .open_agent_on_connect
                .and_then(|l| l.grant)
                .is_some_and(|g| g.automated)
            {
                tab.open_agent_on_connect = None;
            }
        }
        self.store();
    }

    pub(super) fn approve_files(
        &mut self,
        approval: Consent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .sessions
            .iter_mut()
            .filter_map(|t| t.agent.as_mut())
            .find(|a| {
                a.control == crate::agent::Control::Active
                    && a.grant
                        .is_some_and(|g| g.client == approval.owner && !g.expired())
            });
        if let Some(agent) = current {
            if approval.allow.try_send(()).is_ok()
                && self.checked
                && self.prefs.mcp.mode != McpMode::Strict
            {
                if let Some(scope) = approval.folder {
                    agent.folders.push(scope);
                }
            }
        }
        self.dismiss(w, cx);
    }

    pub(super) fn file_consent(&self, approval: &Consent, cx: &Context<Self>) -> Div {
        let p = self.p;
        let mut body = col()
            .gap(px(14.))
            .child(label(approval.details.clone(), 13., p.text));
        if let Some(folder) = &approval.folder {
            let scope = if folder.download {
                "本次任务可直接下载到以下目录及其子目录"
            } else {
                "本次任务可直接上传以下目录及其子目录中的文件"
            };
            body = body.child(
                action(cx, "记住本次目录", |a, _, _| a.checked = !a.checked)
                    .items_start()
                    .gap(px(8.))
                    .child(self.check(self.checked))
                    .child(
                        label(format!("{scope}\n{}", folder.path.display()), 13., p.text)
                            .flex_1()
                            .min_w_0(),
                    ),
            );
        }
        body.child(label(
            if approval.folder.is_some() {
                "记住目录后，后续传输可按请求覆盖同名文件。两分钟内未批准将自动取消。"
            } else {
                "请核对方向和路径。两分钟内未批准将自动取消。"
            },
            12.,
            p.dim,
        ))
    }
}

impl Rusth {
    pub(super) fn show_mcp_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut draft = self.prefs.mcp.clone();
        draft
            .hosts
            .retain(|h| self.connections.iter().any(|c| &TrustedHost::from(c) == h));
        self.show(Modal::McpSettings(Box::new(draft)), w, cx);
    }

    fn update_mcp_settings(&mut self, edit: impl FnOnce(&mut McpSettings)) {
        if let Some(Modal::McpSettings(settings)) = &mut self.modal {
            edit(settings);
            self.form_error.clear();
        }
    }

    fn copy_trusted_config(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        use base64::{engine::general_purpose::STANDARD, Engine};
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let Ok(exe) = std::env::current_exe() else {
            self.form_error = "未找到 Rusth 安装目录".into();
            return;
        };
        let bridge = exe.with_file_name("rusth-mcp.exe");
        if !bridge.is_file() {
            self.form_error = "请先安装同版本的 rusth-mcp.exe".into();
            return;
        }
        let Ok(key) = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()) else {
            self.form_error = "创建客户端凭据失败".into();
            return;
        };
        let Ok(pair) = Ed25519KeyPair::from_pkcs8(key.as_ref()) else {
            return;
        };
        let public = pair.public_key().as_ref().try_into().unwrap();
        let profile = std::env::var_os("RUSTH_PROFILE")
            .and_then(|_| std::path::absolute(&self.state.dir).ok())
            .map(|p| p.display().to_string());
        let mut config =
            super::agent_control::codex_config(&bridge.to_string_lossy(), profile.as_deref());
        if profile.is_none() {
            config.push_str("[mcp_servers.rusth.env]\n");
        }
        config.push_str(&format!(
            "RUSTH_MCP_KEY = \"{}\"\n",
            STANDARD.encode(key.as_ref())
        ));
        cx.write_to_clipboard(ClipboardItem::new_string(config));
        self.update_mcp_settings(|s| s.client_key = Some(public));
    }

    pub(super) fn save_mcp_settings(
        &mut self,
        mut settings: McpSettings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if settings.mode == McpMode::Automation
            && (settings.client_key.is_none() || settings.hosts.is_empty())
        {
            self.form_error = "请先生成可信客户端配置，并至少选择一台主机。".into();
            return;
        }
        if settings
            .hosts
            .iter()
            .any(|h| !self.connections.iter().any(|c| h == &TrustedHost::from(c)))
        {
            self.form_error = "连接已变化，请重新打开权限设置。".into();
            return;
        }
        settings.suspended.clear();
        let stricter = settings.mode == McpMode::Strict && self.prefs.mcp.mode != McpMode::Strict;
        let mut prefs = self.prefs.clone();
        prefs.mcp = settings;
        if let Err(e) = prefs.save(&self.state.dir) {
            self.form_error = format!("权限设置未保存：{e}");
            return;
        }
        self.prefs = prefs;
        for tab in &mut self.sessions {
            if let Some(agent) = &mut tab.agent {
                agent.folders.clear();
                if agent.grant.is_some_and(|g| g.automated || stricter) {
                    agent.end(&mut tab.term, false);
                }
            }
            if tab
                .open_agent_on_connect
                .and_then(|l| l.grant)
                .is_some_and(|g| g.automated || stricter)
            {
                tab.open_agent_on_connect = None;
            }
        }
        self.dismiss(w, cx);
        self.note("已保存 MCP 权限设置");
    }

    pub(super) fn mcp_settings_body(&self, s: &McpSettings, cx: &Context<Self>) -> Div {
        let p = self.p;
        let heading =
            |text: &'static str| label(text, 13., p.text).font_weight(FontWeight::SEMIBOLD);
        let mut modes = row()
            .p(px(3.))
            .rounded(px(7.))
            .bg(rgb(p.settings_switch.track))
            .gap(px(3.));
        for (mode, name) in [
            (McpMode::Strict, "严格"),
            (McpMode::Standard, "标准"),
            (McpMode::Automation, "自动化"),
        ] {
            modes = modes.child(
                self.option(
                    cx,
                    name,
                    (s.mode == mode).then_some(p.settings_switch.selected),
                    move |a, _, _| a.update_mcp_settings(|v| v.mode = mode),
                )
                .flex_1(),
            );
        }
        let explanation = match s.mode {
            McpMode::Strict => "每次连接和文件传输都需要确认。",
            McpMode::Standard => {
                "手动开启控制后，精确指定主机即可连接。文件传输可记住本次任务的目录。"
            }
            McpMode::Automation => "可信客户端可直接连接选中的主机。",
        };
        let mut body = col()
            .gap(px(12.))
            .child(modes)
            .child(label(explanation, 13., p.dim));
        let generated = s.client_key.is_some() && s.client_key != self.prefs.mcp.client_key;
        let mut client = row()
            .gap(px(6.))
            .child(heading("可信客户端"))
            .child(spacer());
        if s.client_key.is_some() {
            client =
                client.child(self.btn(cx, "撤销信任", ButtonKind::Secondary, |a, _, _| {
                    a.update_mcp_settings(|v| {
                        v.client_key = None;
                        if v.mode == McpMode::Automation {
                            v.mode = McpMode::Standard;
                        }
                    })
                }));
        }
        let (copy_label, help) = if generated {
            ("已复制新配置","配置已复制。保存后替换 Codex 的 rusth 配置并重新加载。请妥善保管其中的 RUSTH_MCP_KEY，不要发给 Agent。")
        } else if s.client_key.is_some() {
            (
                "重新生成配置",
                "已配置一个可信客户端。重新生成并保存后，旧凭据将失效。",
            )
        } else {
            (
                "生成并复制配置",
                "将生成含私密凭据的 Codex 配置。只需配置一次，其他客户端可使用相同的环境变量。",
            )
        };
        body = body
            .child(client.child(self.btn(
                cx,
                copy_label,
                ButtonKind::Secondary,
                Self::copy_trusted_config,
            )))
            .child(label(help, 12., if generated { p.accent } else { p.dim }));
        body = body.child(heading("可用主机"));
        let mut hosts = col()
            .id("mcp-hosts")
            .max_h(px(148.))
            .overflow_y_scroll()
            .bg(rgb(p.field))
            .rounded(px(8.));
        for (i, c) in self.connections.iter().enumerate() {
            let host = TrustedHost::from(c);
            let enabled = s.hosts.contains(&host);
            hosts = hosts.child(
                action(cx, ("share-host", i), move |app, _, _| {
                    app.update_mcp_settings(|v| {
                        if v.hosts.contains(&host) {
                            v.hosts.retain(|h| h != &host);
                        } else {
                            v.hosts.push(host.clone());
                        }
                    })
                })
                .gap(px(9.))
                .px(px(10.))
                .h(px(36.))
                .flex_shrink_0()
                .hover(move |style| style.bg(rgb(p.hover)))
                .child(self.check(enabled))
                .child(
                    label(c.name.clone(), 13., p.text)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    label(format!("{}@{}:{}", c.username, c.host, c.port), 12., p.dim)
                        .min_w_0()
                        .truncate(),
                ),
            );
        }
        if self.connections.is_empty() {
            hosts = hosts.child(label("请先在连接库中保存主机。", 13., p.dim).p(px(10.)));
        }
        body = body
            .child(hosts)
            .child(label("修改连接后需要重新选择。", 12., p.dim));
        if s.mode == McpMode::Automation && !s.suspended.is_empty() {
            body = body.child(label(
                "有主机因接管或停止已暂停自动授权。保存后将重新授权所有勾选的主机。",
                12.,
                p.warn,
            ));
        }
        if s.mode == McpMode::Strict
            && self.prefs.mcp.mode != McpMode::Strict
            && self
                .sessions
                .iter()
                .any(|t| t.agent.as_ref().is_some_and(Agent::locked))
        {
            body = body.child(label("切换到严格模式会收回现有控制权限。", 12., p.warn));
        } else if self.sessions.iter().any(|t| {
            t.agent
                .as_ref()
                .is_some_and(|a| a.grant.is_some_and(|g| g.automated) || !a.folders.is_empty())
        }) {
            body = body.child(label("保存后，现有自动授权和临时授权会失效。", 12., p.warn));
        }
        body
    }
}
