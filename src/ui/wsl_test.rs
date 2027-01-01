//! Windows GPUI end-to-end checks against a dedicated WSL OpenSSH instance.
use super::*;
use crate::agent::Control;
use sha2::{Digest, Sha256};
use std::{env, fs};
mod completion;

// Exercise the production named pipe against an actual agent PTY. The
// synthetic bridge exists only in this isolated smoke-test profile.
async fn verify_resume(root: PathBuf) -> anyhow::Result<()> {
    use crate::agent_ipc::{self, Request};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::Value;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
    async fn open(name: &str, key: &Ed25519KeyPair) -> std::io::Result<NamedPipeClient> {
        let mut pipe = ClientOptions::new()
            .security_qos_flags(0x10000)
            .open(name)?;
        agent_ipc::write(&mut pipe, &Request::Hello).await?;
        let nonce = agent_ipc::read(&mut pipe).await?;
        let session = key.public_key().as_ref().try_into().unwrap();
        let proof = agent_ipc::Identity {
            session,
            client: None,
            signature: key
                .sign(&agent_ipc::challenge(&nonce, &session))
                .as_ref()
                .to_vec(),
        };
        agent_ipc::write(&mut pipe, &proof).await?;
        Ok(pipe)
    }
    async fn call(pipe: &mut NamedPipeClient, req: Request) -> std::io::Result<Value> {
        agent_ipc::write(pipe, &req).await?;
        agent_ipc::read(pipe).await
    }
    let name = agent_ipc::pipe_name(&root)?;
    let key = || {
        let der = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(der.as_ref()).unwrap()
    };
    let identity = key();
    let mut first = open(&name, &identity).await?;
    let result = call(
        &mut first,
        Request::Access {
            connection: "WSL Ubuntu".into(),
            source: "Resume test".into(),
            purpose: "Verify reconnect".into(),
        },
    )
    .await?;
    anyhow::ensure!(result["state"] == "ready", "initial grant {result}");
    let command = call(
        &mut first,
        Request::Execute {
            command: "echo RESUMED".into(),
        },
    )
    .await?;
    anyhow::ensure!(command["state"] == "running");
    drop(first);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut unrelated = open(&name, &key()).await?;
    anyhow::ensure!(call(&mut unrelated, Request::Status).await?["state"] == "denied");
    let mut second = open(&name, &identity).await?;
    let status = call(&mut second, Request::Status).await?;
    anyhow::ensure!(
        status["command_id"] == command["command_id"] && status["output"] == "RESUMED\n",
        "{status}"
    );
    anyhow::ensure!(call(&mut second, Request::Release).await?["state"] == "released");
    Ok(())
}

struct Trial {
    root: PathBuf,
    user: String,
    home: String,
    port: u16,
    key: String,
    fingerprint: String,
    pi: bool,
    agent: bool,
    completion: Option<String>,
    motion: bool,
    hash: String,
}

impl Trial {
    fn load() -> Option<Self> {
        let port = env::var("RUSTH_WSL_PORT").ok()?.parse().unwrap();
        let root = PathBuf::from(env::var_os("RUSTH_PROFILE").unwrap());
        let user = env::var("RUSTH_WSL_USER").unwrap();
        let home = env::var("RUSTH_WSL_HOME").unwrap();
        let key = env::var("RUSTH_WSL_KEY").unwrap();
        assert!(
            !root.join("connections.json").exists()
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("wsl-")
        );
        assert!(home.starts_with("/tmp/rusth-wsl-") && user.starts_with("rth"));
        assert!(std::path::Path::new(&key).starts_with(&root));
        let payload: Vec<u8> = (0..2_097_173u32)
            .map(|v| v.wrapping_mul(113).rotate_right(3) as u8)
            .collect();
        fs::write(root.join("数据 sample.bin"), &payload).unwrap();
        Some(Self {
            root,
            user,
            home,
            port,
            key,
            fingerprint: env::var("RUSTH_WSL_FP").unwrap(),
            motion: env::var("RUSTH_WSL_MOTION").as_deref() == Ok("1"),
            pi: env::var("RUSTH_WSL_PI").as_deref() == Ok("1"),
            agent: env::var("RUSTH_WSL_AGENT").as_deref() == Ok("1"),
            completion: env::var("RUSTH_WSL_COMPLETION")
                .ok()
                .filter(|v| !v.is_empty()),
            hash: hex::encode(Sha256::digest(payload)),
        })
    }
    fn check_motion(
        &self,
        step: usize,
        samples: &mut Vec<f32>,
        captures: &mut Vec<std::thread::JoinHandle<()>>,
        done: bool,
        w: &mut Window,
        c: &mut App,
    ) {
        let name = if step == 11 { "upload" } else { "download" };
        if done {
            for capture in captures.drain(..) {
                capture.join().unwrap();
            }
            let forward = samples.windows(2).filter(|pair| pair[1] > pair[0]).count();
            assert!(forward >= 2, "{name} fill fractions: {samples:?}");
            eprintln!("{name} verified, fill = {samples:?}");
            samples.clear();
            return;
        }
        w.draw(c).clear(c);
        let color = theme::DARK.accent;
        let Some(fraction) = super::smoke::task_fraction(w, color) else {
            return; // Still preparing, or refreshing the list after completion.
        };
        // Encoding a 150% DPI screenshot in a debug build can block the
        // event loop for over a second and skip most of a transfer.
        let mut capture = |w: &Window, path: PathBuf| {
            let image = w.render_to_image().unwrap();
            captures.push(std::thread::spawn(move || image.save(path).unwrap()));
        };
        if samples.len() < 2 {
            capture(
                w,
                self.root.join(format!("{name}-{:02}.png", samples.len())),
            );
        }
        samples.push(fraction);
        if samples.len() == 3 {
            // With reduced motion the fill jumps directly to the target and stays there.
            c.set_reduce_motion(true);
            w.refresh();
            w.draw(c).clear(c);
            let still = super::smoke::task_fraction(w, color).unwrap();
            assert!(still >= fraction);
            w.draw(c).clear(c);
            assert_eq!(super::smoke::task_fraction(w, color), Some(still));
            capture(w, self.root.join(format!("{name}-reduced-motion.png")));
            c.set_reduce_motion(false);
            w.refresh();
        }
    }
    fn snapshot(&self, name: &str, w: &mut Window, c: &mut App) {
        w.draw(c).clear(c);
        w.render_to_image()
            .unwrap()
            .save(self.root.join(format!("{name}.png")))
            .unwrap();
    }
}

