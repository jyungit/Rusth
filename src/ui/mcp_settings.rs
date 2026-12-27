use super::{controls::*, *};
use crate::{
    agent::{
        files::{Approval, Folder},
        Agent,
    },
    agent_ipc::FileRequest,
    prefs::{McpSettings, TrustedHost},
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
    client: Uuid,
    busy: bool,
) -> (Approval, Option<Box<Consent>>) {
    if settings.allows(&session.c) {
        return (Approval::Direct, None);
    }
    let (message, folder) = if let Some((local, path, overwrite)) = request.paths() {
        let download = matches!(request, FileRequest::RusthDownloadFile { .. });
        let directory = matches!(request, FileRequest::RusthUploadDirectory { .. });
        let local_path = std::path::Path::new(local);
        if agent
            .folders
            .iter()
            .any(|f| f.permits(local_path, download))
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
            .filter(|dir| dir.file_name().is_some())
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
    fn current_mcp_settings(&self) -> McpSettings {
        let mut settings = self.prefs.mcp.clone();
        settings
            .full_access_hosts
            .retain(|h| self.connections.iter().any(|c| h == &TrustedHost::from(c)));
        settings
    }

    pub(super) fn refresh_mcp_hosts(&mut self) {
        let settings = self.current_mcp_settings();
        if settings != self.prefs.mcp {
            self.apply_mcp_settings(settings);
            self.store();
        }
    }

    fn apply_mcp_settings(&mut self, settings: McpSettings) {
        let old = std::mem::replace(&mut self.prefs.mcp, settings);
        for tab in &mut self.sessions {
            let allowed = self.prefs.mcp.allows(&tab.c);
            if old.allows(&tab.c) == allowed {
                continue;
            }
            if let Some(agent) = &mut tab.agent {
                if !allowed && agent.grant.is_some() {
                    agent.end(&mut tab.term, false);
                } else if allowed && agent.control == crate::agent::Control::Pending {
                    agent.control = crate::agent::Control::Active;
                }
            }
            if !allowed && tab.open_agent_on_connect.is_some_and(|l| l.grant.is_some()) {
                tab.open_agent_on_connect = None;
            }
        }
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
            if approval.allow.try_send(()).is_ok() && self.checked {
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
        self.show(
            Modal::McpSettings(Box::new(self.current_mcp_settings())),
            w,
            cx,
        );
    }

    pub(super) fn save_mcp_settings(
        &mut self,
        settings: McpSettings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if settings
            .full_access_hosts
            .iter()
            .any(|h| !self.connections.iter().any(|c| h == &TrustedHost::from(c)))
        {
            self.form_error = "连接已变化，请重新打开权限设置。".into();
            return;
        }
        let mut prefs = self.prefs.clone();
        prefs.mcp = settings.clone();
        if let Err(e) = prefs.save(&self.state.dir) {
            self.form_error = format!("权限设置未保存：{e}");
            return;
        }
        self.apply_mcp_settings(settings);
        self.dismiss(w, cx);
        self.note("已保存 MCP 权限设置");
    }

    pub(super) fn mcp_settings_body(&self, s: &McpSettings, cx: &Context<Self>) -> Div {
        let p = self.p;
        let heading = row()
            .justify_between()
            .child(label("主机授权列表", 14., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(label(
                format!(
                    "已勾选 {} / {} 台",
                    s.full_access_hosts.len(),
                    self.connections.len()
                ),
                12.,
                p.dim,
            ));
        let mut hosts = col()
            .id("mcp-hosts")
            .max_h(px(264.))
            .overflow_y_scroll()
            .bg(rgb(p.field))
            .rounded(px(8.));
        for (i, c) in self.connections.iter().enumerate() {
            let host = TrustedHost::from(c);
            let enabled = s.allows(c);
            hosts = hosts.child(
                action(cx, ("share-host", i), move |app, _, _| {
                    if let Some(Modal::McpSettings(draft)) = &mut app.modal {
                        if enabled {
                            draft.full_access_hosts.retain(|h| h != &host);
                        } else {
                            draft.full_access_hosts.push(host.clone());
                        }
                        app.form_error.clear();
                    }
                })
                .aria_label(format!("授权 {}", c.name))
                .gap(px(9.))
                .px(px(10.))
                .h(px(44.))
                .flex_shrink_0()
                .when(enabled, |item| item.bg(rgb(p.selected)))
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
        col()
            .gap(px(12.))
            .child(label(
                "勾选并保存后，所有本机 MCP 客户端都能直接连接这些主机，执行命令、读写和覆盖文件，无需再次授权或确认。",
                13.,
                p.text,
            ))
            .child(heading)
            .child(hosts)
            .child(label("未勾选的主机每次连接都需确认。修改连接后需重新勾选。", 12., p.dim))
            .when(!s.full_access_hosts.is_empty(), |body| body.child(label(
                "全权限包括上传和下载本机文件，范围不限于工作区。",
                12.,
                p.warn,
            )))
    }
}
