use super::{controls::*, *};
use crate::agent::{Agent, Control};

fn connect_prompt(host: &ConnectionInfo, connections: &[ConnectionInfo]) -> String {
    let target = [&host.name, &host.host].into_iter().find(|query| {
        crate::agent_ipc::valid_text(query, 128)
            && super::mcp::matches_manual_host(host, connections, query)
    });
    let call = match target {
        Some(name) => format!("请通过 Rusth MCP 调用 rusth_request_access，connection 使用 {}，purpose 使用「连接我指定的主机，等待任务」。",serde_json::json!(name)),
        None => "请通过 Rusth MCP 调用 rusth_connect，连接我手动打开的 Agent 终端。".into(),
    };
    format!("{call}仅在返回 pending_approval 时把配对码发给我，随后用 rusth_status 等待 ready。保留 session_id，等我给出任务再执行命令。不要自行建立 SSH 连接或索要凭据。")
}

pub(super) fn same_host(a: &ConnectionInfo, b: &ConnectionInfo) -> bool {
    a.id == b.id && a.host == b.host && a.port == b.port && a.username == b.username
}

pub(super) fn codex_config(bridge: &str, profile: Option<&str>) -> String {
    // JSON quoting also escapes backslashes in Windows paths for TOML basic strings.
    let mut config = format!(
        "[mcp_servers.rusth]\ncommand = {}\n",
        serde_json::json!(bridge)
    );
    if let Some(dir) = profile {
        config.push_str(&format!(
            "[mcp_servers.rusth.env]\nRUSTH_PROFILE = {}\n",
            serde_json::json!(dir)
        ));
    }
    config
}

