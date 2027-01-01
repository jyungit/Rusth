use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use russh::keys::{Algorithm, PrivateKey};
use russh::server::{Auth, ChannelOpenHandle, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, Status, StatusCode,
};
use russh_sftp::server::Handler as Stringr;
use rusth_core::sftp;
use rusth_core::ssh::{KnownHosts, SshSession};
use rusth_core::{
    AuthMethod, ConnectOutcome, ConnectionInput, ConnectionStage, CoreError, Credentials,
    DownloadItem, SessionEvent, UploadItem, Vault,
};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

type PendingChannel = mpsc::UnboundedSender<(ChannelOpenHandle, Channel<Msg>)>;

#[derive(Clone)]
struct TestServer {
    root: PathBuf,
    hold_after_login: Option<PendingChannel>,
}

impl russh::server::Server for TestServer {
    type Handler = TestSshSession;

    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self::Handler {
        TestSshSession {
            root: self.root.clone(),
            channels: Default::default(),
            shell_channel: None,
            command: Vec::new(),
            hold_after_login: self.hold_after_login.clone(),
            sftp_started: false,
        }
    }
}

struct TestSshSession {
    root: PathBuf,
    channels: Arc<tokio::sync::Mutex<HashMap<ChannelId, Channel<Msg>>>>,
    shell_channel: Option<ChannelId>,
    command: Vec<u8>,
    hold_after_login: Option<PendingChannel>,
    sftp_started: bool,
}

impl russh::server::Handler for TestSshSession {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == "tester" && password == "test-password" {
            Auth::Accept
        } else {
            Auth::Reject {
                proceed_with_methods: Default::default(),
                partial_success: false,
            }
        })
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        _: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        #[cfg(test)]
        if _user == "reject-keys" {
            return Ok(Auth::Reject {
                proceed_with_methods: Default::default(),
                partial_success: false,
            });
        }
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Some(hold) = self.hold_after_login.as_ref().filter(|_| self.sftp_started) {
            let _ = hold.send((reply, channel));
            return Ok(());
        }
        self.channels.lock().await.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        self.shell_channel = Some(channel);
        session.data(channel, b"test@rusth:~$ ".as_slice())?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        command: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().await.remove(&channel);
        match command {
            b"sh -s" if self.hold_after_login.is_some() => return Ok(()),
            b"getent passwd 1000 | cut -d: -f1,3" | b"getent passwd 1001 | cut -d: -f1,3" => {
                session.channel_success(channel)?;
                session.data(channel, b"tester:1000\n".as_slice())?;
                session.eof(channel)?;
                session.exit_status_request(channel, 0)?;
            }
            b"getent group 1000 | cut -d: -f1,3" | b"getent group 1001 | cut -d: -f1,3" => {
                session.channel_success(channel)?;
                session.data(channel, b"developers:1000\n".as_slice())?;
                session.eof(channel)?;
                session.exit_status_request(channel, 0)?;
            }
            _ => session.channel_failure(channel)?,
        }
        session.close(channel)?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.shell_channel == Some(channel) {
            // Emulate a line-oriented PTY. No input is executed on the machine.
            for part in data.split_inclusive(|b| *b == b'\r') {
                session.data(channel, part.to_vec())?;
                if self.command.len() < 4096 {
                    self.command.extend_from_slice(part);
                }
                if part.ends_with(b"\r") {
                    let answer = match self.command.as_slice() {
                        b"pwd\r" => "/\r\n",
                        b"ls\r" => "\x1b[36mwelcome.txt\x1b[0m\r\n",
                        b"whoami\r" => "tester\r\n",
                        b"date\r" => "Local SSH/SFTP fixture\r\n",
                        _ => "",
                    };
                    self.command.clear();
                    session.data(channel, format!("\n{answer}test@rusth:~$ ").into_bytes())?;
                }
            }
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name != "sftp" {
            session.channel_failure(channel_id)?;
            return Ok(());
        }
        session.channel_success(channel_id)?;
        self.sftp_started = true;
        let channel = self.channels.lock().await.remove(&channel_id).unwrap();
        let root = self.root.clone();
        tokio::spawn(async move {
            let _ = russh_sftp::server::run(channel.into_stream(), TestSftp::new(root)).await;
        });
        Ok(())
    }
}

struct TestSftp {
    root: PathBuf,
    finished_directories: HashSet<String>,
    modes: HashMap<PathBuf, u32>,
    foreign_owner: Option<PathBuf>,
    fail_read_at: Option<u64>,
    stall_read: Option<(
        tokio::sync::oneshot::Sender<()>,
        tokio::sync::oneshot::Receiver<()>,
    )>,
}

impl TestSftp {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            finished_directories: HashSet::new(),
            modes: HashMap::new(),
            foreign_owner: None,
            fail_read_at: None,
            stall_read: None,
        }
    }

    fn path(&self, remote: &str) -> Result<PathBuf, StatusCode> {
        let relative = Path::new(remote.trim_start_matches('/'));
        if relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(self.root.join(relative))
    }

    fn handle_path(handle: &str) -> Result<PathBuf, StatusCode> {
        Ok(PathBuf::from(handle))
    }

    fn attrs(path: &Path) -> Result<Attrs, StatusCode> {
        let metadata = std::fs::metadata(path).map_err(io_error)?;
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as u32)
            .unwrap_or_default();
        Ok(Attrs {
            id: 0,
            attrs: FileAttributes {
                size: Some(metadata.len()),
                uid: None,
                user: None,
                gid: None,
                group: None,
                permissions: Some(if metadata.is_dir() { 0o40755 } else { 0o100644 }),
                mtime: Some(modified),
                atime: Some(modified),
            },
        })
    }

    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".into(),
            language_tag: "en".into(),
        }
    }
}

