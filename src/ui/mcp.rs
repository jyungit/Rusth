use super::{agent_control::same_host, controls::*, *};
use crate::{
    agent::{Agent, Control, Event, Grant, Server},
    agent_ipc::{valid_text, Request},
};
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) struct Launch {
    pub grant: Option<Grant>,
    pub switch: bool,
}
impl Launch {
    pub fn manual() -> Self {
        Self {
            grant: None,
            switch: true,
        }
    }
}

#[derive(Clone)]
pub(super) struct Access {
    client: Uuid,
    query: String,
    candidates: Arc<[ConnectionInfo]>,
    selected: Option<usize>,
    source: String,
    purpose: String,
    pairing: String,
    requested: Instant,
    pub(super) duration: usize,
    expanded: bool,
    pub(super) independent: bool,
    pub(super) switch: bool,
    pub(super) reusable: Option<Id>,
}
const DURATIONS: [(&str, u64); 3] = [("仅本次任务", 0), ("15 分钟", 900), ("1 小时", 3600)];

// Keep all ties in the best matching tier, in library order.
fn matching_hosts(connections: &[ConnectionInfo], query: &str) -> Vec<ConnectionInfo> {
    let query = query.trim().to_lowercase();
    let mut matches = Vec::new();
    if query.is_empty() {
        return matches;
    }
    let mut best = 0;
    for host in connections {
        let name = host.name.to_lowercase();
        let address = host.host.to_lowercase();
        let rank = if name == query {
            3
        } else if address == query {
            2
        } else if name.contains(&query) || address.contains(&query) {
            1
        } else {
            continue;
        };
        if rank > best {
            matches.clear();
            best = rank;
        }
        if rank == best {
            matches.push(host.clone());
        }
    }
    matches
}

impl Access {
    fn pending(&self) -> Value {
        json!({"state":"pending_approval","pairing_id":self.pairing})
    }
    pub(super) fn host(&self) -> Option<&ConnectionInfo> {
        self.candidates.get(self.selected?)
    }
    fn choose(&mut self, index: Option<usize>, sessions: &[Session]) {
        self.selected = index;
        self.independent = true;
        self.reusable = self.host().and_then(|host| {
            let mut eligible = sessions
                .iter()
                .filter(|t| same_host(&t.c, host) && t.agent.is_none() && t.term.ready());
            eligible
                .next()
                .filter(|_| eligible.next().is_none())
                .map(|t| t.id)
        });
    }
}