impl Rusth {
    pub(super) fn show_agent_guide(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let bridge = std::env::current_exe()
            .ok()
            .map(|exe| exe.with_file_name("rusth-mcp.exe"))
            .filter(|path| path.is_file())
            .and_then(|path| path.into_os_string().into_string().ok());
        self.show(
            Modal::AgentGuide {
                bridge,
                copied: None,
            },
            w,
            cx,
        );
    }
    pub(super) fn agent_guide(
        &self,
        bridge: Option<&str>,
        copied: Option<&'static str>,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.p;
        let step = |title, text| {
            col()
                .gap(px(5.))
                .child(label(title, 14., p.text).font_weight(FontWeight::SEMIBOLD))
                .child(label(text, 13., p.dim))
        };
        let copy = |title: &'static str, value: String| {
            self.btn(
                cx,
                if copied == Some(title) {
                    "已复制"
                } else {
                    title
                },
                ButtonKind::Secondary,
                move |a, _, c| {
                    c.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    if let Some(Modal::AgentGuide { copied, .. }) = &mut a.modal {
                        *copied = Some(title);
                    }
                },
            )
            .flex_shrink_0()
        };
        let mut guide = col().gap(px(14.)).child(step(
            "1   添加本地 MCP 服务器",
            "在 AI Agent 的 MCP 设置中添加服务器。名称填 rusth，类型选 stdio，启动命令填 rusth-mcp.exe 的完整路径，参数留空。",
        ));
        if let Some(path) = bridge {
            let profile = std::env::var_os("RUSTH_PROFILE")
                .and_then(|_| std::path::absolute(&self.state.dir).ok())
                .map(|dir| dir.display().to_string());
            guide = guide.child(
                row()
                    .gap(px(8.))
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(p.field))
                    .child(
                        label(path.to_owned(), 12., p.text)
                            .font_family("Consolas")
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_ellipsis_middle(),
                    )
                    .child(copy("复制路径", path.into())),
            );
            if let Some(dir) = &profile {
                guide = guide.child(label(
                    format!("请为服务器设置环境变量 RUSTH_PROFILE={dir}"),
                    12.,
                    p.dim,
                ));
            }
            guide = guide.child(
                row().gap(px(12.))
                    .child(label("使用 Codex 时，也可以直接在 ~/.codex/config.toml 中添加或更新 rusth 配置。", 12., p.dim).min_w_0().flex_1())
                    .child(copy("复制 Codex 配置", codex_config(path, profile.as_deref()))),
            );
        } else {
            guide = guide.child(label("未在 Rusth 目录中找到 rusth-mcp.exe。请安装完整的 Rusth，或在源码目录运行 cargo build --locked --bins 后重新打开指南。", 13., p.warn));
        }
        guide
            .child(step(
                "2   让 Agent 申请连接",
                "告诉 Agent「通过 Rusth 连接〈连接名称〉，查看主机名」。将〈连接名称〉替换为已保存的连接名、主机名或 IP 地址。若有多个匹配项，在授权窗口中选择。也可右键主机，选择「Agent 控制」复制连接提示词。",
            ))
            .child(step(
                "3   查看授权状态",
                "仅在收到授权提示时核对配对码和目标主机。标准模式下，右键开启控制后精确指定主机即可直接连接。可在「权限设置」管理可信客户端和主机。",
            ))
    }
    fn focus_existing_agent(
        &mut self,
        host: &ConnectionInfo,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(existing) = self
            .sessions
            .iter()
            .find(|t| same_host(&t.c, host) && t.agent.as_ref().is_some_and(Agent::locked))
        {
            self.select(existing.id, w, cx);
            return true;
        }
        false
    }
    pub(super) fn open_host_agent(
        &mut self,
        host: ConnectionInfo,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mcp.is_none() {
            self.show(Modal::EnableMcp(host, None), w, cx);
            return;
        }
        self.connect_agent(host, Launch::manual(), w, cx);
    }
    pub(super) fn connect_agent(
        &mut self,
        host: ConnectionInfo,
        launch: Launch,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus_existing_agent(&host, w, cx) {
            return;
        }
        let parent = self
            .sessions
            .iter_mut()
            .filter(|t| t.agent.is_none() && t.failed.is_none() && same_host(&t.c, &host))
            .max_by_key(|t| t.term.online);
        if let Some(t) = parent {
            let id = t.id;
            if t.term.online {
                self.launch_agent(id, launch, w, cx);
            } else {
                if t.open_agent_on_connect.is_some() {
                    return;
                }
                t.open_agent_on_connect = Some(launch);
                if launch.switch || t.trust.is_some() {
                    self.select(id, w, cx);
                }
            }
        } else {
            self.start(host, None, Some(LoginTarget::Agent(launch)), None, w, cx);
        }
    }
    pub(super) fn open_agent(&mut self, parent: Id, w: &mut Window, cx: &mut Context<Self>) {
        self.launch_agent(parent, Launch::manual(), w, cx);
    }
    pub(super) fn launch_agent(
        &mut self,
        parent: Id,
        launch: Launch,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self
            .get(parent)
            .filter(|t| t.term.online && t.agent.is_none())
        else {
            return;
        };
        let c = source.c.clone();
        if self.mcp.is_none() {
            if launch.grant.is_none() {
                self.show(Modal::EnableMcp(c, Some(parent)), w, cx);
            }
            return;
        }
        if launch.grant.is_some_and(|g| g.expired()) || self.focus_existing_agent(&c, w, cx) {
            return;
        }
        self.serial += 1;
        let id = self.serial;
        let nonce = uuid::Uuid::new_v4();
        let mut agent = Agent::new(parent, nonce);
        if let Some(grant) = launch.grant {
            agent.control = Control::Active;
            agent.grant = Some(grant);
        }
        agent.start(id, nonce, self.state.clone(), self.tx.clone());
        let mut tab = Session::new(id, c, None);
        tab.term.read_only = true;
        tab.agent = Some(agent);
        self.sessions.push(tab);
        if launch.switch {
            self.select(id, w, cx);
        } else {
            self.note("已在后台打开 Agent 终端");
        }
    }
    pub(super) fn stop_children(&mut self, parent: Id) {
        for t in &mut self.sessions {
            if let Some(a) = &mut t.agent {
                if t.id != parent && a.parent == parent && a.control != Control::Stopped {
                    a.end(&mut t.term, true);
                    t.failed = Some("原 SSH 会话已断开".into());
                }
            }
        }
    }
    pub(super) fn suspend_automation(&mut self, id: Id) {
        if self.prefs.mcp.mode != prefs::McpMode::Automation {
            return;
        }
        let Some(host) = self
            .sessions
            .iter()
            .find(|s| {
                s.agent
                    .as_ref()
                    .is_some_and(|a| (s.id == id || a.parent == id) && a.locked())
                    || s.id == id && s.open_agent_on_connect.is_some()
            })
            .map(|s| &s.c)
        else {
            return;
        };
        if self.prefs.mcp.visible(host) && !self.prefs.mcp.suspended.contains(&host.id) {
            self.prefs.mcp.suspended.push(host.id.clone());
            self.store();
            self.note("已暂停此主机的自动授权。可在 MCP 权限设置中重新启用。");
        }
    }
    pub(super) fn change_control(&mut self, id: Id, control: Control, cx: &mut Context<Self>) {
        if matches!(control, Control::Manual | Control::Stopped) {
            self.suspend_automation(id);
        }
        let Some(t) = self.tab(id) else { return };
        let Some(a) = &mut t.agent else { return };
        use Control::*;
        match (a.control, control) {
            (Pending, Active) if a.started.elapsed() >= Duration::from_secs(120) => {
                a.end(&mut t.term, false)
            }
            (Pending | Paused, Active)
                if t.term.online && a.output.ready && a.grant.is_some_and(|g| !g.expired()) =>
            {
                a.control = Active
            }
            (Active, Paused) => {
                a.cancel_transfer();
                a.control = Paused;
            }
            (_, Manual) if a.locked() => a.end(&mut t.term, false),
            (_, Stopped) => a.end(&mut t.term, a.parent != id),
            _ => return,
        }
        cx.notify();
    }
    pub(super) fn agent_bar(&self, t: &Session, a: &Agent, cx: &Context<Self>) -> Div {
        use Control::*;
        let p = self.p;
        let id = t.id;
        let (status, color) = match a.control {
            Stopped => (
                t.failed
                    .clone()
                    .unwrap_or_else(|| "已停止 · 保留终端记录".into()),
                p.dim,
            ),
            Manual => ("手动控制 · Agent 授权已结束".into(), p.dim),
            _ if !a.output.ready => ("正在启动 Bash 终端…".into(), p.info),
            Waiting if self.prefs.mcp.mode == prefs::McpMode::Strict => {
                ("等待 Agent 连接 · 需核对配对码".into(), p.info)
            }
            Waiting => (
                "等待 Agent 连接 · 精确匹配此主机的申请将直接授权".into(),
                p.info,
            ),
            Pending => (
                format!(
                    "核对配对码 {} · 允许执行命令、读取输出、读取和上传文件",
                    a.pairing
                ),
                p.warn,
            ),
            Paused if a.output.running => ("已暂停后续命令 · 当前命令仍在运行".into(), p.warn),
            Paused => ("已暂停 · 暂不向 Agent 返回输出".into(), p.warn),
            Active if a.grant.is_some_and(|g| self.peers.disconnected(g.client)) => {
                ("连接中断 · 等待同一客户端恢复".into(), p.warn)
            }
            Active if a.transfer_busy() => {
                let job = a.transfer_status().unwrap();
                let state = match job["state"].as_str() {
                    Some("pending_approval") => "等待文件授权",
                    Some("downloading") => "下载中",
                    _ => "上传中",
                };
                let total = job["total"].as_u64().unwrap_or(0);
                let done = job["transferred"].as_u64().unwrap_or(0);
                let progress = done
                    .saturating_mul(100)
                    .checked_div(total)
                    .map_or_else(|| state.into(), |percent| format!("{state} · {percent}%"));
                (progress, p.accent)
            }
            Active if a.output.running => (
                format!("执行中 · {} 秒", a.started.elapsed().as_secs()),
                p.accent,
            ),
            Active => match a.output.exit {
                Some(code) => (
                    format!("已完成 · 退出码 {code}"),
                    if code == 0 { p.accent } else { p.bad },
                ),
                None => ("已授权 · 等待命令".into(), p.accent),
            },
        };
        let button = |text, primary, next| {
            self.btn(
                cx,
                text,
                if primary {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                move |a, _, c| a.change_control(id, next, c),
            )
        };
        let mut bar = row()
            .h(px(46.))
            .flex_shrink_0()
            .px(px(14.))
            .gap(px(9.))
            .bg(rgb(p.bar))
            .child(ico("terminal", 16., color))
            .child(label("Agent", 13., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(label(status, 12., color).min_w_0().truncate());
        if a.control == Waiting && a.output.ready {
            let prompt = connect_prompt(&t.c, &self.connections);
            bar = bar.child(self.btn(
                cx,
                "复制连接提示词",
                ButtonKind::Secondary,
                move |a, _, c| {
                    c.write_to_clipboard(ClipboardItem::new_string(prompt.clone()));
                    a.note("已复制连接提示词，请粘贴到 AI Agent 对话中");
                },
            ));
        }
        if a.transfer_busy() && a.control == Active {
            bar = bar.child(spacer()).child(self.btn(
                cx,
                "取消传输",
                ButtonKind::Secondary,
                move |app, _, _| {
                    if let Some(agent) = app.tab(id).and_then(|t| t.agent.as_mut()) {
                        agent.cancel_transfer();
                    }
                },
            ));
        } else if matches!(a.control, Active | Paused) && !a.command.is_empty() {
            bar = bar.child(
                label(a.command.clone(), 12., p.dim)
                    .font_family("Consolas")
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            );
        } else {
            bar = bar.child(spacer());
        }
        match a.control {
            Pending if a.output.ready => bar
                .child(button("允许本次连接", true, Active))
                .child(button("拒绝", false, Stopped)),
            Active | Paused => bar
                .child(if a.control == Active {
                    button("暂停", false, Paused)
                } else {
                    button("继续", true, Active)
                })
                .child(button("接管", false, Manual))
                .child(button("停止", false, Stopped)),
            Stopped => bar.child(self.btn(
                cx,
                "关闭标签页",
                ButtonKind::Secondary,
                move |a, w, c| a.close(id, w, c),
            )),
            Manual => bar,
            _ => bar.child(button("取消", false, Stopped)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::codex_config;

    #[test]
    fn codex_config_quotes_windows_paths_and_only_includes_custom_profiles() {
        let bridge = r"C:\程序 Files\Rusth\rusth-mcp.exe";
        let command =
            "[mcp_servers.rusth]\ncommand = \"C:\\\\程序 Files\\\\Rusth\\\\rusth-mcp.exe\"\n";
        assert_eq!(codex_config(bridge, None), command);
        assert_eq!(
            codex_config(bridge, Some(r"D:\Rusth 测试")),
            format!("{command}[mcp_servers.rusth.env]\nRUSTH_PROFILE = \"D:\\\\Rusth 测试\"\n")
        );
    }
}