fn io_error(error: std::io::Error) -> StatusCode {
    match error.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

impl Stringr for TestSftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.path(&filename)?;
        if flags.contains(OpenFlags::CREATE) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(io_error)?;
            }
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(flags.contains(OpenFlags::READ));
        options.write(flags.contains(OpenFlags::WRITE));
        options.create(flags.contains(OpenFlags::CREATE));
        options.truncate(flags.contains(OpenFlags::TRUNCATE));
        options.open(&path).map_err(io_error)?;
        Ok(Handle {
            id,
            handle: path.to_string_lossy().into_owned().into(),
        })
    }

    async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, Self::Error> {
        Ok(Self::ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        if let Some((started, resume)) = self.stall_read.take() {
            let _ = started.send(());
            let _ = resume.await;
        }
        if self.fail_read_at.is_some_and(|limit| offset >= limit) {
            return Err(StatusCode::Failure);
        }
        let handle = std::str::from_utf8(handle.as_ref()).map_err(|_| StatusCode::Failure)?;
        let mut file = std::fs::File::open(Self::handle_path(handle)?).map_err(io_error)?;
        file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
        let mut data = vec![0; len as usize];
        let count = file.read(&mut data).map_err(io_error)?;
        data.truncate(count);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let handle = std::str::from_utf8(handle.as_ref()).map_err(|_| StatusCode::Failure)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(Self::handle_path(handle)?)
            .map_err(io_error)?;
        file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
        file.write_all(&data).map_err(io_error)?;
        Ok(Self::ok(id))
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let path = self.path(&path)?;
        let mut attrs = Self::attrs(&path)?;
        if let Some(foreign) = &self.foreign_owner {
            attrs.attrs.uid = Some(if foreign == &path { 2001 } else { 1001 });
            attrs.attrs.gid = Some(1001);
        }
        if let Some(mode) = self.modes.get(&path) {
            attrs.attrs.permissions = attrs.attrs.permissions.map(|bits| (bits & !0o7777) | mode);
        }
        attrs.id = id;
        Ok(attrs)
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.stat(id, path).await
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let path = self.path(&path)?;
        Self::attrs(&path)?;
        if self.foreign_owner.is_some() && attrs.uid == Some(2001) {
            return Err(StatusCode::PermissionDenied);
        }
        if let Some(mode) = attrs.permissions {
            self.modes.insert(path, mode & 0o7777);
        }
        Ok(Self::ok(id))
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let path = self.path(&path)?;
        if !path.is_dir() {
            return Err(StatusCode::Failure);
        }
        self.finished_directories
            .remove(&path.to_string_lossy().into_owned());
        Ok(Handle {
            id,
            handle: path.to_string_lossy().into_owned().into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let handle = std::str::from_utf8(handle.as_ref()).map_err(|_| StatusCode::Failure)?;
        let path = Self::handle_path(handle)?;
        let key = path.to_string_lossy().into_owned();
        if !self.finished_directories.insert(key) {
            return Err(StatusCode::Eof);
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(path).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let mut attrs = Self::attrs(&entry.path())?;
            attrs.id = id;
            files.push(File::new(entry.file_name().to_string_lossy(), attrs.attrs));
        }
        Ok(Name { id, files })
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let resolved = self.path(&path)?;
        let canonical = std::fs::canonicalize(&resolved).map_err(io_error)?;
        let relative = canonical
            .strip_prefix(std::fs::canonicalize(&self.root).map_err(io_error)?)
            .map_err(|_| StatusCode::PermissionDenied)?;
        let virtual_path = format!("/{}", relative.to_string_lossy().replace('\\', "/"));
        Ok(Name {
            id,
            files: vec![File::dummy(if virtual_path == "/." {
                "/"
            } else {
                &virtual_path
            })],
        })
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _: FileAttributes,
    ) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.path(&path)?).map_err(io_error)?;
        Ok(Self::ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.path(&path)?).map_err(io_error)?;
        Ok(Self::ok(id))
    }

    async fn remove(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        std::fs::remove_file(self.path(&path)?).map_err(io_error)?;
        Ok(Self::ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        old_path: String,
        new_path: String,
    ) -> Result<Status, Self::Error> {
        std::fs::rename(self.path(&old_path)?, self.path(&new_path)?).map_err(io_error)?;
        Ok(Self::ok(id))
    }
}

fn prepare_root(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(root.join("welcome.txt"), b"hello from test server").unwrap();
}

async fn serve(
    root: PathBuf,
    listener: TcpListener,
    hold_after_login: Option<PendingChannel>,
) -> u16 {
    let port = listener.local_addr().unwrap().port();
    let mut config = russh::server::Config::default();
    config.auth_rejection_time = Duration::from_secs(1);
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    config.keys = vec![PrivateKey::random(&mut rand10::rng(), Algorithm::Ed25519).unwrap()];
    let config = Arc::new(config);
    let mut server = TestServer {
        root,
        hold_after_login,
    };
    tokio::spawn(async move {
        let _ = server.run_on_socket(config, &listener).await;
    });
    port
}

async fn start_server(root: PathBuf) -> u16 {
    let _ = env_logger::try_init();
    start_server_on_port(root, 0).await
}

async fn start_server_on_port(root: PathBuf, port: u16) -> u16 {
    prepare_root(&root);
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    serve(root, listener, None).await
}

async fn wait_for_output(receiver: &mut mpsc::UnboundedReceiver<SessionEvent>, expected: &[u8]) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let event = tokio::time::timeout_at(deadline, receiver.recv())
            .await
            .unwrap()
            .unwrap();
        if let SessionEvent::Output { data } = event {
            let bytes = data;
            if bytes
                .windows(expected.len())
                .any(|window| window == expected)
            {
                return;
            }
        }
    }
}

fn approved_fingerprint(result: &std::result::Result<SshSession, CoreError>) -> String {
    match result {
        Err(CoreError::HostKey(ConnectOutcome::UnknownHost { host_key })) => {
            host_key.fingerprint.clone()
        }
        _ => panic!("expected an unknown host key"),
    }
}

#[test]
fn sftp_version_packet_round_trip() {
    use bytes::{Buf, Bytes};
    use russh_sftp::protocol::{Packet, Version};
    let mut bytes = Bytes::try_from(Packet::Version(Version::new())).unwrap();
    assert_eq!(bytes.get_u32(), 5);
    assert_eq!(bytes[0], 2);
    assert!(matches!(
        Packet::try_from(&mut bytes),
        Ok(Packet::Version(_))
    ));
}

#[tokio::test]
async fn sftp_server_version_round_trip() {
    let temporary = tempfile::tempdir().unwrap();
    let (client, server) = tokio::io::duplex(4096);
    tokio::spawn(russh_sftp::server::run(
        server,
        TestSftp::new(temporary.path().to_path_buf()),
    ));
    let session = russh_sftp::client::SftpSession::new(client).await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test]
