//! One interactive Bash PTY per grant. Only the GPUI thread decides whether
//! a command may be submitted. No authentication material crosses the pipe.
use crate::{
    agent_ipc::{self, Request},
    service::{AppState, Id, Input, Msg},
    terminal::Terminal,
};
use alacritty_terminal::vte;
use async_channel::Sender;
use rusth_core::{CoreError, SessionEvent};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::windows::named_pipe::ServerOptions,
    sync::{mpsc, oneshot},
    task::{JoinHandle, JoinSet},
};
use uuid::Uuid;

pub enum Event {
    Identified(Peer),
    Request(Request, oneshot::Sender<Value>),
    Disconnected,
    ListenerFailed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub session: [u8; 32],
    pub signer: Option<[u8; 32]>,
}

fn verify_identity(nonce: &[u8; 32], identity: agent_ipc::Identity) -> io::Result<Peer> {
    use ring::signature::{UnparsedPublicKey, ED25519};
    let message = agent_ipc::challenge(nonce, &identity.session);
    let verify = |key: &[u8; 32], signature: &[u8]| {
        UnparsedPublicKey::new(&ED25519, key)
            .verify(&message, signature)
            .map_err(|_| io::Error::from(io::ErrorKind::PermissionDenied))
    };
    verify(&identity.session, &identity.signature)?;
    let signer = if let Some((key, proof)) = identity.client {
        verify(&key, &proof)?;
        Some(key)
    } else {
        None
    };
    Ok(Peer {
        session: identity.session,
        signer,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Waiting,
    Pending,
    Active,
    Paused,
    Manual,
    Stopped,
}

pub(crate) mod files;
mod output;

pub struct Agent {
    transfer: Option<files::Transfer>,
    file_job: Option<files::FileJob>,
    pub folders: Vec<files::Folder>,
    pub parent: Id,
    pub control: Control,
    pub pairing: String,
    pub command: String,
    pub started: Instant,
    pub grant: Option<Grant>,
    parser: vte::Parser,
    pub output: Output,
}

#[derive(Clone, Copy)]
pub struct Grant {
    pub client: Uuid,
    pub expires: Option<Instant>,
}
impl Grant {
    pub fn expired(self) -> bool {
        self.expires.is_some_and(|end| Instant::now() >= end)
    }
}

// The listener belongs to the profile, never to an SSH session. A new pipe
// connection gets a new identity, even if it reports the same client name.
pub struct Server {
    pub id: Uuid,
    task: JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Server {
    pub fn start(state: &AppState, tx: Sender<Msg>) -> io::Result<Self> {
        let name = agent_ipc::pipe_name(&state.dir)?;
        let id = Uuid::new_v4();
        let _runtime = state.runtime.enter();
        let mut opts = ServerOptions::new();
        opts.reject_remote_clients(true).first_pipe_instance(true);
        let mut listener = opts.create(&name)?;
        opts.first_pipe_instance(false);
        let task = state.runtime.spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    _ = clients.join_next(), if !clients.is_empty() => (),
                    connected = listener.connect(), if clients.len() < 32 => {
                        if connected.is_err() { break; }
                        let Ok(next) = opts.create(&name) else { break };
                        let pipe = std::mem::replace(&mut listener, next);
                        let events = tx.clone();
                        clients.spawn(async move {
                            let client = Uuid::new_v4();
                            let _ = serve(pipe, id, client, &events).await;
                            let _ = events.try_send(Msg::Agent(id, client, Event::Disconnected));
                        });
                    }
                }
            }
            let _ = tx.try_send(Msg::Agent(id, Uuid::nil(), Event::ListenerFailed));
        });
        Ok(Self { id, task })
    }
}

