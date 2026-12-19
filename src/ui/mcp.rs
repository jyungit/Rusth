use super::{agent_control::same_host, controls::*, *};
use crate::prefs::McpMode;
use crate::{
    agent::{Agent, Control, Event, Grant, Server},
    agent_ipc::{valid_text, Request},
};
use serde_json::{json, Value};
use uuid::Uuid;

// Each bridge channel has its own ephemeral signing key. A reconnect can
// restore only that channel, even when the same program controls many hosts.
struct Binding {
    peer: crate::agent::Peer,
    pipe: Uuid,
    owner: Uuid,
    detached_until: Option<Instant>,
}
#[derive(Default)]
pub(super) struct Peers(Vec<Binding>);

impl Peers {
    fn identify(&mut self, pipe: Uuid, peer: crate::agent::Peer, mode: McpMode) {
        if mode != McpMode::Strict {
            if let Some(binding) = self.0.iter_mut().find(|b| {
                b.peer == peer && b.detached_until.is_none_or(|until| until > Instant::now())
            }) {
                binding.pipe = pipe;
                binding.detached_until = None;
                return;
            }
        }
        self.0.push(Binding {
            peer,
            pipe,
            owner: Uuid::new_v4(),
            detached_until: None,
        });
    }

    fn owner(&self, pipe: Uuid) -> Uuid {
        self.0
            .iter()
            .find(|b| b.pipe == pipe)
            .map_or(pipe, |b| b.owner)
    }

    fn signer(&self, owner: Uuid) -> Option<[u8; 32]> {
        self.0
            .iter()
            .find(|b| b.owner == owner)
            .and_then(|b| b.peer.signer)
    }

    pub(super) fn disconnected(&self, owner: Uuid) -> bool {
        self.0
            .iter()
            .any(|b| b.owner == owner && b.detached_until.is_some())
    }

    fn detach(&mut self, owner: Uuid, grace: Option<Duration>) -> bool {
        if let Some(index) = self.0.iter().position(|b| b.owner == owner) {
            if let Some(time) = grace {
                self.0[index].detached_until = Some(Instant::now() + time);
                return true;
            }
            self.0.swap_remove(index);
        }
        false
    }
}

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