async fn rejected_integration_exec_reopens_an_ordinary_pty() {
    let temporary = tempfile::tempdir().unwrap();
    let port = start_server(temporary.path().join("remote")).await;
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let connect = |approval| {
        SshSession::connect_with_shell(
            "127.0.0.1".into(),
            port,
            "tester".into(),
            Credentials::Password("test-password".into()),
            Arc::new(
                KnownHosts::open(temporary.path().join("hosts.json"))
                    .unwrap()
                    .approving_host_key(approval),
            ),
            rusth_core::ShellIntegration::Auto,
            Arc::new({
                let sender = sender.clone();
                move |event| {
                    let _ = sender.send(event);
                }
            }),
        )
    };
    let unknown = connect(None).await;
    let session = connect(Some(approved_fingerprint(&unknown))).await.unwrap();
    wait_for_output(&mut receiver, b"test@rusth:~$").await;
    session
        .write(b"echo after-fallback\r".to_vec())
        .await
        .unwrap();
    wait_for_output(&mut receiver, b"after-fallback").await;
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn cancelled_performance_handshakes_close_late_channels() {
    use russh::ChannelMsg;
    let temp = tempfile::tempdir().unwrap();
    let (hold, mut pending) = mpsc::unbounded_channel();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = serve(temp.path().into(), listener, Some(hold)).await;
    let connect = |approval| {
        SshSession::connect_with_known_hosts(
            "127.0.0.1".into(),
            port,
            "tester".into(),
            Credentials::Password("test-password".into()),
            Arc::new(
                KnownHosts::open(temp.path().join("hosts.json"))
                    .unwrap()
                    .approving_host_key(approval),
            ),
            Arc::new(|_| {}),
        )
    };
    let unknown = connect(None).await;
    let ssh = connect(Some(approved_fingerprint(&unknown))).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        for after_open in [false, true] {
            let client = ssh.clone();
            let task = tokio::spawn(async move { client.performance_probe().await });
            let (reply, mut ch) = pending.recv().await.unwrap();
            if after_open {
                reply.accept().await;
                assert!(matches!(ch.wait().await, Some(ChannelMsg::Exec { command, .. }) if command == b"sh -s"));
                task.abort();
                let _ = task.await;
            } else {
                task.abort();
                let _ = task.await;
                reply.accept().await;
            }
            // No command payload should reach a channel after cancellation.
            assert!(matches!(ch.wait().await, Some(ChannelMsg::Close)));
        }
    }).await.expect("cancelled performance channel leaked");
    ssh.sftp.canonicalize(".").await.unwrap();
    ssh.disconnect().await.unwrap();
}