// The terminal uses the same two insets in all sidebar modes. Measure columns
// with the active font, rather than relying on a particular installed font.
fn check_panel_grid(t: &Session) {
    let term = &t.term;
    let minimap = if term.markers.len() > 2 && !term.alt() {
        26.
    } else {
        0.
    };
    let width = 960. - 360. - 2. * 20. - minimap;
    assert_eq!(term.rect.size.width, px(width));
    assert_eq!(term.size().0, (width / term.cw).floor() as u32);
}

// Keep a real PTY live while the independent sampling channel is opened,
// refreshed, cancelled, and moved between the two authenticated sessions.
async fn check_performance(view: &Entity<Rusth>, cx: &mut AsyncWindowContext, trial: &Trial) {
    use super::smoke::{control, press};
    let (first, history, screen) = cx
        .update(|w, c| {
            let a = view.read(c);
            let before = (
                a.active,
                a.commands().to_vec(),
                a.current().unwrap().term.screen(),
            );
            let tabs = || ["文件", "命令", "性能"].map(control);
            let positions = tabs();
            // The test driver paints a hidden window. Simulate restoring it.
            view.update(c, |a, _| a.window_visible = true);
            press(w, c, "性能");
            assert_eq!(positions, tabs());
            assert!(view.read(c).monitor.is_some());
            before
        })
        .unwrap();
    let mut last = None;
    for stage in 0..5 {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let ready = cx
                .update(|w, c| {
                    w.draw(c).clear(c);
                    let a = view.read(c);
                    let t = a.current().unwrap();
                    assert_eq!(t.performance.error, None);
                    if t.performance.updated == last || t.performance.updated.is_none() {
                        return false;
                    }
                    last = t.performance.updated;
                    check_panel_grid(t);
                    assert_eq!(a.commands(), history);
                    if t.id == first {
                        assert_eq!(t.term.screen(), screen);
                    }
                    control("device-2"); // WSL always has a mounted root filesystem.
                    match stage {
                        0 => {
                            trial.snapshot("performance", w, c);
                            w.dispatch_keystroke(Keystroke::parse("right").unwrap(), c);
                        }
                        1 => {
                            assert_eq!(view.read(c).current().unwrap().performance.selected, 1);
                            press(w, c, "暂停采样");
                            assert!(view.read(c).monitor.is_none());
                            trial.snapshot("performance-paused", w, c);
                            press(w, c, "刷新性能数据");
                        }
                        2 => {
                            assert!(view.read(c).current().unwrap().performance.paused);
                            assert!(view.read(c).monitor.is_none());
                            press(w, c, "继续采样");
                        }
                        3 => {
                            press(w, c, "device-2");
                            assert_eq!(view.read(c).current().unwrap().performance.selected, 2);
                            trial.snapshot("performance-device", w, c);
                            w.dispatch_keystroke(Keystroke::parse("ctrl-tab").unwrap(), c);
                            assert_ne!(view.read(c).active, first);
                            assert!(view
                                .read(c)
                                .current()
                                .unwrap()
                                .performance
                                .updated
                                .is_none());
                            last = None;
                        }
                        _ => {
                            assert_eq!(view.read(c).current().unwrap().performance.selected, 0);
                            w.dispatch_keystroke(Keystroke::parse("ctrl-b").unwrap(), c);
                            assert!(view.read(c).monitor.is_none());
                            w.dispatch_keystroke(Keystroke::parse("ctrl-b").unwrap(), c);
                            w.dispatch_keystroke(Keystroke::parse("ctrl-shift-tab").unwrap(), c);
                            assert_eq!(view.read(c).current().unwrap().performance.selected, 2);
                            view.update(c, |a, _| {
                                a.window_visible = false;
                                a.poll_performance(false);
                                assert!(a.monitor.is_none());
                                a.window_visible = w.is_visible();
                            });
                            press(w, c, "文件");
                            assert!(view.read(c).monitor.is_none());
                        }
                    }
                    true
                })
                .unwrap();
            if ready {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "Performance stage {stage} timed out"
            );
        }
    }
}

// Exercise the sidebar using its actual hit targets at 960 x 640.
fn panel_mouse(step: usize, w: &mut Window, cx: &mut App) {
    use super::smoke::press;
    use MouseButton::{Left, Right};
    let (x, y, button) = match step {
        66 => return press(w, cx, "命令"),
        67 => (784., 140., Some(Right)), // First recent command
        68 => return press(w, cx, "置顶"),
        69 => (912., 140., None),       // Hover the pinned command
        70 => (774., 140., Some(Left)), // Insert
        72 => (912., 140., Some(Left)), // Send
        73 => (938., 140., Some(Left)), // More
        75 => return press(w, cx, "文件"),
        94 => return press(w, cx, "撤销"),
        99 => return press(w, cx, "重试传输"),
        102 => {
            press(w, cx, "更多远程文件操作");
            press(w, cx, "任务记录");
            return press(w, cx, "clear-tasks");
        }
        _ => return,
    };
    let position = point(px(x), px(y));
    w.simulate_mouse_move(position, cx);
    w.draw(cx).clear(cx);
    if let Some(button) = button {
        let _ = w.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        let _ = w.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    }
}