const TAIL: usize = 32 * 1024;
#[derive(Default)]
pub struct Output {
    archive: output::Archive,
    command_id: Option<Uuid>,
    nonce: String,
    pub ready: bool,
    pub running: bool,
    recording: bool,
    pub exit: Option<u8>,
    tail: VecDeque<u8>,
    truncated: bool,
}
impl vte::Perform for Output {
    fn osc_dispatch(&mut self, fields: &[&[u8]], _: bool) {
        let [b"777", nonce, rest @ ..] = fields else {
            return;
        };
        if *nonce != self.nonce.as_bytes() {
            return;
        }
        match rest {
            [b"C"] if self.running => {
                self.archive = output::Archive::default();
                self.recording = true;
                self.tail.clear();
                self.truncated = false;
            }
            [b"D", status] => {
                let Some(code) = std::str::from_utf8(status)
                    .ok()
                    .and_then(|s| s.parse::<u8>().ok())
                else {
                    return;
                };
                self.ready = true;
                if self.running {
                    self.exit = Some(code);
                    self.running = false;
                    self.recording = false;
                }
            }
            _ => (),
        }
    }
    fn print(&mut self, ch: char) {
        if !self.recording {
            return;
        }
        let mut buf = [0; 4];
        let bytes = ch.encode_utf8(&mut buf).as_bytes();
        self.archive.push(bytes);
        while self.tail.len() + bytes.len() > TAIL {
            self.truncated = true;
            self.tail.pop_front();
            while self.tail.front().is_some_and(|b| b & 0xc0 == 0x80) {
                self.tail.pop_front();
            }
        }
        self.tail.extend(bytes);
    }
    fn execute(&mut self, b: u8) {
        if matches!(b, b'\n' | b'\t') {
            self.print(b as char);
        }
    }
}