#[tokio::test]
async fn password_pty_and_sftp_round_trip() {
    let temporary = tempfile::tempdir().unwrap();
    let port = start_server(temporary.path().join("remote")).await;
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let (stage_sender, mut stage_receiver) = mpsc::unbounded_channel();
    let hook = move |event| {
        if matches!(event, SessionEvent::Stage { .. }) {
            let _ = stage_sender.send(event);
        } else {
            let _ = sender.send(event);
        }
    };

    let unknown = SshSession::connect_with_known_hosts(
        "127.0.0.1".into(),
        port,
        "tester".into(),
        Credentials::Password("test-password".into()),
        Arc::new(KnownHosts::open(temporary.path().join("known-hosts.json")).unwrap()),
        Arc::new(hook.clone()),
    )
    .await;
    assert!(matches!(unknown, Err(CoreError::HostKey(_))));

    let session = SshSession::connect_with_known_hosts(
        "127.0.0.1".into(),
        port,
        "tester".into(),
        Credentials::Password("test-password".into()),
        Arc::new(
            KnownHosts::open(temporary.path().join("known-hosts.json"))
                .unwrap()
                .approving_host_key(Some(approved_fingerprint(&unknown))),
        ),
        Arc::new(hook),
    )
    .await
    .unwrap();

    let mut stages = Vec::new();
    while let Ok(event) = stage_receiver.try_recv() {
        if let SessionEvent::Stage { stage } = event {
            stages.push(stage);
        }
    }
    assert!(stages.len() >= 5);
    assert_eq!(
        &stages[stages.len() - 5..],
        &[
            ConnectionStage::TransportConnected,
            ConnectionStage::HostKeyVerified,
            ConnectionStage::AuthenticationStarted,
            ConnectionStage::AuthenticationCompleted,
            ConnectionStage::SessionReady,
        ]
    );

    wait_for_output(&mut receiver, b"test@rusth:~$").await;
    session.resize(120, 40).await.unwrap();
    session.write(b"hello-pty\r".to_vec()).await.unwrap();
    wait_for_output(&mut receiver, b"hello-pty").await;
    // The server replies with two messages per submission. Exercise more than
    // russh's 100-message client channel capacity before reusing the same SFTP session.
    for index in 0..64 {
        let command = format!("ls # {index}\r");
        session.write(command.as_bytes().to_vec()).await.unwrap();
        wait_for_output(&mut receiver, command.as_bytes()).await;
        wait_for_output(&mut receiver, b"test@rusth:~$").await;
    }
    while receiver.try_recv().is_ok() {}
    // A restricted server rejects exec. The existing terminal and SFTP
    // subsystem must keep working and never receive the collector script.
    assert!(matches!(
        session.performance_probe().await,
        Err(rusth_core::performance::ProbeError::Channel)
    ));
    assert_eq!(
        session.remote_owner_name(1000).await.as_deref(),
        Some("tester")
    );
    assert_eq!(session.remote_owner_name(1001).await, None);
    assert_eq!(session.remote_owner_name(1002).await, None);
    assert_eq!(
        session.remote_group_name(1000).await.as_deref(),
        Some("developers")
    );
    assert_eq!(session.remote_group_name(1001).await, None);
    assert_eq!(
        session.sftp.read("/welcome.txt").await.unwrap(),
        b"hello from test server"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(150), receiver.recv())
            .await
            .is_err()
    );

    assert_eq!(session.sftp.canonicalize(".").await.unwrap().as_str(), "/");
    let entries = sftp::list_remote(&session.sftp, "/").await.unwrap();
    assert!(entries.iter().any(|entry| entry.name == "welcome.txt"));
    let refreshed = sftp::list_remote(&session.sftp, "/").await.unwrap();
    assert!(refreshed.iter().any(|entry| entry.name == "welcome.txt"));

    let local_upload = temporary.path().join("local-upload.txt");
    std::fs::write(&local_upload, b"upload contents").unwrap();
    sftp::upload(
        &session.sftp,
        &local_upload,
        "/uploaded.txt",
        false,
        &sftp::new_cancel_flag(),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        session.sftp.read("/uploaded.txt").await.unwrap(),
        b"upload contents"
    );

    let local_folder = temporary.path().join("local-folder");
    std::fs::create_dir_all(local_folder.join("nested")).unwrap();
    std::fs::create_dir_all(local_folder.join("empty")).unwrap();
    std::fs::write(local_folder.join("a.txt"), b"first").unwrap();
    std::fs::write(local_folder.join("nested/b.txt"), b"second").unwrap();
    let batch_progress = Arc::new(std::sync::Mutex::new(Vec::new()));
    let progress_sink = batch_progress.clone();
    let batch_result = sftp::upload_batch(
        &session.sftp,
        &[UploadItem {
            local_path: local_folder.to_string_lossy().into_owned(),
            remote_path: "/batch-folder".into(),
            overwrite: false,
        }],
        &sftp::new_cancel_flag(),
        move |progress| progress_sink.lock().unwrap().push(progress),
    )
    .await
    .unwrap();
    assert_eq!(batch_result.file_count, 2);
    assert_eq!(batch_result.total_bytes, 11);
    assert_eq!(
        session.sftp.read("/batch-folder/a.txt").await.unwrap(),
        b"first"
    );
    assert_eq!(
        session
            .sftp
            .read("/batch-folder/nested/b.txt")
            .await
            .unwrap(),
        b"second"
    );
    assert!(session
        .sftp
        .try_exists("/batch-folder/empty")
        .await
        .unwrap());
    {
        let batch_progress = batch_progress.lock().unwrap();
        assert_eq!(batch_progress.last().unwrap().file_count, 2);
        assert_eq!(batch_progress.last().unwrap().transferred, 11);
        assert!(batch_progress.iter().all(|event| event.total == 11));
        assert!(batch_progress
            .windows(2)
            .all(|pair| pair[1].transferred >= pair[0].transferred));
        assert!(batch_progress
            .iter()
            .any(|progress| progress.file_name == "local-folder/nested/b.txt"));
    }

    let download_root = temporary.path().join("download-folder");
    let download_progress = Arc::new(std::sync::Mutex::new(Vec::new()));
    let progress_sink = download_progress.clone();
    let download_result = sftp::download_batch(
        &session.sftp,
        &[DownloadItem {
            remote_path: "/batch-folder".into(),
            local_path: download_root.to_string_lossy().into_owned(),
            overwrite: false,
        }],
        move |progress| progress_sink.lock().unwrap().push(progress),
    )
    .await
    .unwrap();
    assert_eq!(download_result.file_count, 2);
    assert_eq!(download_result.total_bytes, 11);
    assert_eq!(
        std::fs::read(download_root.join("a.txt")).unwrap(),
        b"first"
    );
    assert_eq!(
        std::fs::read(download_root.join("nested/b.txt")).unwrap(),
        b"second"
    );
    assert!(download_root.join("empty").is_dir());
    {
        let download_progress = download_progress.lock().unwrap();
        assert_eq!(download_progress.last().unwrap().file_count, 2);
        assert_eq!(download_progress.last().unwrap().transferred, 11);
        assert!(download_progress.iter().all(|event| event.total == 11));
        assert!(download_progress
            .windows(2)
            .all(|pair| pair[1].transferred >= pair[0].transferred));
        assert!(download_progress
            .iter()
            .any(|progress| progress.file_name == "batch-folder/nested/b.txt"));
    }

    // overwrite=false must refuse an existing local file; overwrite=true replaces it.
    let refused = sftp::download_batch(
        &session.sftp,
        &[DownloadItem {
            remote_path: "/batch-folder".into(),
            local_path: download_root.to_string_lossy().into_owned(),
            overwrite: false,
        }],
        |_| {},
    )
    .await;
    assert!(refused.is_err());
    std::fs::write(download_root.join("a.txt"), b"stale").unwrap();
    sftp::download_batch(
        &session.sftp,
        &[DownloadItem {
            remote_path: "/batch-folder".into(),
            local_path: download_root.to_string_lossy().into_owned(),
            overwrite: true,
        }],
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(download_root.join("a.txt")).unwrap(),
        b"first"
    );

    // Same contract on the upload side: refuse then replace a remote file.
    let upload_refused = sftp::upload_batch(
        &session.sftp,
        &[UploadItem {
            local_path: download_root.join("a.txt").to_string_lossy().into_owned(),
            remote_path: "/batch-folder/a.txt".into(),
            overwrite: false,
        }],
        &sftp::new_cancel_flag(),
        |_| {},
    )
    .await;
    assert!(upload_refused.is_err());
    std::fs::write(download_root.join("a.txt"), b"replaced").unwrap();
    sftp::upload_batch(
        &session.sftp,
        &[UploadItem {
            local_path: download_root.join("a.txt").to_string_lossy().into_owned(),
            remote_path: "/batch-folder/a.txt".into(),
            overwrite: true,
        }],
        &sftp::new_cancel_flag(),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        session.sftp.read("/batch-folder/a.txt").await.unwrap(),
        b"replaced"
    );

    let local_download = temporary.path().join("download.txt");
    sftp::download(
        &session.sftp,
        "/welcome.txt",
        &local_download,
        false,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(local_download).unwrap(),
        b"hello from test server"
    );

    session.sftp.create_dir("/folder").await.unwrap();
    session
        .sftp
        .rename("/uploaded.txt", "/folder/renamed.txt")
        .await
        .unwrap();
    session
        .sftp
        .remove_file("/folder/renamed.txt")
        .await
        .unwrap();
    session.sftp.remove_dir("/folder").await.unwrap();
    session.disconnect().await.unwrap();
    // Wait for the watcher to release its hook instead of sleeping for a poll interval.
    drop(session);
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(event) = receiver.recv().await {
            if let SessionEvent::Error { message } = event {
                panic!("intentional disconnect reported an error: {message}");
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn host_key_approval_must_match_presented_fingerprint() {
    let temporary = tempfile::tempdir().unwrap();
    let port = start_server(temporary.path().join("remote")).await;
    let known_hosts_path = temporary.path().join("known-hosts.json");
    let result = SshSession::connect_with_known_hosts(
        "127.0.0.1".into(),
        port,
        "tester".into(),
        Credentials::Password("test-password".into()),
        Arc::new(
            KnownHosts::open(&known_hosts_path)
                .unwrap()
                .approving_host_key(Some("SHA256:not-the-server-key".into())),
        ),
        Arc::new(|_| {}),
    )
    .await;
    assert!(matches!(
        result,
        Err(CoreError::HostKey(ConnectOutcome::HostKeyChanged { .. }))
    ));
    assert!(!known_hosts_path.exists());
}

#[tokio::test]
async fn failed_host_key_save_reports_the_write_error() {
    let dir = tempfile::tempdir().unwrap();
    let port = start_server(dir.path().join("remote")).await;
    let file = dir.path().join("hosts.json");
    let connect = |approval| {
        SshSession::connect_with_known_hosts(
            "127.0.0.1".into(),
            port,
            "tester".into(),
            Credentials::Password("test-password".into()),
            Arc::new(
                KnownHosts::open(&file)
                    .unwrap()
                    .approving_host_key(approval),
            ),
            Arc::new(|_| {}),
        )
    };
    let initial = connect(None).await;
    std::fs::create_dir(file.with_extension("json.tmp")).unwrap();
    let error = connect(Some(approved_fingerprint(&initial)))
        .await
        .err()
        .unwrap();
    assert!(
        error.to_string().contains("无法保存 SSH 主机密钥"),
        "{error:?}"
    );
    assert!(!file.exists());
}

#[tokio::test]
async fn rejected_identity_takes_precedence_over_unreadable_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let port = start_server(dir.path().join("remote")).await;
    let key = PrivateKey::random(&mut rand10::rng(), Algorithm::Ed25519).unwrap();
    let valid = dir.path().join("valid");
    let invalid = dir.path().join("invalid");
    std::fs::write(
        &valid,
        key.to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap(),
    )
    .unwrap();
    std::fs::write(&invalid, b"not a key").unwrap();
    let connect = |paths, approval| {
        SshSession::connect_with_known_hosts(
            "127.0.0.1".into(),
            port,
            "reject-keys".into(),
            Credentials::DefaultIdentities {
                paths,
                passphrase: None,
            },
            Arc::new(
                KnownHosts::open(dir.path().join("hosts.json"))
                    .unwrap()
                    .approving_host_key(approval),
            ),
            Arc::new(|_| {}),
        )
    };
    let initial = connect(vec![valid.clone()], None).await;
    assert!(matches!(
        connect(vec![invalid.clone()], Some(approved_fingerprint(&initial))).await,
        Err(CoreError::RusshKey(_))
    ));
    for paths in [vec![valid.clone(), invalid.clone()], vec![invalid, valid]] {
        assert!(matches!(
            connect(paths, None).await,
            Err(CoreError::AuthenticationFailed)
        ));
    }
}

#[tokio::test]
async fn private_key_authentication_works() {
    let temporary = tempfile::tempdir().unwrap();
    let port = start_server(temporary.path().join("remote")).await;
    let key = PrivateKey::random(&mut rand10::rng(), Algorithm::Ed25519).unwrap();
    let key_path = temporary.path().join("id_ed25519");
    std::fs::write(
        &key_path,
        key.to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap(),
    )
    .unwrap();
    let unknown = SshSession::connect_with_known_hosts(
        "127.0.0.1".into(),
        port,
        "tester".into(),
        Credentials::PrivateKey {
            path: key_path.clone(),
            passphrase: None,
        },
        Arc::new(KnownHosts::open(temporary.path().join("known-hosts.json")).unwrap()),
        Arc::new(|_| {}),
    )
    .await;
    let session = SshSession::connect_with_known_hosts(
        "127.0.0.1".into(),
        port,
        "tester".into(),
        Credentials::PrivateKey {
            path: key_path,
            passphrase: None,
        },
        Arc::new(
            KnownHosts::open(temporary.path().join("known-hosts.json"))
                .unwrap()
                .approving_host_key(Some(approved_fingerprint(&unknown))),
        ),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    assert_eq!(session.sftp.canonicalize(".").await.unwrap().as_str(), "/");
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn vault_keeps_private_key_path_without_saving_secrets() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("connections.json");
    let mut vault = Vault::open(&path).await.unwrap();
    let input = ConnectionInput {
        id: None,
        name: "Key host".into(),
        host: "127.0.0.1".into(),
        port: 22,
        username: "tester".into(),
        auth_method: AuthMethod::PrivateKey,
        password: None,
        key_path: Some("C:\\Users\\tester\\.ssh\\id_ed25519".into()),
        passphrase: None,
        save_secret: false,
        shell_integration: Default::default(),
    };
    let saved = vault.save(&input).await.unwrap();
    assert!(!saved.has_saved_secret);
    assert_eq!(
        saved.key_path.as_deref(),
        Some("C:\\Users\\tester\\.ssh\\id_ed25519")
    );

    let reopened = Vault::open(path).await.unwrap();
    let reconnect = ConnectionInput {
        key_path: None,
        ..input
    };
    assert!(matches!(
        reopened.credentials_for(&saved.id, &reconnect).unwrap(),
        Credentials::PrivateKey { path, passphrase: None }
            if path == Path::new("C:\\Users\\tester\\.ssh\\id_ed25519")
    ));
}

#[tokio::test]
async fn transient_password_is_used_without_being_persisted() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("connections.json");
    let mut vault = Vault::open(&path).await.unwrap();
    let input = ConnectionInput {
        id: None,
        name: "Transient".into(),
        host: "127.0.0.1".into(),
        port: 22,
        username: "tester".into(),
        auth_method: AuthMethod::Password,
        password: Some("temporary-password".into()),
        key_path: None,
        passphrase: None,
        save_secret: false,
        shell_integration: Default::default(),
    };
    let saved = vault.save(&input).await.unwrap();
    assert!(!std::fs::read_to_string(&path)
        .unwrap()
        .contains("temporary-password"));
    let reopened = Vault::open(path).await.unwrap();
    assert!(matches!(
        reopened.credentials_for(&saved.id, &input).unwrap(),
        Credentials::Password(password) if password == "temporary-password"
    ));
}

#[cfg(windows)]
#[tokio::test]
async fn vault_encrypts_password_with_dpapi() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("connections.json");
    let mut vault = Vault::open(&path).await.unwrap();
    let input = ConnectionInput {
        id: None,
        name: "Test".into(),
        host: "127.0.0.1".into(),
        port: 22,
        username: "tester".into(),
        auth_method: AuthMethod::Password,
        password: Some("do-not-store-in-plaintext".into()),
        key_path: None,
        passphrase: None,
        save_secret: true,
        shell_integration: Default::default(),
    };
    let saved = vault.save(&input).await.unwrap();
    assert!(saved.has_saved_secret);
    let file = std::fs::read_to_string(path).unwrap();
    assert!(!file.contains("do-not-store-in-plaintext"));
    let reopened = Vault::open(temporary.path().join("connections.json"))
        .await
        .unwrap();
    assert!(
        matches!(reopened.credentials_for(&saved.id, &input).unwrap(), Credentials::Password(password) if password == "do-not-store-in-plaintext")
    );
}