impl Rusth {
    pub(super) fn wsl_test(w: &Window, cx: &mut Context<Self>) {
        let Some(trial) = Trial::load() else { return };
        cx.spawn_in(w, async move |weak, cx| {
            let mut step = 0;
            let mut samples = Vec::new();
            let mut captures = Vec::new();
            let mut checked_performance = false;
            let mut overlay_drawn_at = None;
            let mut since = Instant::now();
            loop {
                if step == 76 && !checked_performance {
                    check_performance(&weak.upgrade().unwrap(), cx, &trial).await;
                    checked_performance = true;
                    since = Instant::now();
                }
                let sampling = trial.motion && matches!(step, 11 | 13);
                cx.background_executor()
                    .timer(Duration::from_millis(if sampling { 90 } else { 180 }))
                    .await;
                if step == 40 && trial.pi && since.elapsed() < Duration::from_millis(3600) {
                    continue;
                }
                let done = cx
                    .update(|w, c| {
                        if step == 34 || step >= 65 {
                            w.draw(c).clear(c);
                        }
                        let timeout = match step {
                            125 | 128 | 129 => 55,
                            40 => 30,
                            11 | 13 if sampling => 20,
                            _ => 10,
                        };
                        let timed_out = since.elapsed() > Duration::from_secs(timeout);
                        if timed_out {
                            trial.snapshot("failure", w, c);
                        }
                        let (advance, capture, key) = weak
                            .update(c, |app, c| {
                                if timed_out {
                                    let info = app.current().map(|s| {
                                        (&s.failed, &s.fs_error, &s.path, s.term.screen())
                                    });
                                    eprintln!(
                                        "Timeout step {step} {info:?}, {:?}, {}",
                                        app.toast, app.form_error
                                    );
                                    panic!("WSL timeout");
                                }
                                let result = app.check_wsl(step, &trial, w, c);
                                if result.0 {
                                    c.notify();
                                }
                                result
                            })
                            .unwrap();
                        if sampling {
                            let reduced = c.reduce_motion();
                            c.set_reduce_motion(false);
                            trial.check_motion(step, &mut samples, &mut captures, advance, w, c);
                            c.set_reduce_motion(reduced);
                        }
                        if let Some(name) = capture {
                            // Wait one tick after the hidden window starts the overlay fade.
                            if matches!(name, "properties" | "commands-menu" | "agent-access")
                                && overlay_drawn_at != Some(step)
                            {
                                w.draw(c).clear(c);
                                overlay_drawn_at = Some(step);
                                return false;
                            }
                            trial.snapshot(name, w, c);
                        }
                        if let Some(k) = key {
                            w.dispatch_keystroke(Keystroke::parse(k).unwrap(), c);
                        }
                        if advance {
                            eprintln!("WSL step {step} ok ({:?})", since.elapsed());
                            panel_mouse(step, w, c);
                            completion::mouse(step, w, c);
                            if step == 108 || step == 123 || step == completion::LAST {
                                fs::write(
                                    trial.root.join("PASSED"),
                                    format!(
                                        "WSL OpenSSH, pi={}, SHA256 {}\n",
                                        trial.pi, trial.hash
                                    ),
                                )
                                .unwrap();
                                weak.update(c, |a, _| a.sessions.clear()).unwrap();
                                w.remove_window();
                                c.quit();
                                return true;
                            }
                            step = match step {
                                1 if trial.agent => 117,
                                2 if trial.completion.is_some() => 200,
                                120 => 2,
                                3 if trial.agent => 125,
                                129 => 127,
                                126 => 130,
                                131 => 135,
                                135 => 128,
                                127 => 132,
                                134 => 115,
                                7 => 124,
                                124 => 8,
                                116 => 109,
                                114 => 121,
                                _ => step + 1,
                            };
                            since = Instant::now();
                        }
                        false
                    })
                    .unwrap();
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    fn check_wsl(
        &mut self,
        step: usize,
        run: &Trial,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> (bool, Option<&'static str>, Option<&'static str>) {
        macro_rules! wait {
            ($check:expr) => {
                if !$check {
                    return (false, None, None);
                }
            };
        }
        let id = self.active;
        let mut capture = None;
        let mut key = None;
        let t = self.current();
        let screen = t.map(|s| s.term.screen()).unwrap_or_default();
        let prompt = t.is_some_and(|s| s.term.ready()) && screen.trim_end().ends_with('$');
        let demo = format!("{}/demo", run.home);
        let idle =
            t.is_some_and(|s| s.job.is_none() && s.listing.is_none() && s.pending_cwd.is_none());
        let has = |name: &str| t.is_some_and(|s| s.files.iter().any(|e| e.name == name));
        match step {
            0 => {
                self.prefs.theme = 1;
                key = Some("ctrl-n")
            }
            1 => {
                wait!(matches!(self.modal, Some(Modal::Form(None))));
                self.key = true;
                for (i, v) in [
                    "WSL Ubuntu",
                    "127.0.0.1",
                    &run.port.to_string(),
                    &run.user,
                    "",
                    &run.key,
                ]
                .iter()
                .enumerate()
                {
                    self.fields[i].update(c, |f, c| f.set(v, c));
                }
                self.save = false;
                if !run.agent && run.completion.as_deref() != Some("detect") {
                    self.shell_integration = ShellIntegration::Auto;
                }
                self.confirm(!run.agent, w, c);
            }
            117 => {
                wait!(self.modal.is_none() && !self.connections.is_empty());
                assert!(self.mcp.is_none());
                self.toggle_mcp(c);
                assert!(self.mcp.is_some());
                fs::write(run.root.join("mcp-ready"), "ready").unwrap();
            }
            118 => {
                wait!(matches!(self.modal, Some(Modal::Access(_))));
                assert!(self.sessions.is_empty());
                self.cancel_modal(w, c);
            }
            119 => {
                wait!(matches!(self.modal, Some(Modal::Access(_))));
                assert!(self.sessions.is_empty());
                self.toast = None;
                capture = Some("agent-access");
                key = Some("enter");
            }
            120 => {
                assert!(matches!(self.modal, Some(Modal::Access(_))));
                self.confirm(false, w, c);
            }
            2 => {
                let Some(Modal::Host(_, h, false)) = &self.modal else {
                    return (false, None, None);
                };
                assert_eq!(h.host, "127.0.0.1");
                assert_eq!(h.port, run.port);
                assert_eq!(h.fingerprint.trim_end_matches('='), run.fingerprint);
                self.confirm(false, w, c);
            }
            3 if run.agent => {
                wait!(t.is_some_and(|s| s.agent.is_some()));
                assert_eq!(self.sessions.len(), 2);
                assert!(self.sessions[0].open_agent_on_connect.is_none());
                assert_eq!(
                    t.unwrap().agent.as_ref().unwrap().parent,
                    self.sessions[0].id
                );
                let mut backup = self.connections[0].clone();
                backup.id = uuid::Uuid::new_v4().to_string();
                backup.name = "WSL Backup".into();
                self.connections.push(backup);
                let mut settings = self.prefs.mcp.clone();
                settings.full_access_hosts = self
                    .connections
                    .iter()
                    .map(prefs::TrustedHost::from)
                    .collect();
                self.save_mcp_settings(settings, w, c);
                assert_eq!(
                    Prefs::load(&run.root).unwrap().mcp.full_access_hosts.len(),
                    2
                );
                fs::write(run.root.join("automation-ready"), "").unwrap();
            }
            128 => {
                wait!(run.root.join("check-folder").exists());
                let Some(Modal::FileAccess(approval)) = &self.modal else {
                    return (false, None, None);
                };
                wait!(approval
                    .folder
                    .as_ref()
                    .is_some_and(|f| f.path == run.root.join("task") && !f.download));
                self.checked = true;
                key = Some("enter");
                capture = Some("agent-file-approval");
            }
            129 => {
                assert!(matches!(self.modal, Some(Modal::FileAccess(_))));
                self.confirm(false, w, c);
                assert_eq!(
                    self.current()
                        .unwrap()
                        .agent
                        .as_ref()
                        .unwrap()
                        .folders
                        .len(),
                    1
                );
            }
            125 => {
                wait!(run.root.join("automated").exists());
                assert!(self
                    .sessions
                    .iter()
                    .all(|s| s.agent.as_ref().is_none_or(|a| !a.locked())));
                let other = self.connections.pop().unwrap();
                let ids: Vec<_> = self
                    .sessions
                    .iter()
                    .rev()
                    .filter(|t| t.c.id == other.id)
                    .map(|t| t.id)
                    .collect();
                for id in ids {
                    self.close(id, w, c);
                }
                self.refresh_mcp_hosts();
                assert!(self.prefs.mcp.allows(&self.connections[0]));
                self.open_host_agent(self.connections[0].clone(), w, c);
            }
            126 => {
                wait!(t.is_some_and(|s| s
                    .agent
                    .as_ref()
                    .is_some_and(|a| a.control == Control::Waiting && a.output.ready)));
                let root = run.root.clone();
                self.state.runtime.spawn(async move {
                    let result = verify_resume(root.clone()).await;
                    fs::write(root.join("resume-result"), format!("{result:?}")).unwrap();
                });
            }
            130 => {
                let Ok(result) = fs::read_to_string(run.root.join("resume-result")) else {
                    return (false, None, None);
                };
                assert_eq!(result, "Ok(())");
                assert!(t.unwrap().agent.as_ref().unwrap().control == Control::Manual);
                self.save_mcp_settings(Default::default(), w, c);
                self.close(id, w, c);
                self.open_host_agent(self.connections[0].clone(), w, c);
            }
            131 => {
                wait!(t.is_some_and(|s| s
                    .agent
                    .as_ref()
                    .is_some_and(|a| a.control == Control::Waiting)));
                fs::write(run.root.join("manual-ready"), "").unwrap();
            }
            135 => {
                let a = t.unwrap().agent.as_ref().unwrap();
                wait!(
                    a.control == Control::Pending
                        && a.output.ready
                        && fs::read_to_string(run.root.join("manual-pair"))
                            .is_ok_and(|pair| pair == a.pairing)
                );
                self.change_control(id, Control::Active, c);
            }
            127 => {
                wait!(run.root.join("manual-done").exists());
                assert!(t.unwrap().agent.as_ref().unwrap().control == Control::Manual);
                self.close(id, w, c);
                self.open_host_agent(self.connections[0].clone(), w, c);
            }
            132 => {
                wait!(t.is_some_and(|s| s
                    .agent
                    .as_ref()
                    .is_some_and(|a| a.control == Control::Waiting && a.output.ready)));
                fs::write(run.root.join("overwrite-ready"), "").unwrap();
            }
            133 => {
                let a = t.unwrap().agent.as_ref().unwrap();
                wait!(
                    a.control == Control::Pending
                        && fs::read_to_string(run.root.join("overwrite-pair"))
                            .is_ok_and(|pair| pair == a.pairing)
                );
                self.change_control(id, Control::Active, c);
            }
            134 => {
                wait!(run.root.join("overwrite-done").exists());
                assert!(t.unwrap().agent.as_ref().unwrap().control == Control::Manual);
                self.close(id, w, c);
                self.select(self.sessions[1].id, w, c);
            }
            3 => {
                wait!(prompt && idle && has("demo") && t.unwrap().path == run.home);
                self.send("cd demo\r");
            }
            4 => {
                wait!(prompt && idle && has("欢迎.txt") && t.unwrap().path == demo);
                self.send("python3 hello.py\r");
            }
            5 => {
                wait!(prompt && screen.contains("Hello, Rusth!"));
                self.send("sleep 0.25 && printf '\\033[38;2;62;210;164m原生终端 · Ubuntu / WSL 2\\033[0m\\n'\r");
            }
            6 => {
                wait!(prompt && screen.lines().any(|s| s.starts_with("原生终端")));
                self.send("ls -lah --color=always\r");
            }
            7 => {
                wait!(prompt && screen.contains("欢迎.txt"));
                assert_eq!(t.unwrap().term.markers.len(), 4);
                for block in &t.unwrap().term.markers {
                    assert_eq!(block.status, Some(0));
                    assert!(block.duration.is_some());
                }
                self.toast = None;
                capture = Some("bash");
                self.send("cd /nonexistent\r");
            }
            124 => {
                wait!(prompt && t.unwrap().term.markers.len() == 5);
                let last = t.unwrap().term.markers.last().unwrap();
                assert_eq!(last.status, Some(1));
                assert!(last.duration.is_some());
                capture = Some("command-results");
                self.send("\r\r");
            }
            8 => {
                let lines = screen.trim_end();
                wait!(
                    prompt
                        && lines
                            .lines()
                            .rev()
                            .take_while(|s| s.trim_end().ends_with('$'))
                            .count()
                            == 3
                );
                let term = &t.unwrap().term;
                assert_eq!(term.markers.len(), 5);
                let current = lines.lines().count() as i32 - 1;
                assert!(term.dividers().ends_with(&[current - 2, current]));
                capture = Some("empty-enter");
                self.send("cd '中文 目录'\r");
            }
            9 => {
                wait!(prompt && idle && t.unwrap().path == format!("{demo}/中文 目录"));
                self.send("cd -\r");
            }
            10 => {
                wait!(prompt && idle && t.unwrap().path == demo);
                self.upload(vec![run.root.join("数据 sample.bin")], w, c);
            }
            11 => {
                wait!(idle && has("数据 sample.bin"));
                self.send("sha256sum '数据 sample.bin'\r");
            }
            12 => {
                wait!(prompt && screen.contains(&run.hash));
                self.job(
                    id,
                    Job::Download(vec![DownloadItem {
                        remote_path: format!("{demo}/数据 sample.bin"),
                        local_path: run.root.join("return.bin").to_string_lossy().into_owned(),
                        overwrite: false,
                    }]),
                );
            }
            13 => {
                wait!(idle && run.root.join("return.bin").exists());
                assert_eq!(
                    fs::read(run.root.join("return.bin")).unwrap(),
                    fs::read(run.root.join("数据 sample.bin")).unwrap()
                );
                self.job(
                    id,
                    Job::Rename(
                        format!("{demo}/数据 sample.bin"),
                        format!("{demo}/校验.bin"),
                    ),
                );
            }
            14 => {
                wait!(idle && has("校验.bin"));
                let e = t
                    .unwrap()
                    .files
                    .iter()
                    .find(|e| e.name == "校验.bin")
                    .unwrap()
                    .clone();
                self.inspect(id, e, false);
            }
            15 => {
                wait!(matches!(
                    self.modal,
                    Some(Modal::Properties(_, _, _, Some(_)))
                ));
                capture = Some("properties");
            }
            16 => {
                self.fields[0].update(c, |f, c| f.set("600", c));
                self.confirm(false, w, c);
            }
            17 => {
                wait!(idle);
                w.focus(&self.focus, c);
                self.send("stat -c 'mode=%a size=%s' 校验.bin\r");
            }
            18 => {
                wait!(prompt && screen.contains("mode=600 size=2097173"));
                self.send("vim -Nu NONE -n note.txt\r");
            }
            19 => {
                wait!(t.unwrap().term.alt() && screen.contains("note.txt"));
                self.send("iRusth GPUI / Vim 9.1");
            }
            20 => {
                wait!(screen.contains("Rusth GPUI / Vim"));
                key = Some("enter");
            }
            21 => self.send("中文输入与宽字符测试"),
            22 => {
                wait!(screen.contains("中文输入与宽字符测试"));
                self.toast = None;
                capture = Some("vim");
                key = Some("escape");
            }
            23 => self.send(":wq\r"),
            24 => {
                wait!(prompt);
                self.send("wc -l note.txt\r");
                self.refresh_files(id);
            }
            25 => {
                wait!(prompt && screen.contains("2 note.txt") && has("note.txt"));
                self.send("tmux -f /dev/null new -s rusth\r");
            }
            26 => {
                wait!(t.unwrap().term.alt() && screen.contains("[rusth]"));
                self.send("echo TMUX-$((7 * 6))\r");
            }
            27 => {
                wait!(screen.contains("TMUX-42"));
                key = Some("ctrl-b");
            }
            28 => {
                assert!(self.prefs.sidebar);
                self.send("%");
            }
            29 => {
                wait!(screen.contains('│'));
                capture = Some("tmux");
                self.send("exit\r");
            }
            30 => {
                wait!(t.unwrap().term.alt() && !screen.contains('│'));
                self.send("exit\r");
            }
            31 => {
                wait!(prompt);
                self.send("htop -u \"$USER\"\r");
            }
            32 => {
                wait!(t.unwrap().term.alt() && screen.contains("F10"));
                capture = Some("htop");
                self.send("q");
            }
            33 => {
                wait!(prompt);
                w.resize(size(px(960.), px(640.)));
            }
            34 => {
                let (width, height) = t.unwrap().term.size();
                wait!(w.viewport_size().width <= px(960.) && width < 100 && height < 40);
                self.send("stty size\r");
            }
            35 => {
                let (cols, rows) = t.unwrap().term.size();
                wait!(
                    prompt
                        && screen
                            .lines()
                            .any(|line| line.trim() == format!("{rows} {cols}"))
                );
                eprintln!("WSL stty verified {rows} rows x {cols} columns");
                capture = Some("compact");
            }
            36 => {
                self.send("read -rs -p 'Password: ' p; echo; unset p\r");
            }
            37 => {
                wait!(screen.trim_end().ends_with("Password:"));
                self.send("dummy-never-record\r");
            }
            38 => {
                wait!(prompt);
                assert!(!screen.contains("dummy-never-record"));
                self.send("seq 1 6500\r");
            }
            39 => {
                wait!(prompt && screen.contains("6500"));
                assert_eq!(t.unwrap().term.scrollback_len(), 5000);
                if run.pi {
                    self.send("pi\r");
                }
            }
            40 if run.pi => {
                if screen.contains("escape to return") || screen.contains("enter to sign up") {
                    return (false, None, Some("escape"));
                }
                wait!(
                    (screen.contains("/login")
                        || screen.contains("/model")
                        || screen.contains("esc to")
                        || screen.contains("───"))
                        && t.unwrap()
                            .term
                            .key(&Keystroke::parse("shift-enter").unwrap())
                            .as_deref()
                            == Some("\x1b[13;2u")
                );
                self.send("first-line");
            }
            41 if run.pi => {
                if screen.contains("escape to return") {
                    return (false, None, Some("escape"));
                }
                wait!(screen.contains("first-line"));
                key = Some("shift-enter");
            }
            42 if run.pi => self.send("second-line"),
            43 if run.pi => {
                wait!(
                    screen.lines().any(|l| l.trim() == "first-line")
                        && screen.lines().any(|l| l.trim() == "second-line")
                );
                capture = Some("pi");
                key = Some("ctrl-c");
            }
            44 | 45 if run.pi && !prompt => key = Some("ctrl-c"),
            40..=45 => (),
            46 => {
                wait!(prompt);
                self.send("exit\r");
            }
            47 => {
                wait!(t.unwrap().failed.is_some());
                capture = Some("offline");
            }
            48 => {
                if !t.unwrap().reconnecting && t.unwrap().failed.is_some() {
                    self.start(
                        t.unwrap().c.clone(),
                        None,
                        Some(LoginTarget::Replace(id)),
                        None,
                        w,
                        c,
                    );
                    return (false, None, None);
                }
                wait!(prompt && idle && has("demo"));
                self.send("echo RECONNECTED-$((5+5))\r");
            }
            49 => {
                wait!(prompt && screen.contains("RECONNECTED-10"));
                self.toast = None;
                capture = Some("reconnect");
            }
            50 => self.send("cd demo\r"),
            51 => {
                wait!(prompt && idle && t.unwrap().path == demo);
                self.job(
                    id,
                    Job::Download(vec![DownloadItem {
                        remote_path: format!("{demo}/note.txt"),
                        local_path: run.root.join("vim-note.txt").to_string_lossy().into_owned(),
                        overwrite: false,
                    }]),
                );
            }
            52 => {
                wait!(idle && run.root.join("vim-note.txt").is_file());
                assert_eq!(
                    fs::read_to_string(run.root.join("vim-note.txt")).unwrap(),
                    "Rusth GPUI / Vim 9.1\n中文输入与宽字符测试\n"
                );
                self.send("cd missing-for-test\r");
            }
            53 => {
                wait!(prompt && idle && screen.contains("No such file or directory"));
                assert_eq!(
                    t.unwrap().cwd,
                    demo,
                    "failed cd must keep the last valid shell path"
                );
                self.send("cd ..\r");
            }
            54 => {
                wait!(prompt && idle && has("demo"));
                assert_eq!(t.unwrap().cwd, run.home);
                self.send("cd demo && printf '\\033]7;file://wsl%s\\007' \"$PWD\"\r");
            }
            55 => {
                wait!(prompt && idle && t.unwrap().path == demo);
                let file = t
                    .unwrap()
                    .files
                    .iter()
                    .find(|e| e.name == "校验.bin")
                    .unwrap()
                    .clone();
                self.prefs.undo = 1;
                self.inspect(id, file, true);
            }
            56 => {
                wait!(matches!(
                    self.modal,
                    Some(Modal::Confirm(_, Job::Delete(_, 1), _))
                ));
                self.confirm(false, w, c);
                assert!(self.current().unwrap().pending.is_some());
                self.prefs.sidebar_view = SidebarView::Commands;
                capture = Some("commands-undo");
            }
            57 => {
                wait!(idle && !has("校验.bin"));
                self.prefs.sidebar_view = SidebarView::Files;
                self.send("test ! -e 校验.bin && echo REMOVED-$((2+2))\r");
            }
            58 => {
                wait!(prompt && screen.contains("REMOVED-4"));
                self.start(t.unwrap().c.clone(), None, None, None, w, c);
            }
            59 => {
                wait!(prompt && self.sessions.len() == 2 && idle && has("demo"));
                self.send("printf 'SESSION-%d\\n' 2\r");
            }
            60 => {
                wait!(prompt && screen.lines().any(|s| s == "SESSION-2"));
                self.select(self.sessions[0].id, w, c);
                self.send("seq 1 50000\r");
            }
            61 => {
                wait!(prompt && screen.lines().any(|s| s == "50000"));
                assert_eq!(t.unwrap().term.scrollback_len(), 5000);
                assert_eq!(t.unwrap().path, demo);
                assert!(self.sessions[1].term.screen().contains("SESSION-2"));
                self.terminal().unwrap().scroll(120);
            }
            62 => {
                assert!(t.unwrap().term.scrolled());
                key = Some("ctrl-end");
            }
            63 => {
                wait!(!t.unwrap().term.scrolled());
                assert!(self.sessions.iter().all(|s| s.term.online));
                self.toast = None;
                capture = Some("sessions");
            }
            64 => {
                let history = self.commands();
                for item in [
                    "cd demo",
                    "python3 hello.py",
                    "vim -Nu NONE -n note.txt",
                    "tmux -f /dev/null new -s rusth",
                    "seq 1 6500",
                ] {
                    assert!(history.iter().any(|v| v.command == item), "missing {item}");
                }
                assert!(!history.iter().any(|v| [
                    "first-line",
                    "second-line",
                    "dummy-never-record",
                    ":wq",
                    "TMUX-"
                ]
                .iter()
                .any(|bad| v.command.contains(bad))));
                // One entry per line keeps the filename intact at the compact window size.
                self.send("clear; ls -1A --color=always\r");
            }
            65 => {
                wait!(prompt && screen.contains("note.txt"));
                self.send("echo $((++count))\r");
            }
            66 => {
                wait!(
                    prompt
                        && screen.lines().any(|line| line == "1")
                        && self.commands()[0].command == "echo $((++count))"
                );
            }
            67 => {
                wait!(self.prefs.sidebar_view == SidebarView::Commands);
                check_panel_grid(t.unwrap());
                assert_eq!(self.prefs.sidebar_width(), 360.);
                eprintln!("Command panel: {} cols", t.unwrap().term.size().0);
            }
            68 => {
                wait!(
                    matches!(&self.popup, Some((Popup::Command(cmd), _)) if cmd == "echo $((++count))")
                );
                assert!(prompt);
            }
            69 => {
                wait!(self.popup.is_none() && self.commands()[0].favorite);
            }
            70 => capture = Some("commands"),
            71 => {
                wait!(!prompt && screen.trim_end().ends_with("$ echo $((++count))"));
                assert!(self.focus.is_focused(w));
                self.send("\x15");
            }
            72 => {
                wait!(prompt);
                assert!(!screen.lines().any(|line| line == "2"));
            }
            73 => {
                wait!(prompt && screen.lines().any(|line| line == "2"));
                assert!(!screen.lines().any(|line| line == "3"));
                assert!(self.commands()[0].favorite);
            }
            74 => {
                wait!(
                    matches!(&self.popup, Some((Popup::Command(cmd), _)) if cmd == "echo $((++count))")
                );
                capture = Some("commands-menu");
                key = Some("escape");
            }
            75 => wait!(self.popup.is_none()),
            76 => {
                wait!(self.prefs.sidebar_view == SidebarView::Files);
                check_panel_grid(t.unwrap());
                assert_eq!(self.prefs.sidebar_width(), 360.);
                let t = self.tab(id).unwrap();
                t.selection
                    .single(t.files.iter().position(|e| e.name == "note.txt").unwrap());
                self.refresh_files(id);
            }
            77 => {
                wait!(idle);
                let t = t.unwrap();
                assert_eq!(t.files[t.selection.cursor.unwrap()].name, "note.txt");
                self.toggle_filter(w, c);
                self.filter.update(c, |f, c| f.set("no-match-test", c));
                w.focus(&self.file_focus, c);
            }
            78 => {
                assert!(self.file_focus.is_focused(w));
                capture = Some("filter-empty");
                key = Some("f2");
            }
            79 => {
                assert!(self.modal.is_none(), "F2 targeted a hidden file");
                self.filter.update(c, |f, c| f.set("HELLO", c));
                w.focus(&self.filter.read(c).focus_handle.clone(), c);
            }
            80 => key = Some("down"),
            81 => {
                assert!(self.file_focus.is_focused(w));
                let t = t.unwrap();
                assert_eq!(t.files[t.selection.cursor.unwrap()].name, "hello.py");
                key = Some("f2");
            }
            82 => {
                assert!(
                    matches!(&self.modal, Some(Modal::Name(_, Some(path))) if path.ends_with("/hello.py"))
                );
                self.cancel_modal(w, c);
                self.toggle_filter(w, c);
            }
            83 => {
                wait!(idle && prompt && t.unwrap().path == demo);
                self.browse(id, format!("{demo}/中文 目录"));
            }
            84 => {
                wait!(idle && t.unwrap().path.ends_with("/中文 目录"));
                self.send("printf new > batch-cache.txt\r");
            }
            85 => {
                wait!(prompt && screen.contains("batch-cache.txt"));
                w.focus(&self.file_focus, c);
                self.history(id, Navigate::Back);
                let tab = self.current().unwrap();
                assert_eq!(tab.path, demo);
                assert!(tab.listing.as_ref().unwrap().cached);
                assert!(!tab.files.iter().any(|e| e.name == "batch-cache.txt"));
                capture = Some("cached");
            }
            86 => {
                wait!(idle && has("batch-cache.txt"));
                key = Some("alt-right");
            }
            87 => {
                wait!(idle && t.unwrap().path.ends_with("/中文 目录"));
                self.follow_terminal();
                assert_eq!(self.current().unwrap().path, demo);
            }
            88 => {
                wait!(idle && t.unwrap().at_terminal_directory());
                self.browse(id, format!("{demo}/does-not-exist"));
                let tab = self.current().unwrap();
                let seq = tab.seq;
                let flag = tab.listing.as_ref().unwrap().cancel.clone();
                self.cancel_listing(id);
                assert!(flag.load(Ordering::Acquire));
                self.receive(Msg::List(id, seq, Ok(("/stale".into(), vec![]))), w, c);
                assert_eq!(self.current().unwrap().path, demo);
                self.refresh_files(id);
                key = Some("escape");
            }
            89 => {
                assert!(idle && t.unwrap().fs_error.is_none());
                fs::write(run.root.join("batch-test.txt"), b"local").unwrap();
                self.upload(vec![run.root.join("batch-test.txt")], w, c);
            }
            90 => {
                wait!(idle && has("batch-test.txt"));
                self.toggle_filter(w, c);
                self.filter.update(c, |f, c| f.set("batch-", c));
                w.focus(&self.file_focus, c);
                key = Some("ctrl-a");
            }
            91 => {
                assert_eq!(t.unwrap().selection.indices.len(), 2);
                self.refresh_files(id);
                capture = Some("multi-select");
            }
            92 => {
                wait!(idle);
                let tab = t.unwrap();
                let items: Vec<_> = tab
                    .selection
                    .indices
                    .iter()
                    .map(|&i| {
                        let e = &tab.files[i];
                        assert!(e.name.starts_with("batch-"));
                        DownloadItem {
                            remote_path: e.path.clone(),
                            local_path: run
                                .root
                                .join(format!("return-{}", e.name))
                                .to_string_lossy()
                                .into_owned(),
                            overwrite: false,
                        }
                    })
                    .collect();
                assert_eq!(items.len(), 2);
                self.receive(Msg::Transfer(id, Job::Download(items)), w, c);
            }
            93 => {
                wait!(idle);
                assert_eq!(
                    fs::read(run.root.join("return-batch-cache.txt")).unwrap(),
                    b"new"
                );
                assert_eq!(
                    fs::read(run.root.join("return-batch-test.txt")).unwrap(),
                    b"local"
                );
                self.prefs.undo = 5;
                key = Some("delete");
            }
            94 => {
                wait!(
                    matches!(&self.modal,Some(Modal::Confirm(_,Job::Delete(paths,2),_)) if paths.len() == 2)
                );
                self.confirm(false, w, c);
                assert!(self
                    .current()
                    .unwrap()
                    .locked(&format!("{demo}/batch-test.txt")));
                assert!(self
                    .current()
                    .unwrap()
                    .locked(&format!("{demo}/batch-cache.txt")));
                capture = Some("batch-undo");
            }
            95 => {
                wait!(t.unwrap().pending.is_none());
                self.prefs.undo = 0;
                self.delete_selected(w, c);
            }
            96 => {
                wait!(
                    matches!(&self.modal,Some(Modal::Confirm(_,Job::Delete(paths,2),_)) if paths.len()==2)
                );
                self.confirm(false, w, c);
            }
            97 => {
                wait!(idle && !has("batch-test.txt") && !has("batch-cache.txt"));
                assert!(
                    has("hello.py") && has("欢迎.txt") && t.unwrap().selection.indices.is_empty()
                );
                self.toggle_filter(w, c);
                self.job(
                    id,
                    Job::Download(vec![DownloadItem {
                        remote_path: format!("{demo}/batch-retry.txt"),
                        local_path: run.root.join("retry.txt").to_string_lossy().into_owned(),
                        overwrite: false,
                    }]),
                );
            }
            98 => {
                wait!(idle);
                let task = t.unwrap().tasks.front().unwrap();
                assert!(task.result.is_err() && task.retry.is_some());
                self.send("printf retry > batch-retry.txt\r");
            }
            99 => {
                wait!(prompt && screen.contains("batch-retry.txt"));
                assert!(t.unwrap().transfer_failure().is_some());
                capture = Some("transfer-failed");
                fs::write(run.root.join("retry.txt"), b"previous").unwrap();
            }
            100 => {
                assert!(matches!(
                    self.modal,
                    Some(Modal::Confirm(_, Job::Download(_), _))
                ));
                assert_eq!(fs::read(run.root.join("retry.txt")).unwrap(), b"previous");
                self.confirm(false, w, c);
            }
            101 => {
                wait!(idle);
                assert_eq!(fs::read(run.root.join("retry.txt")).unwrap(), b"retry");
                assert!(matches!(
                    t.unwrap().tasks[0].result,
                    Ok(Completion::Finished(_))
                ));
                self.job(
                    id,
                    Job::Download(vec![DownloadItem {
                        remote_path: format!("{demo}/batch-retry.txt"),
                        local_path: run.root.join("cancel.txt").to_string_lossy().into_owned(),
                        overwrite: false,
                    }]),
                );
                self.current()
                    .unwrap()
                    .job
                    .as_ref()
                    .unwrap()
                    .cancel
                    .store(true, Ordering::Release);
            }
            102 => {
                wait!(idle);
                assert!(matches!(
                    t.unwrap().tasks[0].result,
                    Ok(Completion::Cancelled(_))
                ));
                assert!(!run.root.join("cancel.txt").exists());
                capture = Some("task-results");
            }
            103 => {
                assert!(t.unwrap().tasks.is_empty());
                self.send("test ! -e batch-test.txt && test ! -e batch-cache.txt && echo BATCH-$((1+2))\r");
            }
            104 => {
                wait!(prompt && screen.lines().any(|line| line == "BATCH-3"));
                self.refresh_files(id);
            }
            105 => {
                wait!(idle && has("batch-retry.txt"));
                assert!(t.unwrap().at_terminal_directory());
                self.send("chmod 640 batch-retry.txt && echo MODE-$((3+3))\r");
            }
            106 => {
                wait!(prompt && screen.lines().any(|line| line == "MODE-6"));
                let local = run.root.join("batch-retry.txt");
                fs::write(&local, b"updated").unwrap();
                self.upload(vec![local], w, c);
                assert!(matches!(
                    self.modal,
                    Some(Modal::Confirm(_, Job::Upload(_), _))
                ));
                self.confirm(false, w, c);
            }
            107 => {
                wait!(idle);
                assert!(matches!(
                    t.unwrap().tasks[0].result,
                    Ok(Completion::Finished(_))
                ));
                self.send("stat -c '%a %s' batch-retry.txt; cat batch-retry.txt; echo\r");
            }
            108 => {
                wait!(
                    prompt
                        && screen.lines().any(|line| line == "640 7")
                        && screen.lines().any(|line| line == "updated")
                );
                assert!(!t
                    .unwrap()
                    .files
                    .iter()
                    .any(|file| file.name.starts_with(".rusth-upload-")));
            }
            121 => {
                let Some(Modal::Access(ref mut access)) = self.modal else {
                    return (false, None, None);
                };
                assert_eq!(access.reusable, Some(self.sessions[0].id));
                access.independent = false;
                access.switch = false;
                access.duration = 1;
                self.confirm(false, w, c);
                assert_eq!(self.active, id);
                assert_eq!(self.sessions.len(), 3);
                assert!(self.sessions[0]
                    .agent
                    .as_ref()
                    .unwrap()
                    .grant
                    .unwrap()
                    .expires
                    .is_some());
            }
            122 => {
                wait!(run.root.join("reused").exists());
                assert!(self.sessions[0].term.screen().contains("REUSED-OK"));
                assert!(self.sessions[0].history_scope().is_none());
                assert!(self.sessions[0].term.prediction.suffix().is_none());
                self.toggle_mcp(c);
                assert!(self.mcp.is_none() && !self.sessions[0].term.read_only);
                assert!(!Prefs::load(&run.root).unwrap().mcp_enabled);
            }
            123 => {
                wait!(run.root.join("disabled").exists() && self.sessions[0].agent.is_none());
                assert!(self.sessions[0].term.online);
                assert!(self.sessions[0].history_scope().is_some());
            }
            115 => {
                wait!(t.unwrap().agent.as_ref().unwrap().control == Control::Manual);
                self.open_host_agent(self.connections[0].clone(), w, c);
                assert_eq!(self.sessions.len(), 3);
            }
            116 => {
                let agent = t.unwrap().agent.as_ref().unwrap();
                wait!(agent.output.ready && agent.control == Control::Waiting);
                self.toast = None;
                capture = Some("agent-waiting");
            }
            109 => {
                assert!(self.modal.is_none());
                let a = t.unwrap().agent.as_ref().unwrap();
                wait!(
                    a.control == Control::Pending
                        && a.output.ready
                        && fs::read_to_string(run.root.join("pair")).is_ok_and(|s| s == a.pairing)
                );
                capture = Some("agent-request");
            }
            110 => self.change_control(id, Control::Active, c),
            111 => {
                wait!(
                    screen.contains("Rusth GPUI")
                        && t.unwrap().agent.as_ref().unwrap().output.running
                );
                assert!(!self.sessions[0].term.screen().contains("Rusth GPUI"));
                capture = Some("agent-running");
            }
            112 => {
                wait!(run.root.join("pause").exists());
                self.change_control(id, Control::Paused, c);
            }
            113 => {
                wait!(run.root.join("take").exists());
                self.change_control(id, Control::Manual, c);
                self.send("echo MANUAL-$((5+4))\r");
            }
            114 => {
                wait!(screen.lines().any(|l| l == "MANUAL-9") && run.root.join("revoked").exists());
                assert!(self.commands().is_empty());
                assert!(!t.unwrap().term.prediction.panel_open());
                assert!(self
                    .prefs
                    .host_history
                    .values()
                    .flatten()
                    .all(|e| !e.command.contains("hello.py") && !e.command.contains("sleep 20")));
                capture = Some("agent-manual");
            }
            200.. => return self.check_completion(step, run, w, c),
            _ => unreachable!(),
        }
        (true, capture, key)
    }
}