impl Agent {
    pub fn new(parent: Id, nonce: Uuid) -> Self {
        Self {
            transfer: None,
            file_job: None,
            folders: Vec::new(),
            parent,
            control: Control::Waiting,
            pairing: Uuid::new_v4().simple().to_string()[..8].to_owned(),
            command: String::new(),
            started: Instant::now(),
            grant: None,
            parser: vte::Parser::new(),
            output: Output {
                nonce: nonce.to_string(),
                ..Output::default()
            },
        }
    }
    pub fn locked(&self) -> bool {
        !matches!(self.control, Control::Manual | Control::Stopped)
    }
    pub fn feed(&mut self, data: &[u8]) {
        if self.locked() {
            self.parser.advance(&mut self.output, data);
        }
    }
    pub fn end(&mut self, term: &mut Terminal, stop: bool) {
        self.cancel_transfer();
        self.folders.clear();
        self.grant = None;
        self.control = if stop {
            Control::Stopped
        } else {
            Control::Manual
        };
        self.output.tail.clear();
        self.output.archive = output::Archive::default();
        self.output.command_id = None;
        self.output.running = false;
        self.output.recording = false;
        term.read_only = false;
        if stop {
            term.writer = None;
            term.online = false;
        }
    }
    pub fn respond(&mut self, term: &mut Terminal, request: Request) -> Value {
        use Control::*;
        if self.grant.is_some_and(Grant::expired) {
            self.end(term, false);
        }
        if !self.locked() {
            return json!({"error":"授权已结束","code":"session_ended"});
        }
        if matches!(request, Request::Connect) && self.control == Waiting {
            self.started = Instant::now();
            self.control = Pending;
        }
        if matches!(request, Request::Release) && self.transfer_busy() {
            return json!({"error":"文件传输尚未结束，请等待完成，或指定 force 取消并释放","code":"transfer_busy","transfer":self.transfer_status(),"can_release":false});
        }
        if matches!(request, Request::Release | Request::ForceRelease) {
            self.end(term, false);
            return json!({"state":"released"});
        }
        if self.control == Pending && matches!(request, Request::Connect | Request::Status) {
            return json!({"state":"pending_approval","pairing_id":self.pairing});
        }
        if self.control == Paused && matches!(request, Request::Status | Request::Connect) {
            return json!({"state":"paused"});
        }
        if self.control == Active
            && (!self.output.ready || !term.online)
            && matches!(request, Request::Status | Request::Connect)
        {
            return json!({"state":"connecting"});
        }
        if self.control != Active || !self.output.ready || !term.online {
            return json!({"error":"终端尚未授权、已暂停或未就绪"});
        }
        let busy = self.transfer_busy();
        if busy
            && matches!(
                request,
                Request::Execute { .. } | Request::ExecuteScript { .. }
            )
        {
            return json!({"error":"等待传输完成后再执行命令","code":"transfer_busy","transfer":self.transfer_status()});
        }
        let transfer = self.transfer_status();
        let out = &mut self.output;
        match request {
            Request::Access { .. } => return json!({"error":"已有授权，请先结束本次任务"}),
            Request::GetOutput { offset, command_id } => return out.page(offset, command_id),
            Request::Execute { .. } | Request::ExecuteScript { .. } => {
                if out.running {
                    return json!({"error":"上一条命令尚未结束"});
                }
                let (command, display) = match request {
                    Request::Execute { command }
                        if !command.trim().is_empty()
                            && command.len() <= 4096
                            && !command.chars().any(char::is_control) =>
                    {
                        (command.clone(), command)
                    }
                    Request::ExecuteScript { script } if agent_ipc::valid_script(&script) => (
                        output::bash_script(&script),
                        format!("Bash 脚本 · {} 行", script.lines().count()),
                    ),
                    _ => {
                        return json!({"error":"单行命令限 4096 字节，多行脚本限 64 KiB，请检查控制字符"})
                    }
                };
                if !term.agent_input(&format!("{command}\r")) {
                    return json!({"error":"终端已断开"});
                }
                self.command = display;
                self.started = Instant::now();
                out.exit = None;
                out.running = true;
                out.tail.clear();
                out.archive = output::Archive::default();
                out.command_id = Some(Uuid::new_v4());
                out.truncated = false;
                // Also collect Bash syntax errors, for which PS0 is never emitted.
                out.recording = true;
            }
            Request::Interrupt if !out.running || !term.agent_input("\x03") => {
                return json!({"error":"没有可中断的命令"})
            }
            Request::Status | Request::Connect | Request::Interrupt => (),
            _ => return json!({"error":"当前状态不支持此操作"}),
        }
        json!({
            "state": if out.running {"running"} else if busy {"transferring"} else {"ready"},
            "command_id":out.command_id.map(|id|id.to_string()),
            "transfer":transfer,
            "can_release":!busy,
            "exit_code": out.exit,
            "output": String::from_utf8_lossy(out.tail.make_contiguous()),
            "truncated": out.truncated
        })
    }
    pub fn start(&self, id: Id, nonce: Uuid, state: Arc<AppState>, tx: Sender<Msg>) {
        let parent = self.parent;
        state.runtime.clone().spawn(async move {
            let result = run_terminal(&state, parent, id, &tx, nonce).await;
            let message = match result {
                Ok(()) => "Agent 终端已关闭".into(),
                Err(e) => e.to_string(),
            };
            let _ = tx.try_send(Msg::Failed(id, message));
        });
    }
}

async fn identify(
    pipe: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
) -> io::Result<Peer> {
    if !matches!(agent_ipc::read(pipe).await?, Request::Hello) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut nonce = [0; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut nonce)
        .map_err(|_| io::Error::other("无法创建会话质询"))?;
    agent_ipc::write(pipe, &nonce).await?;
    verify_identity(&nonce, agent_ipc::read(pipe).await?)
}

async fn serve(
    mut pipe: tokio::net::windows::named_pipe::NamedPipeServer,
    id: Uuid,
    client: Uuid,
    tx: &Sender<Msg>,
) -> io::Result<()> {
    let peer = tokio::time::timeout(Duration::from_secs(5), identify(&mut pipe))
        .await
        .map_err(|_| io::ErrorKind::TimedOut)??;
    tx.try_send(Msg::Agent(id, client, Event::Identified(peer)))
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    loop {
        let request: Request = agent_ipc::read(&mut pipe).await?;
        if matches!(request, Request::Hello) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let (reply, answer) = oneshot::channel();
        tx.try_send(Msg::Agent(id, client, Event::Request(request, reply)))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        let value = answer.await.map_err(|_| io::ErrorKind::BrokenPipe)?;
        agent_ipc::write(&mut pipe, &value).await?;
        if value["state"] == "released" {
            return Ok(());
        }
    }
}