#[tokio::test]
async fn remote_delete_recurses_non_empty_directory() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    std::fs::create_dir_all(root.join("tree/nested")).unwrap();
    std::fs::write(root.join("tree/nested/b.txt"), b"b").unwrap();
    std::fs::write(root.join("tree/a.txt"), b"a").unwrap();
    std::fs::write(root.join("f.txt"), b"f").unwrap();

    let (client, server) = tokio::io::duplex(4096);
    tokio::spawn(russh_sftp::server::run(
        server,
        TestSftp::new(root.to_path_buf()),
    ));
    let sftp = russh_sftp::client::SftpSession::new(client).await.unwrap();

    let (files, dirs) = sftp::remote_tree_stats(&sftp, "/tree").await.unwrap();
    assert_eq!((files, dirs), (2, 2));
    assert_eq!(
        sftp::remote_tree_stats(&sftp, "/f.txt").await.unwrap(),
        (1, 0)
    );

    // The count the confirm dialog gets is the number of removals the walk has
    // to make, which is what its progress bar counts down.
    let mut events = Vec::new();
    let result = sftp::delete_remote_tree(
        &sftp,
        "/tree",
        Some(files + dirs),
        &sftp::new_cancel_flag(),
        |update| events.push(update),
    )
    .await
    .unwrap();
    assert!(!root.join("tree").exists());
    assert!(!result.cancelled);
    assert_eq!(result.removed, 4);
    // A local walk finishes inside one throttle window, so what survives is the
    // first removal (which gets the bar off zero) and the final count.
    assert_eq!(events.first().unwrap().removed, 1);
    let last = events.last().unwrap();
    assert_eq!(
        (last.removed, last.total, last.root.as_str()),
        (4, 4, "/tree")
    );
    assert!(events
        .windows(2)
        .all(|pair| pair[0].removed < pair[1].removed));

    sftp::delete_remote_tree(
        &sftp,
        "/f.txt",
        Some(1),
        &sftp::new_cancel_flag(),
        |update| events.push(update),
    )
    .await
    .unwrap();
    assert!(!root.join("f.txt").exists());
    sftp.close().await.unwrap();
}