impl Rusth {
    pub(super) fn enable_mcp(&mut self) -> bool {
        if self.mcp.is_some() {
            return true;
        }
        match Server::start(&self.state, self.tx.clone()) {
            Ok(listener) => {
                self.mcp = Some(listener);
                self.prefs.mcp_enabled = true;
                true
            }
            Err(e) => {
                self.prefs.mcp_enabled = false;
                self.error(format!("MCP 服务器启动失败，{e}"));
                false
            }
        }
    }
    pub(super) fn toggle_mcp(&mut self, cx: &mut Context<Self>) {
        if self.mcp.is_some() {
            self.mcp = None;
            self.prefs.mcp_enabled = false;
            for t in &mut self.sessions {
                t.open_agent_on_connect = None;
                if let Some(a) = &mut t.agent {
                    if a.locked() {
                        a.end(&mut t.term, a.parent != t.id);
                    }
                }
            }
        } else if !self.enable_mcp() {
            return;
        }
        self.store();
        cx.notify();
    }
    pub(super) fn agent_event(
        &mut self,
        server: Uuid,
        client: Uuid,
        event: Event,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mcp.as_ref().is_none_or(|s| s.id != server) {
            return;
        }
        match event {
            Event::ListenerFailed => {
                self.toggle_mcp(cx);
                self.error("MCP 服务器意外停止，请重新启用");
            }
            Event::Disconnected => self.revoke_client(client, w, cx),
            Event::Request(req, reply) => {
                if !reply.is_closed() {
                    let response = self.agent_request(client, req, w, cx);
                    let _ = reply.send(response);
                }
            }
        }
    }
    fn agent_request(
        &mut self,
        client: Uuid,
        req: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Value {
        if let Some(t) = self
            .sessions
            .iter_mut()
            .find(|s| s.agent.as_ref().is_some_and(Agent::locked))
        {
            let agent = t.agent.as_mut().unwrap();
            if agent.control == Control::Waiting && matches!(req, Request::Connect) {
                agent.grant = Some(Grant {
                    client,
                    expires: None,
                });
            }
            if agent.grant.is_none_or(|g| g.client != client) {
                return json!({"error":"已有其他 Agent 终端或申请，请在 Rusth 中确认"});
            }
            return agent.respond(&mut t.term, req);
        }
        if matches!(req, Request::Release) {
            self.revoke_client(client, w, cx);
            return json!({"state":"released"});
        }
        if let Some(Modal::Access(access)) = &self.modal {
            if access.client == client && matches!(req, Request::Status | Request::Connect) {
                return access.pending();
            }
        }
        let pending = self
            .sessions
            .iter()
            .filter_map(|s| s.open_agent_on_connect)
            .next()
            .or(match self.modal {
                Some(Modal::Password(_, Some(LoginTarget::Agent(l)))) => Some(l),
                _ => None,
            });
        if let Some(launch) = pending {
            if launch.grant.is_some_and(|g| g.client == client)
                && matches!(req, Request::Status | Request::Connect)
            {
                return json!({"state":"connecting"});
            }
            return json!({"error":"正在连接，请等待 Rusth 完成登录"});
        }
        if matches!(req, Request::Connect) {
            return json!({"error":"请在 Rusth 中右键主机卡片选择「Agent 控制」，或用 rusth_request_access 申请授权"});
        }
        let Request::Access {
            source,
            connection,
            purpose,
        } = req
        else {
            return json!({"state":"denied","error":"请求被拒绝、连接失败或授权已结束"});
        };
        if self.modal.is_some() || self.saving {
            return json!({"error":"Rusth 正在处理其他请求，请稍后再试"});
        }
        if !valid_text(&source, 64) || !valid_text(&connection, 128) || !valid_text(&purpose, 200) {
            return json!({"error":"请提供有效的来源、连接关键词和操作目的"});
        }
        let candidates = matching_hosts(&self.connections, &connection);
        if candidates.is_empty() {
            return json!({"error":"未找到匹配的连接，请向用户确认连接名称或主机地址的关键词"});
        }
        let mut access = Access {
            client,
            source,
            purpose,
            query: connection.trim().to_owned(),
            candidates: candidates.into(),
            selected: None,
            pairing: Uuid::new_v4().simple().to_string()[..8].to_owned(),
            requested: Instant::now(),
            duration: 0,
            expanded: false,
            independent: true,
            switch: true,
            reusable: None,
        };
        if access.candidates.len() == 1 {
            access.choose(Some(0), &self.sessions);
        }
        let pending = access.pending();
        self.show(Modal::Access(Box::new(access)), w, cx);
        w.activate_window();
        pending
    }
    pub(super) fn approve_access(
        &mut self,
        access: Access,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = access.host() else { return };
        if self.mcp.is_none()
            || access.requested.elapsed() >= Duration::from_secs(120)
            || !self
                .connections
                .iter()
                .any(|h| same_host(h, host) && h.updated_at == host.updated_at)
            || self
                .sessions
                .iter()
                .any(|s| s.agent.as_ref().is_some_and(Agent::locked))
        {
            self.dismiss(w, cx);
            self.error("请求已过期或连接已变化，请重新申请");
            return;
        }
        let seconds = DURATIONS[access.duration].1;
        let grant = Grant {
            client: access.client,
            expires: (seconds != 0).then(|| Instant::now() + Duration::from_secs(seconds)),
        };
        self.dismiss(w, cx);
        if access.independent {
            self.connect_agent(
                host.clone(),
                Launch {
                    grant: Some(grant),
                    switch: access.switch,
                },
                w,
                cx,
            );
        } else {
            let Some(t) = access
                .reusable
                .and_then(|id| self.tab(id))
                .filter(|t| t.agent.is_none() && same_host(&t.c, host) && t.term.ready())
            else {
                self.error("原终端已不在空闲提示符，请重新申请");
                return;
            };
            let id = t.id;
            let nonce = Uuid::new_v4();
            let mut agent = Agent::new(id, nonce);
            agent.grant = Some(grant);
            agent.control = Control::Active;
            t.term.read_only = true;
            if !t
                .term
                .agent_input(&format!("{}\r", rusth_core::ssh::agent_shell(nonce)))
            {
                t.term.read_only = false;
                self.error("无法使用原终端");
                return;
            }
            t.agent = Some(agent);
            if access.switch {
                self.select(id, w, cx);
            }
        }
    }
    fn revoke_client(&mut self, client: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let mut dismiss = match &self.modal {
            Some(Modal::Access(a)) => a.client == client,
            Some(Modal::Password(_, Some(LoginTarget::Agent(l)))) => {
                l.grant.is_some_and(|g| g.client == client)
            }
            _ => false,
        };
        for t in &mut self.sessions {
            if t.open_agent_on_connect
                .and_then(|l| l.grant)
                .is_some_and(|g| g.client == client)
            {
                t.open_agent_on_connect = None;
                dismiss |= matches!(self.modal, Some(Modal::Host(id, ..)) if id == t.id);
            }
            if let Some(a) = &mut t.agent {
                if a.grant.is_some_and(|g| g.client == client) {
                    a.end(&mut t.term, false);
                }
            }
        }
        if dismiss {
            self.cancel_modal(w, cx);
        }
    }
    pub(super) fn expire_access(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(&self.modal, Some(Modal::Access(a)) if a.requested.elapsed() >= Duration::from_secs(120))
        {
            self.dismiss(w, cx);
            self.note("Agent 申请已过期");
        }
        let expired = self
            .sessions
            .iter()
            .filter_map(|s| {
                s.agent
                    .as_ref()
                    .and_then(|a| a.grant)
                    .or_else(|| s.open_agent_on_connect.and_then(|l| l.grant))
            })
            .chain(match self.modal {
                Some(Modal::Password(_, Some(LoginTarget::Agent(l)))) => l.grant,
                _ => None,
            })
            .find(|g| g.expired());
        if let Some(grant) = expired {
            self.revoke_client(grant.client, w, cx);
            self.note("Agent 授权已到期，已交还控制权");
            cx.notify();
        }
        for t in &mut self.sessions {
            if t.agent
                .as_ref()
                .is_some_and(|a| a.parent == t.id && !a.locked())
            {
                t.agent = None;
                cx.notify();
            }
        }
    }
    fn access_target(&self, a: &Access, cx: &Context<Self>) -> Div {
        let p = self.p;
        let details = |host: &ConnectionInfo| {
            col()
                .flex_1()
                .min_w_0()
                .child(label(host.name.clone(), 13., p.text).font_weight(FontWeight::SEMIBOLD))
                .child(label(
                    format!("{}@{}:{}", host.username, host.host, host.port),
                    12.,
                    p.dim,
                ))
        };
        let choose = |index| {
            move |app: &mut Self, _: &mut Window, _: &mut Context<Self>| {
                if let Some(Modal::Access(access)) = &mut app.modal {
                    access.choose(index, &app.sessions);
                }
            }
        };
        let mut target = row()
            .items_start()
            .gap(px(10.))
            .child(label("目标连接", 13., p.dim).w(px(76.)).flex_shrink_0());
        if let Some(host) = a.host() {
            target = target.child(details(host));
            if a.candidates.len() > 1 {
                target = target.child(self.btn(cx, "重新选择", false, choose(None)));
            }
            return target;
        }
        let mut choices = col()
            .id("access-targets")
            .max_h(px(172.))
            .overflow_y_scroll()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(p.line));
        for (i, host) in a.candidates.iter().enumerate() {
            choices = choices.child(
                action(cx, ("access-target", i), choose(Some(i)))
                    .aria_label(host.name.clone())
                    .flex_shrink_0()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(7.))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(ico("server", 16., p.dim))
                    .child(details(host))
                    .child(ico("chevron-right", 14., p.dim)),
            );
        }
        target.child(
            col()
                .min_w_0()
                .flex_1()
                .gap(px(8.))
                .child(label(
                    format!("匹配到 {} 个连接，请选择一个", a.candidates.len()),
                    13.,
                    p.text,
                ))
                .child(choices),
        )
    }
    pub(super) fn access_body(&self, a: &Access, cx: &Context<Self>) -> Div {
        let p = self.p;
        let field = |key: &'static str, value: String| {
            row()
                .gap(px(10.))
                .child(label(key, 13., p.dim).w(px(76.)).flex_shrink_0())
                .child(label(value, 13., p.text).flex_1().min_w_0())
        };
        let body = col()
            .gap(px(14.))
            .child(field("请求来源", format!("{}（客户端自报）", a.source)))
            .child(field("操作目的", a.purpose.clone()))
            .child(field("配对码", a.pairing.clone()))
            .when(a.host().is_none_or(|host| host.name != a.query), |b| {
                b.child(field("连接关键词", a.query.clone()))
            })
            .child(self.access_target(a, cx));
        if a.host().is_none() {
            return body;
        }
        let mut duration = col().gap(px(3.)).w(px(170.)).child(
            action(cx, "授权期限", |app, _, _| {
                if let Some(Modal::Access(a)) = &mut app.modal {
                    a.expanded = !a.expanded;
                }
            })
            .h(px(32.))
            .px(px(10.))
            .rounded(px(6.))
            .bg(rgb(p.raised))
            .border_1()
            .border_color(rgb(p.line))
            .justify_between()
            .child(label(DURATIONS[a.duration].0, 13., p.text))
            .child(ico("chevron-down", 14., p.dim)),
        );
        if a.expanded {
            for (index, (name, _)) in DURATIONS.into_iter().enumerate() {
                let selected_bg = (a.duration == index).then_some(p.selected);
                duration = duration.child(self.option(cx, name, selected_bg, move |app, _, _| {
                    if let Some(Modal::Access(a)) = &mut app.modal {
                        a.duration = index;
                        a.expanded = false;
                    }
                }));
            }
        }
        let check = |title: &'static str, on, enabled: bool, toggle: fn(&mut Access)| {
            action(cx, title, move |app, _, _| {
                if let Some(Modal::Access(a)) = &mut app.modal {
                    if enabled {
                        toggle(a);
                    }
                }
            })
            .gap(px(8.))
            .when(!enabled, |b| b.opacity(0.65).cursor_default())
            .child(self.check(on))
            .child(label(title, 13., p.text))
        };
        body.child(
            row()
                .items_start()
                .gap(px(10.))
                .child(label("授权期限", 13., p.dim).w(px(76.)).mt(px(6.)))
                .child(duration),
        )
        .child(check(
            "创建独立终端",
            a.independent,
            a.reusable.is_some(),
            |a| a.independent = !a.independent,
        ))
        .when(a.reusable.is_none(), |b| {
            b.child(label(
                "仅当目标连接有一个空闲终端时，才可取消勾选。",
                12.,
                p.dim,
            ))
        })
        .when(!a.independent, |b| {
            b.child(label(
                "将在现有终端中启动 Bash 子 Shell。接管后可输入 exit 返回原 Shell。",
                12.,
                p.warn,
            ))
        })
        .child(check(
            "自动切换到 Agent 标签页",
            a.switch,
            true,
            |a| a.switch = !a.switch,
        ))
        .child(label(
            "请核对配对码。授权后该客户端可以执行命令并读取输出，操作目的仅供参考。",
            12.,
            p.dim,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{matching_hosts, AuthMethod, ConnectionInfo, Uuid};

    fn host(name: &str, address: &str) -> ConnectionInfo {
        ConnectionInfo {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            host: address.into(),
            port: 22,
            username: "tester".into(),
            auth_method: AuthMethod::Password,
            has_saved_secret: false,
            shell_integration: Default::default(),
            key_path: None,
            updated_at: String::new(),
        }
    }

    #[test]
    fn name_or_address_fragments_match_once_per_connection() {
        let hosts = [
            host("生产 Ubuntu", "192.0.2.140"),
            host("备用 140", "dev140.example.org"),
        ];
        assert_eq!(matching_hosts(&hosts, " 140 ").len(), 2);
        for query in ["生产", "ubUN", "2.140"] {
            let found = matching_hosts(&hosts, query);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].id, hosts[0].id);
        }
        assert_eq!(matching_hosts(&hosts, "DEV140")[0].id, hosts[1].id);
        for query in ["", "  ", "tester", "*", "unknown"] {
            assert!(matching_hosts(&hosts, query).is_empty());
        }
    }

    #[test]
    fn exact_name_precedes_exact_host_and_ties_require_selection() {
        let hosts = [
            host("Ubuntu-dev", "dev.example.org"),
            host("primary", "Ubuntu"),
            host("mirror", "ubuntu"),
            host("Ubuntu", "192.0.2.140"),
            host("Ubuntu", "192.0.2.141"),
        ];
        let found = matching_hosts(&hosts[..3], "ubuntu");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, hosts[1].id);
        assert_eq!(found[1].id, hosts[2].id);
        let found = matching_hosts(&hosts[..4], " UBUNTU ");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, hosts[3].id);
        let found = matching_hosts(&hosts, "Ubuntu");
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|h| h.name == "Ubuntu"));
    }
}