async fn run_terminal(
    state: &AppState,
    parent: Id,
    id: Id,
    tx: &Sender<Msg>,
    nonce: Uuid,
) -> rusth_core::Result<()> {
    let ssh = state.sessions.get(&parent.to_string()).await?;
    let mut pty = tokio::time::timeout(Duration::from_secs(12), ssh.agent_pty(nonce))
        .await
        .map_err(|_| CoreError::Channel("创建独立终端超时".into()))??;
    let (input, mut rx) = mpsc::unbounded_channel();
    let _ = tx.try_send(Msg::Connected(id, input, None));
    let result = async {
        loop {
            tokio::select! {
                data = pty.read() => {
                    let Some(data) = data? else { break };
                    if tx.try_send(Msg::Ssh(id, SessionEvent::Output { data })).is_err() {
                        break;
                    }
                },
                message = rx.recv() => match message {
                    Some(Input::Bytes(data)) => pty.write(data).await?,
                    Some(Input::Size(x, y)) => pty.resize(x, y).await?,
                    None => break,
                }
            }
        }
        Ok(())
    }
    .await;
    pty.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bridge_requires_hello_and_a_valid_session_proof() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let (mut server, mut client) = tokio::io::duplex(4096);
        agent_ipc::write(&mut client, &Request::Status)
            .await
            .unwrap();
        assert_eq!(
            identify(&mut server).await.err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );

        let key = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        let session = key.public_key().as_ref().try_into().unwrap();
        let (mut server, mut client) = tokio::io::duplex(4096);
        let bridge = async {
            agent_ipc::write(&mut client, &Request::Hello)
                .await
                .unwrap();
            let nonce = agent_ipc::read(&mut client).await.unwrap();
            let message = agent_ipc::challenge(&nonce, &session);
            agent_ipc::write(
                &mut client,
                &agent_ipc::Identity {
                    session,
                    signature: key.sign(&message).as_ref().to_vec(),
                    client: None,
                },
            )
            .await
            .unwrap();
        };
        let (peer, ()) = tokio::join!(identify(&mut server), bridge);
        assert_eq!(peer.unwrap().session, session);
    }

    #[test]
    fn signed_session_proofs_are_bound_to_their_challenge() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let key = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        let client = Ed25519KeyPair::from_seed_unchecked(&[2; 32]).unwrap();
        let session = key.public_key().as_ref().try_into().unwrap();
        let signer = client.public_key().as_ref().try_into().unwrap();
        let nonce = [3; 32];
        let message = agent_ipc::challenge(&nonce, &session);
        let proof = || agent_ipc::Identity {
            session,
            signature: key.sign(&message).as_ref().to_vec(),
            client: Some((signer, client.sign(&message).as_ref().to_vec())),
        };
        assert_eq!(
            verify_identity(&nonce, proof()).unwrap().signer,
            Some(signer)
        );
        assert!(verify_identity(&[4; 32], proof()).is_err());
        let mut bad = proof();
        bad.client.as_mut().unwrap().1.clear();
        assert!(verify_identity(&nonce, bad).is_err());
    }
    fn fixture() -> (Agent, Terminal, mpsc::UnboundedReceiver<Input>) {
        let mut agent = Agent::new(1, Uuid::nil());
        let mut terminal = Terminal::new();
        let (tx, rx) = mpsc::unbounded_channel();
        terminal.writer = Some(tx);
        terminal.online = true;
        terminal.read_only = true;
        agent.feed(format!("startup banner\x1b]777;{};D;0\x07user@host$ ", Uuid::nil()).as_bytes());
        (agent, terminal, rx)
    }
    fn execute(command: &str) -> Request {
        Request::Execute {
            command: command.to_string(),
        }
    }

    #[test]
    fn expired_grant_rejects_input_even_before_the_next_ui_tick() {
        let (mut agent, mut term, mut input) = fixture();
        agent.control = Control::Active;
        agent.grant = Some(Grant {
            client: Uuid::new_v4(),
            expires: Some(Instant::now()),
        });
        assert!(agent.respond(&mut term, execute("pwd"))["error"].is_string());
        assert!(input.try_recv().is_err());
        assert!(!agent.locked() && !term.read_only && term.online);
    }

    #[test]
    fn explicit_grant_and_exclusive_input() {
        let (mut a, mut t, mut rx) = fixture();
        assert!(a.respond(&mut t, execute("pwd"))["error"].is_string());
        let approval = a.respond(&mut t, Request::Connect);
        assert_eq!(
            approval,
            json!({"state":"pending_approval","pairing_id":a.pairing})
        );
        assert!(a.respond(&mut t, execute("pwd"))["error"].is_string());
        a.control = Control::Active;
        for cmd in [" ", "a\rb", "a\nb", "a\x03", "\x1b[A", &"x".repeat(4097)] {
            assert!(a.respond(&mut t, execute(cmd))["error"].is_string());
        }
        t.input("not sent\r");
        t.paste("also blocked");
        t.raw("\x03");
        assert!(rx.try_recv().is_err());
        assert_eq!(a.respond(&mut t, execute("pwd"))["state"], "running");
        assert!(matches!(rx.try_recv(),Ok(Input::Bytes(b)) if b==b"pwd\r"));
        assert!(a.respond(&mut t, execute("pwd"))["error"].is_string());
        a.control = Control::Paused;
        a.feed(b"some text");
        assert_eq!(
            a.respond(&mut t, Request::Status),
            json!({"state":"paused"})
        );
        assert!(a.respond(&mut t, Request::Interrupt)["error"].is_string());
        a.end(&mut t, false);
        t.input("manual");
        assert!(matches!(rx.try_recv(),Ok(Input::Bytes(b)) if b==b"manual"));
        assert!(a.respond(&mut t, Request::Status)["error"].is_string());
        assert!(a.respond(&mut t, execute("pwd"))["error"].is_string());
    }

    #[test]
    fn output_is_scoped_to_one_command_even_across_byte_boundaries() {
        let (mut a, mut t, _rx) = fixture();
        a.control = Control::Active;
        assert_eq!(a.respond(&mut t, Request::Status)["output"], "");
        a.respond(&mut t, execute("demo"));
        let n = Uuid::nil();
        let data=format!("demo\r\n\x1b]777;{n};C\x07\x1b[32m中文\x1b[0m\r\n\x1b]777;other;D;0\x07more\x1b]777;{n};D;42\x07user@host$ ");
        for b in data.as_bytes() {
            a.feed(&[*b]);
        }
        let status = a.respond(&mut t, Request::Status);
        let id = status["command_id"].as_str().unwrap().to_owned();
        assert_eq!(
            status,
            json!({"state":"ready","exit_code":42,"output":"中文\nmore","truncated":false,
            "command_id":id,"can_release":true,"transfer":null})
        );
        let page = a.respond(
            &mut t,
            Request::GetOutput {
                offset: 6,
                command_id: Some(id.clone()),
            },
        );
        assert_eq!(page["output"], "\nmore");
        a.respond(&mut t, execute("next"));
        assert_eq!(
            a.respond(
                &mut t,
                Request::GetOutput {
                    offset: 0,
                    command_id: Some(id)
                }
            )["code"],
            "command_changed"
        );
        assert_eq!(a.respond(&mut t, Request::Status)["output"], "");
    }

    #[test]
    fn long_output_keeps_a_valid_utf8_tail_and_stop_closes_input() {
        let (mut a, mut t, mut rx) = fixture();
        a.control = Control::Active;
        a.respond(&mut t, execute("demo"));
        a.feed("数据".repeat(TAIL).as_bytes());
        let v = a.respond(&mut t, Request::Status);
        let s = v["output"].as_str().unwrap();
        assert!(s.len() <= TAIL && s.ends_with("数据") && !s.contains('\u{fffd}'));
        assert_eq!(v["truncated"], true);
        a.end(&mut t, true);
        assert!(!t.online && rx.is_closed());
        assert!(rx.try_recv().is_ok());
        assert!(a.output.tail.is_empty());
    }
}