/// 取消 stops the walk between entries rather than in the middle of one, so
/// what is already gone stays gone and the directories still holding something
/// are left for the next attempt — a half-deleted tree is not an error.
#[tokio::test]
async fn remote_delete_cancel_stops_between_entries() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path();
    std::fs::create_dir_all(root.join("tree/nested")).unwrap();
    std::fs::write(root.join("tree/nested/b.txt"), b"b").unwrap();
    std::fs::write(root.join("tree/a.txt"), b"a").unwrap();

    let sftp = sftp_over_pipe(root).await;

    // The first progress event is one entry down, which is where a 取消 click
    // lands in practice.
    let cancel = sftp::new_cancel_flag();
    let cancel_on_first_entry = cancel.clone();
    let mut events = Vec::new();
    let result = sftp::delete_remote_tree(&sftp, "/tree", None, &cancel, |update| {
        events.push(update);
        cancel_on_first_entry.store(true, std::sync::atomic::Ordering::Relaxed);
    })
    .await
    .unwrap();

    assert!(result.cancelled);
    assert!(
        (1..4).contains(&result.removed),
        "stopped part way: {result:?}"
    );
    // Nobody counted this tree, so the bar has no total to show.
    assert!(events.iter().all(|update| update.total == 0));
    assert!(
        root.join("tree").exists(),
        "the directory the walk stopped inside stays behind"
    );

    // Deleting the same folder again finishes the job.
    let result = sftp::delete_remote_tree(&sftp, "/tree", None, &sftp::new_cancel_flag(), |_| {})
        .await
        .unwrap();
    assert!(!result.cancelled);
    assert!(!root.join("tree").exists());
    sftp.close().await.unwrap();
}

/// A cancel test only needs the transfer loop and its flag, so it talks SFTP
/// straight over a pipe instead of paying for a whole SSH session.
async fn sftp_over_pipe(root: &Path) -> russh_sftp::client::SftpSession {
    sftp_over_pipe_with(TestSftp::new(root.to_path_buf())).await
}

async fn sftp_over_pipe_with(handler: TestSftp) -> russh_sftp::client::SftpSession {
    let (client, server) = tokio::io::duplex(64 * 1024);
    tokio::spawn(russh_sftp::server::run(server, handler));
    russh_sftp::client::SftpSession::new(client).await.unwrap()
}

#[tokio::test]
async fn open_cancellation_does_not_wait_for_a_stalled_read() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    std::fs::write(remote.path().join("data.bin"), b"test").unwrap();
    let mut handler = TestSftp::new(remote.path().into());
    let (started, reading) = tokio::sync::oneshot::channel();
    let (resume, stalled) = tokio::sync::oneshot::channel();
    handler.stall_read = Some((started, stalled));
    let session = sftp_over_pipe_with(handler).await;
    let cancel = sftp::new_cancel_flag();
    let copy = local.path().join("data.bin");
    let result = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        let (result, ()) = tokio::join!(
            sftp::download_with_digest(&session, "/data.bin", &copy, &cancel, |_| panic!(
                "no data yet"
            )),
            async {
                reading.await.unwrap();
                cancel.store(true, std::sync::atomic::Ordering::Release);
            }
        );
        result
    })
    .await
    .expect("a stalled read must not block cancellation");
    assert!(matches!(result, Err(CoreError::Cancelled)));
    assert_eq!(std::fs::read_dir(local.path()).unwrap().count(), 0);
    resume.send(()).unwrap();
    assert_eq!(session.metadata("/data.bin").await.unwrap().size, Some(4));
}