pub(super) fn matches_manual_host(
    host: &ConnectionInfo,
    connections: &[ConnectionInfo],
    query: &str,
) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return false;
    }
    let matches =
        |c: &ConnectionInfo| c.name.to_lowercase() == query || c.host.to_lowercase() == query;
    let mut candidates = connections.iter().filter(|c| matches(c));
    matches(host)
        && candidates.next().is_some_and(|c| same_host(c, host))
        && candidates.next().is_none()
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
            if sessions.iter().any(|t| {
                same_host(&t.c, host)
                    && (t.agent.as_ref().is_some_and(Agent::locked)
                        || t.open_agent_on_connect.is_some())
            }) {
                return None;
            }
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
            self.peers.0.clear();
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
        let pipe = client;
        let client = self.peers.owner(pipe);
        match event {
            Event::Identified(peer) => self.peers.identify(pipe, peer, self.prefs.mcp.mode),
            Event::ListenerFailed => {
                self.toggle_mcp(cx);
                self.error("MCP 服务器意外停止，请重新启用");
            }
            Event::Disconnected => {
                let active = self.sessions.iter().find(|t| {
                    t.agent.as_ref().is_some_and(|a| {
                        matches!(a.control, Control::Active | Control::Paused)
                            && a.grant.is_some_and(|g| g.client == client && !g.expired())
                    })
                });
                let grace = active
                    .filter(|_| self.prefs.mcp.mode != McpMode::Strict)
                    .map(|_| Duration::from_secs(30));
                if !self.peers.detach(client, grace) {
                    self.revoke_client(client, w, cx);
                }
            }
            Event::Request(Request::File { transfer }, reply) => {
                if reply.is_closed() {
                    return;
                }
                if let Some(t) = self.sessions.iter_mut().find(|s| {
                    s.agent
                        .as_ref()
                        .and_then(|a| a.grant)
                        .is_some_and(|g| g.client == client)
                }) {
                    let (approval, prompt) = mcp_settings::file_permission(
                        &transfer,
                        t,
                        t.agent.as_ref().unwrap(),
                        &self.prefs.mcp,
                        self.peers.signer(client),
                        client,
                        self.modal.is_some() || self.saving,
                    );
                    t.agent.as_mut().unwrap().start_transfer(
                        self.state.clone(),
                        client,
                        t.term.online,
                        transfer,
                        reply,
                        approval,
                    );
                    if let Some(consent) = prompt.filter(|c| !c.allow.is_closed()) {
                        self.show(Modal::FileAccess(consent), w, cx);
                        w.activate_window();
                    }
                } else {
                    let _ = reply.send(json!({"error":"请先获得 Agent 终端授权"}));
                }
            }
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
        if matches!(req, Request::ListConnections) {
            let settings = &self.prefs.mcp;
            let signer = self.peers.signer(client);
            let trusted = settings.trusted(signer);
            let connections: Vec<_> = self.connections.iter()
                .filter(|host| trusted && settings.visible(host))
                .map(|host| json!({"name":host.name,"host":host.host,"port":host.port,
                    "auto_connect": settings.automatic(host,signer).is_some() && matches_manual_host(host,&self.connections,&host.name)}))
                .collect();
            return json!({"connections":connections,"trusted_client":trusted});
        }
        // Route existing grants by pipe ownership, never by the selected tab.
        if let Some(t) = self.sessions.iter_mut().find(|s| {
            s.agent
                .as_ref()
                .and_then(|a| a.grant)
                .is_some_and(|g| g.client == client)
        }) {
            let agent = t.agent.as_mut().unwrap();
            let request = match &req {
                Request::Access { connection, .. } => {
                    if !matches_manual_host(&t.c, &self.connections, connection) {
                        return json!({"error":"当前会话已绑定另一目标，请使用新的连接申请"});
                    }
                    Request::Status
                }
                _ => req,
            };
            return agent.respond(&mut t.term, request);
        }
        if matches!(req, Request::Release | Request::ForceRelease) {
            self.revoke_client(client, w, cx);
            return json!({"state":"released"});
        }
        if let Some(Modal::Access(access)) = &self.modal {
            if access.client == client {
                if matches!(req, Request::Status | Request::Connect)
                    || matches!(&req, Request::Access{connection,..} if connection.trim().to_lowercase()==access.query.to_lowercase())
                {
                    return access.pending();
                }
                return json!({"error":"正在等待授权","code":"pending_approval"});
            }
        }
        let connecting = self
            .sessions
            .iter()
            .filter_map(|s| s.open_agent_on_connect)
            .chain(match self.modal {
                Some(Modal::Password(_, Some(LoginTarget::Agent(l)))) => Some(l),
                _ => None,
            })
            .any(|l| l.grant.is_some_and(|g| g.client == client && !g.expired()));
        if connecting {
            return if matches!(
                req,
                Request::Status | Request::Connect | Request::Access { .. }
            ) {
                json!({"state":"connecting"})
            } else {
                json!({"error":"正在连接，请等待 Rusth 完成登录"})
            };
        }
        if matches!(req, Request::Connect) {
            let mut waiting = self.sessions.iter_mut().filter(|s| {
                s.agent
                    .as_ref()
                    .is_some_and(|a| a.control == Control::Waiting && a.grant.is_none())
            });
            let Some(t) = waiting.next() else {
                return json!({"error":"请在 Rusth 中选择「Agent 控制」，或用 rusth_request_access 申请授权"});
            };
            if waiting.next().is_some() {
                return json!({"error":"多个终端正在等待，请用 rusth_request_access 指定主机","code":"ambiguous"});
            }
            let agent = t.agent.as_mut().unwrap();
            agent.grant = Some(Grant {
                automated: false,
                client,
                expires: None,
            });
            return agent.respond(&mut t.term, Request::Connect);
        }
        let Request::Access {
            source,
            connection,
            purpose,
        } = req
        else {
            return json!({"state":"denied","error":"请求被拒绝、连接失败或授权已结束"});
        };
        if !valid_text(&source, 64) || !valid_text(&connection, 128) || !valid_text(&purpose, 200) {
            return json!({"error":"请提供有效的来源、连接关键词和操作目的"});
        }
        let candidates = matching_hosts(&self.connections, &connection);
        let exact = candidates
            .first()
            .filter(|c| matches_manual_host(c, &self.connections, &connection));
        if let Some(host) = exact {
            let auto = self.prefs.mcp.automatic(host, self.peers.signer(client));
            let grant = Grant {
                automated: auto.is_some(),
                client,
                expires: None,
            };
            let manual = self.prefs.mcp.mode != McpMode::Strict;
            if let Some(t) = self
                .sessions
                .iter_mut()
                .find(|s| same_host(&s.c, host) && s.agent.as_ref().is_some_and(Agent::locked))
            {
                if t.c.updated_at != host.updated_at {
                    return json!({"error":"此连接已修改，请关闭旧的 Agent 终端后重新打开","code":"target_changed"});
                }
                let agent = t.agent.as_mut().unwrap();
                if agent.control != Control::Waiting || agent.grant.is_some() {
                    return json!({"error":"此目标已有其他 Agent 控制，请先结束该任务","code":"target_busy"});
                }
                agent.grant = Some(grant);
                if manual {
                    agent.control = Control::Active;
                }
                let response = agent.respond(&mut t.term, Request::Connect);
                if !manual && self.modal.is_none() {
                    let id = t.id;
                    self.select(id, w, cx);
                    w.activate_window();
                }
                cx.notify();
                return response;
            }
            let pending = self
                .sessions
                .iter_mut()
                .filter(|s| same_host(&s.c, host))
                .find_map(|s| s.open_agent_on_connect.as_mut())
                .or_else(|| match &mut self.modal {
                    Some(Modal::Password(c, Some(LoginTarget::Agent(l)))) if same_host(c, host) => {
                        Some(l)
                    }
                    _ => None,
                });
            if let Some(launch) = pending {
                if manual && launch.grant.is_none() {
                    launch.grant = Some(grant);
                    return json!({"state":"connecting"});
                }
                return json!({"error":"此主机正在连接，请稍后再申请","code":"target_busy"});
            }
            if auto.is_some() && self.modal.is_none() && !self.saving {
                self.connect_agent(
                    host.clone(),
                    Launch {
                        grant: Some(grant),
                        switch: false,
                    },
                    w,
                    cx,
                );
                return json!({"state":"connecting"});
            }
        }
        if self.modal.is_some() || self.saving {
            return json!({"error":"Rusth 正在处理其他请求，请稍后再试","code":"busy"});
        }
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
            || self.sessions.iter().any(|s| {
                same_host(&s.c, host)
                    && (s.agent.as_ref().is_some_and(|a| {
                        a.locked() && (a.control != Control::Waiting || a.grant.is_some())
                    }) || s.open_agent_on_connect.is_some_and(|l| l.grant.is_some()))
            })
        {
            self.dismiss(w, cx);
            self.error("请求已过期或连接已变化，请重新申请");
            return;
        }
        let seconds = DURATIONS[access.duration].1;
        let grant = Grant {
            automated: false,
            client: access.client,
            expires: (seconds != 0).then(|| Instant::now() + Duration::from_secs(seconds)),
        };
        self.dismiss(w, cx);
        // A user can resolve an ambiguous query to a terminal they already
        // opened. Reuse that waiting terminal after this explicit approval.
        if let Some(t) = self.sessions.iter_mut().find(|s| {
            same_host(&s.c, host)
                && (s
                    .agent
                    .as_ref()
                    .is_some_and(|a| a.control == Control::Waiting)
                    || s.open_agent_on_connect.is_some())
        }) {
            if let Some(a) = &mut t.agent {
                a.grant = Some(grant);
                a.control = Control::Active;
            } else if let Some(l) = &mut t.open_agent_on_connect {
                l.grant = Some(grant);
                l.switch = access.switch;
            }
            let id = t.id;
            if access.switch {
                self.select(id, w, cx);
            }
            return;
        }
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
        // A background login may have reached fingerprint verification while a
        // different host's dialog was open. Show it as soon as the UI is free.
        if self.modal.is_none() && !self.saving {
            if let Some((id, (host, changed))) = self
                .sessions
                .iter()
                .filter(|s| s.open_agent_on_connect.is_some())
                .find_map(|s| s.trust.clone().map(|h| (s.id, h)))
            {
                self.show(Modal::Host(id, host, changed), w, cx);
            }
        }
        if matches!(&self.modal, Some(Modal::FileAccess(consent)) if consent.allow.is_closed()) {
            self.dismiss(w, cx);
        }
        if matches!(&self.modal, Some(Modal::Access(a)) if a.requested.elapsed() >= Duration::from_secs(120))
        {
            self.dismiss(w, cx);
            self.note("Agent 申请已过期");
        }
        while let Some(i) = self
            .peers
            .0
            .iter()
            .position(|b| b.detached_until.is_some_and(|t| t <= Instant::now()))
        {
            let owner = self.peers.0.swap_remove(i).owner;
            self.revoke_client(owner, w, cx);
            cx.notify();
        }
        while let Some(grant) = self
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
            .find(|g| g.expired())
        {
            self.revoke_client(grant.client, w, cx);
            self.note("Agent 授权已到期，已交还控制权");
            cx.notify();
        }
        for t in &mut self.sessions {
            if let Some(agent) = t.agent.as_mut().filter(|agent| {
                agent.control == Control::Pending
                    && agent.started.elapsed() >= Duration::from_secs(120)
            }) {
                agent.end(&mut t.term, false);
                cx.notify();
            }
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
            "请核对配对码。授权后该客户端可以执行命令、读取输出、读取和上传文件，操作目的仅供参考。",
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
    fn reconnect_requires_the_same_session_and_signer_before_expiry() {
        use super::{McpMode, Peers};
        use crate::agent::Peer;
        use std::time::{Duration, Instant};
        let mut peers = Peers::default();
        let identity = Peer {
            session: [1; 32],
            signer: Some([2; 32]),
        };
        let pipe = Uuid::new_v4();
        peers.identify(pipe, identity, McpMode::Standard);
        let owner = peers.owner(pipe);
        assert!(peers.detach(owner, Some(Duration::from_secs(30))));
        for other in [
            Peer {
                session: [3; 32],
                ..identity
            },
            Peer {
                signer: None,
                ..identity
            },
            Peer {
                signer: Some([9; 32]),
                ..identity
            },
        ] {
            let next = Uuid::new_v4();
            peers.identify(next, other, McpMode::Standard);
            assert_ne!(peers.owner(next), owner);
        }
        let next = Uuid::new_v4();
        peers.identify(next, identity, McpMode::Standard);
        assert_eq!(peers.owner(next), owner);
        assert_ne!(peers.owner(pipe), owner);
        assert!(!peers.disconnected(owner));
        peers.0[0].detached_until = Some(Instant::now());
        let late = Uuid::new_v4();
        peers.identify(late, identity, McpMode::Automation);
        assert_ne!(peers.owner(late), owner);
        let strict = Uuid::new_v4();
        peers.identify(strict, identity, McpMode::Strict);
        assert_ne!(peers.owner(strict), peers.owner(late));
    }

    #[test]
    fn automatic_access_is_scoped_to_saved_host_client_without_time_limit() {
        use crate::prefs::{McpMode, McpSettings, TrustedHost};
        let host = host("demo-web", "10.0.0.5");
        let mut settings = McpSettings {
            mode: McpMode::Automation,
            client_key: Some([1; 32]),
            hosts: vec![TrustedHost::from(&host)],
            ..Default::default()
        };
        let signer = settings.client_key;
        assert!(settings.automatic(&host, signer).is_some());
        assert!(settings.automatic(&host, None).is_none());
        assert!(settings.automatic(&host, Some([2; 32])).is_none());
        let mut changed = host.clone();
        changed.username = "other".into();
        assert!(settings.automatic(&changed, signer).is_none());
        changed = host.clone();
        changed.updated_at = "new".into();
        assert!(settings.automatic(&changed, signer).is_none());
        settings.suspended.push(host.id.clone());
        assert!(settings.automatic(&host, signer).is_none());
        settings.suspended.clear();
        settings.mode = McpMode::Standard;
        assert!(settings.automatic(&host, signer).is_none());
    }

    #[test]
    fn automation_uses_paths_from_each_transfer_without_a_folder_prompt() {
        use super::super::{mcp_settings::file_permission, Session};
        use crate::agent::{files::Approval, Agent};
        use crate::agent_ipc::FileRequest;
        use crate::prefs::{McpMode, McpSettings, TrustedHost};
        let tab = Session::new(1, host("demo-web", "10.0.0.5"), None);
        let client = Uuid::new_v4();
        let agent = Agent::new(1, client);
        let mut settings = McpSettings {
            mode: McpMode::Automation,
            client_key: Some([1; 32]),
            hosts: vec![TrustedHost::from(&tab.c)],
            ..Default::default()
        };
        let upload = FileRequest::LocalUpload {
            local_path: "D:/bbb/app.zip".into(),
            path: "/srv/app.zip".into(),
            overwrite: false,
        };
        let directory = FileRequest::RusthUploadDirectory {
            local_path: r"E:\项目\dist".into(),
            path: "/opt/app".into(),
            overwrite: true,
        };
        let download = FileRequest::RusthDownloadFile {
            local_path: "C:/logs/app.log".into(),
            path: "/var/log/app.log".into(),
            overwrite: true,
        };
        let decide = |req, settings: &McpSettings, signer, busy| {
            file_permission(req, &tab, &agent, settings, signer, client, busy)
        };
        for request in [&upload, &directory, &download] {
            assert!(request.validate());
            assert!(matches!(
                decide(request, &settings, settings.client_key, true),
                (Approval::Direct, None)
            ));
            assert!(matches!(
                decide(request, &settings, None, false),
                (Approval::Wait(_), Some(_))
            ));
        }
        settings.suspended.push(tab.c.id.clone());
        assert!(matches!(
            decide(&upload, &settings, settings.client_key, false),
            (Approval::Wait(_), Some(_))
        ));
    }

    #[test]
    fn directory_scope_is_per_task_and_direction() {
        use super::super::{mcp_settings::file_permission, Session};
        use crate::agent::{
            files::{Approval, Folder},
            Agent,
        };
        use crate::agent_ipc::FileRequest;
        use crate::prefs::{McpMode, McpSettings};
        let tab = Session::new(1, host("demo-web", "10.0.0.5"), None);
        let mut agent = Agent::new(1, Uuid::new_v4());
        agent.folders.push(Folder {
            path: r"E:\build".into(),
            download: false,
        });
        let decide = |req, mode| {
            file_permission(
                &req,
                &tab,
                &agent,
                &McpSettings {
                    mode,
                    ..Default::default()
                },
                None,
                Uuid::new_v4(),
                false,
            )
        };
        let send = |p: &str| FileRequest::LocalUpload {
            path: "/tmp/file".into(),
            local_path: p.into(),
            overwrite: false,
        };
        assert!(matches!(
            decide(send(r"E:\build\dist\file"), McpMode::Standard).0,
            Approval::Direct
        ));
        assert!(matches!(
            decide(send(r"E:\build-old\file"), McpMode::Standard).0,
            Approval::Wait(_)
        ));
        let (strict, prompt) = decide(send(r"E:\build\file"), McpMode::Strict);
        assert!(matches!(strict, Approval::Wait(_)));
        assert!(prompt.unwrap().folder.is_none());
        let download = FileRequest::RusthDownloadFile {
            path: "/tmp/file".into(),
            local_path: r"E:\build\file".into(),
            overwrite: false,
        };
        assert!(matches!(
            decide(download, McpMode::Standard).0,
            Approval::Wait(_)
        ));
    }

    #[test]
    fn manual_access_requires_an_unambiguous_exact_target() {
        let target = host("demo-web", "10.0.0.5");
        let saved = std::slice::from_ref(&target);
        let accepts = |query| super::matches_manual_host(&target, saved, query);
        assert!(accepts(" DEMO-WEB "));
        assert!(accepts("10.0.0.5"));
        assert!(!accepts("demo"));
        assert!(!accepts("other"));
        assert!(!accepts(""));
        assert!(!super::matches_manual_host(&target, &[], "demo-web"));
        let mut changed = target.clone();
        changed.username = "other".into();
        assert!(!super::matches_manual_host(&target, &[changed], "demo-web"));
        let duplicate = [target.clone(), host("demo-web", "10.0.0.6")];
        assert!(!super::matches_manual_host(&target, &duplicate, "demo-web"));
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