#[tokio::test]
async fn opening_a_file_reports_bytes_and_can_be_cancelled_then_retried() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let bytes = (0..200_003).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    std::fs::write(remote.path().join("data.bin"), &bytes).unwrap();
    let session = sftp_over_pipe(remote.path()).await;
    let copy = local.path().join("data.bin");
    let total = bytes.len() as u64;

    for cancel_at_end in [false, true] {
        let cancel = sftp::new_cancel_flag();
        let result = sftp::download_with_digest(&session, "/data.bin", &copy, &cancel, |p| {
            assert_eq!(p.total, total);
            if !cancel_at_end || p.transferred == total {
                cancel.store(true, std::sync::atomic::Ordering::Release);
            }
        })
        .await;
        assert!(matches!(result, Err(CoreError::Cancelled)));
        assert_eq!(std::fs::read_dir(local.path()).unwrap().count(), 0);
    }

    let mut received = 0;
    let digest = sftp::download_with_digest(
        &session,
        "/data.bin",
        &copy,
        &sftp::new_cancel_flag(),
        |p| {
            assert!(p.transferred > received && p.transferred <= total);
            received = p.transferred;
        },
    )
    .await
    .unwrap();
    assert_eq!(received, total);
    assert_eq!(digest, sftp::file_digest(bytes.as_slice()).await.unwrap());
    assert_eq!(std::fs::read(copy).unwrap(), bytes);
}

#[tokio::test]
async fn interrupted_overwrite_preserves_the_existing_local_file() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    std::fs::write(remote.path().join("report.txt"), vec![b'x'; 128 * 1024]).unwrap();
    let existing = local.path().join("report.txt");
    std::fs::write(&existing, b"original").unwrap();
    let mut handler = TestSftp::new(remote.path().into());
    handler.fail_read_at = Some(32 * 1024);
    let connection = sftp_over_pipe_with(handler).await;
    let reported = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let received = reported.clone();

    assert!(sftp::download(
        &connection,
        "/report.txt",
        &existing,
        true,
        move |progress| {
            if progress.transferred > 0 {
                received.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    )
    .await
    .is_err());

    assert!(reported.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(std::fs::read(&existing).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(local.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn folder_conflict_is_found_before_any_local_files_are_written() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    std::fs::write(remote.path().join("a-new.txt"), b"new").unwrap();
    std::fs::write(remote.path().join("z-existing.txt"), b"remote").unwrap();
    let existing = local.path().join("z-existing.txt");
    std::fs::write(&existing, b"local").unwrap();
    let connection = sftp_over_pipe(remote.path()).await;
    let mut item = DownloadItem {
        remote_path: "/".into(),
        local_path: local.path().to_string_lossy().into_owned(),
        overwrite: false,
    };

    let error = sftp::download_batch(&connection, std::slice::from_ref(&item), |_| {})
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "本地文件已存在");
    assert!(!local.path().join("a-new.txt").exists());
    assert_eq!(std::fs::read(&existing).unwrap(), b"local");

    item.overwrite = true;
    let result = sftp::download_batch(&connection, &[item], |_| {})
        .await
        .unwrap();
    assert_eq!(result.file_count, 2);
    assert_eq!(std::fs::read(&existing).unwrap(), b"remote");
    assert_eq!(
        std::fs::read(local.path().join("a-new.txt")).unwrap(),
        b"new"
    );
}

#[tokio::test]
async fn permissions_edit_preserves_type_and_rejects_a_stale_mode() {
    let remote = tempfile::tempdir().unwrap();
    std::fs::write(remote.path().join("config.xml"), b"<config/>").unwrap();
    let connection = sftp_over_pipe(remote.path()).await;
    let path = "/config.xml";
    let properties = sftp::remote_properties(&connection, path).await.unwrap();
    assert_eq!(properties.kind, rusth_core::RemoteEntryKind::File);
    assert_eq!(properties.size, Some(9));
    assert_eq!(properties.mode, Some(0o644));

    sftp::set_remote_permissions(&connection, path, 0o2640, 0o644)
        .await
        .unwrap();
    assert!(
        sftp::set_remote_permissions(&connection, path, 0o600, 0o644)
            .await
            .is_err()
    );
    assert!(
        sftp::set_remote_permissions(&connection, path, 0o10000, 0o2640)
            .await
            .is_err()
    );
    let properties = sftp::remote_properties(&connection, path).await.unwrap();
    assert_eq!(properties.kind, rusth_core::RemoteEntryKind::File);
    assert_eq!(properties.mode, Some(0o2640));
    assert_eq!(properties.permissions.as_deref(), Some("rw-r-----"));
    assert_eq!(
        std::fs::read(remote.path().join("config.xml")).unwrap(),
        b"<config/>"
    );
    connection.close().await.unwrap();
}

#[tokio::test]
async fn local_edit_replaces_only_the_original_remote_revision() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let original = remote.path().join("合同.pdf");
    let snapshot = local.path().join("snapshot");
    let path = "/合同.pdf";
    let initial = b"%PDF\0before";
    let altered = b"%PDF\0edited";
    let concurrent = b"%PDF\0server";
    std::fs::write(&original, initial).unwrap();
    std::fs::write(&snapshot, altered).unwrap();
    let connection = sftp_over_pipe(remote.path()).await;
    let baseline = sftp::file_digest(initial.as_slice()).await.unwrap();

    sftp::replace_edited_file(&connection, path, path, &snapshot, baseline)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&original).unwrap(), altered);

    let baseline = sftp::file_digest(altered.as_slice()).await.unwrap();
    std::fs::write(&original, concurrent).unwrap();
    let error = sftp::replace_edited_file(&connection, path, path, &snapshot, baseline)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("远程文件已被更改"));
    assert_eq!(std::fs::read(&original).unwrap(), concurrent);
    assert_eq!(std::fs::read_dir(remote.path()).unwrap().count(), 1);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn upload_cancel_stops_mid_file_and_leaves_no_half_file() {
    let temporary = tempfile::tempdir().unwrap();
    let sftp = sftp_over_pipe(temporary.path()).await;
    let local = temporary.path().join("big.bin");
    std::fs::write(&local, vec![b'x'; 512 * 1024]).unwrap();

    // The first progress event is one written chunk in, which is the moment a
    // 取消 click lands in practice.
    let cancel = sftp::new_cancel_flag();
    let cancel_on_first_chunk = cancel.clone();
    let progress = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = progress.clone();
    let error = sftp::upload(&sftp, &local, "/half.bin", false, &cancel, move |update| {
        sink.lock().unwrap().push(update.transferred);
        cancel_on_first_chunk.store(true, std::sync::atomic::Ordering::Relaxed);
    })
    .await
    .unwrap_err();
    assert!(matches!(error, CoreError::Cancelled));

    // Copied out of the mutex before the next await, so no guard is held.
    let chunks = progress.lock().unwrap().clone();
    assert_eq!(
        chunks.as_slice(),
        &[64 * 1024],
        "the loop stops at the next chunk boundary"
    );

    // A half-file on the server would look uploaded, so it is removed again;
    // the local source is untouched.
    assert!(!sftp.try_exists("/half.bin").await.unwrap());
    assert_eq!(std::fs::metadata(&local).unwrap().len(), 512 * 1024);

    // A flag raised before the batch starts creates nothing at all.
    let cancel = sftp::new_cancel_flag();
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let result = sftp::upload_batch(
        &sftp,
        &[UploadItem {
            local_path: local.to_string_lossy().into_owned(),
            remote_path: "/never.bin".into(),
            overwrite: false,
        }],
        &cancel,
        |_| {},
    )
    .await
    .unwrap();
    assert!(result.cancelled);
    assert_eq!((result.file_count, result.total_bytes), (0, 0));
    assert!(!sftp.try_exists("/never.bin").await.unwrap());

    sftp.close().await.unwrap();
}

#[tokio::test]
async fn upload_cancel_between_files_keeps_what_already_crossed() {
    let temporary = tempfile::tempdir().unwrap();
    // The server root and the local folder being dropped are separate: sharing
    // one would make the upload target itself an existing remote file.
    let root = temporary.path().join("server");
    std::fs::create_dir_all(&root).unwrap();
    let sftp = sftp_over_pipe(&root).await;
    let folder = temporary.path().join("local/drop");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), b"kept").unwrap();
    std::fs::write(folder.join("b.bin"), vec![b'y'; 256 * 1024]).unwrap();

    // Cancel the moment the second file starts writing: the finished first file
    // stays, the second is dropped mid-write.
    let cancel = sftp::new_cancel_flag();
    let cancel_on_second_file = cancel.clone();
    let result = sftp::upload_batch(
        &sftp,
        &[UploadItem {
            local_path: folder.to_string_lossy().into_owned(),
            remote_path: "/drop".into(),
            overwrite: false,
        }],
        &cancel,
        move |progress| {
            if progress.file_index == 2 {
                cancel_on_second_file.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    )
    .await
    .unwrap();

    assert!(result.cancelled);
    assert_eq!((result.file_count, result.total_bytes), (1, 4));
    assert_eq!(sftp.read("/drop/a.txt").await.unwrap(), b"kept");
    assert!(!sftp.try_exists("/drop/b.bin").await.unwrap());

    sftp.close().await.unwrap();
}

#[tokio::test]
async fn ownership_failure_preserves_original_and_explains_the_error() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let original = remote.path().join("original");
    let source = local.path().join("update");
    std::fs::write(&original, b"keep").unwrap();
    std::fs::write(&source, b"replace").unwrap();
    let mut server = TestSftp::new(remote.path().into());
    server.foreign_owner = Some(original.clone());
    let sftp = sftp_over_pipe_with(server).await;
    let error = sftp::upload(
        &sftp,
        &source,
        "/original",
        true,
        &sftp::new_cancel_flag(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("所有者"));
    assert_eq!(std::fs::read(original).unwrap(), b"keep");
    assert_eq!(std::fs::read_dir(remote.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn cancelled_download_counts_only_published_files() {
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let sftp = sftp_over_pipe(remote.path()).await;
    let items = ["first", "second"].map(|name| {
        std::fs::write(remote.path().join(name), b"hello").unwrap();
        DownloadItem {
            remote_path: format!("/{name}"),
            local_path: local.path().join(name).to_string_lossy().into_owned(),
            overwrite: false,
        }
    });
    let flag = sftp::new_cancel_flag();
    let signal = flag.clone();
    let result = sftp::download_batch_with_summary(&sftp, &items, &flag, move |p| {
        if p.file_index == 2 {
            signal.store(true, std::sync::atomic::Ordering::Release);
        }
    })
    .await
    .unwrap();
    assert!(result.cancelled);
    assert_eq!((result.file_count, result.total_bytes), (1, 5));
    assert!(local.path().join("first").exists());
    assert!(!local.path().join("second").exists());
}

#[tokio::test]
async fn cancelled_overwrites_preserve_originals_and_remove_staging_files() {
    use std::sync::atomic::Ordering;
    let remote = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let sftp = sftp_over_pipe(remote.path()).await;
    let remote_file = remote.path().join("existing.bin");
    let local_file = local.path().join("existing.bin");
    let payload = vec![42; 256 * 1024];
    std::fs::write(&remote_file, b"original").unwrap();
    std::fs::write(&local_file, &payload).unwrap();
    let flag = sftp::new_cancel_flag();
    let signal = flag.clone();
    let result = sftp::upload(
        &sftp,
        &local_file,
        "/existing.bin",
        true,
        &flag,
        move |_| signal.store(true, Ordering::Release),
    )
    .await;
    assert!(matches!(result, Err(CoreError::Cancelled)));
    assert_eq!(std::fs::read(&remote_file).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(remote.path()).unwrap().count(), 1);
    assert!(matches!(
        sftp::list_remote_cancellable(&sftp, "/", &flag).await,
        Err(CoreError::Cancelled)
    ));
    std::fs::write(&remote_file, &payload).unwrap();
    std::fs::write(&local_file, b"original").unwrap();
    let flag = sftp::new_cancel_flag();
    let signal = flag.clone();
    let items = [DownloadItem {
        remote_path: "/existing.bin".into(),
        local_path: local_file.to_string_lossy().into_owned(),
        overwrite: true,
    }];
    let result = sftp::download_batch_cancellable(&sftp, &items, &flag, move |_| {
        signal.store(true, Ordering::Release)
    })
    .await;
    assert!(matches!(result, Err(CoreError::Cancelled)));
    assert_eq!(std::fs::read(&local_file).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(local.path()).unwrap().count(), 1);
}
