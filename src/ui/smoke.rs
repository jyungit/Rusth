//! Optional Windows integration test. Always run with an empty, isolated profile.
use super::*;

fn click(w: &mut Window, cx: &mut App, x: f32, y: f32, button: MouseButton, click_count: usize) {
    click_modified(
        w,
        cx,
        point(px(x), px(y)),
        button,
        click_count,
        Modifiers::default(),
    );
}

fn click_modified(
    w: &mut Window,
    cx: &mut App,
    position: Point<Pixels>,
    button: MouseButton,
    click_count: usize,
    modifiers: Modifiers,
) {
    w.simulate_mouse_move(position, cx);
    w.draw(cx).clear(cx);
    w.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            button,
            click_count,
            modifiers,
            ..Default::default()
        }),
        cx,
    );
    w.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            click_count,
            modifiers,
        }),
        cx,
    );
}

fn check_fuzzy_access(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    use crate::{agent::Event, agent_ipc::Request};
    let client = uuid::Uuid::new_v4();
    view.update(c, |a, c| {
        let mut other = a.connections[0].clone();
        other.id = uuid::Uuid::new_v4().to_string();
        other.host = "192.0.2.140".into();
        other.port = 22;
        other.name = "Ubuntu 备用".into();
        a.connections[0].name.push_str(" 140");
        a.connections.push(other);
        let request = Request::Access {
            source: "Codex".into(),
            connection: "140".into(),
            purpose: "测试连接并查看主机名".into(),
        };
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        a.agent_event(
            a.mcp.as_ref().unwrap().id,
            client,
            Event::Request(request, tx),
            w,
            c,
        );
        let reply = rx.try_recv().unwrap();
        assert_eq!(reply["state"], "pending_approval");
        assert_eq!(reply.as_object().unwrap().len(), 2);
        assert!(reply["pairing_id"].is_string());
        a.confirm(false, w, c);
        assert!(matches!(&a.modal, Some(Modal::Access(access)) if access.host().is_none()));
        assert_eq!(a.sessions.len(), 1);
    });
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("agent-matches.png"))
        .unwrap();
    let center = w.viewport_size().map(f32::from) * 0.5;
    click(
        w,
        c,
        center.width,
        center.height + 104.,
        MouseButton::Left,
        1,
    );
    assert!(matches!(&view.read(c).modal, Some(Modal::Access(access))
        if access.host().unwrap().host == "192.0.2.140" && access.reusable.is_none()));
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("agent-selected.png"))
        .unwrap();
    click(
        w,
        c,
        center.width + 180.,
        center.height - 28.,
        MouseButton::Left,
        1,
    );
    assert!(matches!(&view.read(c).modal, Some(Modal::Access(access)) if access.host().is_none()));
    click(
        w,
        c,
        center.width,
        center.height + 52.,
        MouseButton::Left,
        1,
    );
    view.update(c, |a, c| {
        assert!(matches!(&a.modal, Some(Modal::Access(access))
            if access.host().unwrap().id == a.connections[0].id && access.reusable == Some(a.sessions[0].id)));
        // The same request must not authorize a changed connection.
        let other = a.connections.pop().unwrap();
        let saved = a.connections[0].clone();
        a.connections[0].host = other.host;
        a.confirm(false, w, c);
        assert!(a.modal.is_none());
        assert_eq!(a.sessions.len(), 1);
        a.connections[0] = saved;
        a.toast = None;
        a.connections[0].name = a.sessions[0].c.name.clone();
    });
}

fn check_host_agent(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let width = f32::from(w.viewport_size().width);
    let right = width / 2. + (width - 60.).min(1180.) / 2.;
    click(w, c, right - 348., 90., MouseButton::Left, 1);
    assert!(matches!(view.read(c).popup, Some((Popup::Mcp, _))));
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("mcp-menu.png"))
        .unwrap();
    click(w, c, right - 641., 273., MouseButton::Left, 1);
    assert!(view.read(c).prefs.mcp_enabled);
    assert!(Prefs::load(root).unwrap().mcp_enabled);
    click(w, c, right - 388., 273., MouseButton::Left, 1);
    assert!(matches!(
        view.read(c).modal,
        Some(Modal::AgentGuide {
            bridge: Some(_),
            ..
        })
    ));
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    view.update(c, |app, c| app.show_mcp_settings(w, c));
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("mcp-permissions.png"))
        .unwrap();
    view.update(c, |app, c| {
        if let Some(Modal::McpSettings(settings)) = &mut app.modal {
            settings.mode = prefs::McpMode::Automation;
        }
        app.confirm(false, w, c);
        assert!(!app.form_error.is_empty());
        assert_eq!(app.prefs.mcp.mode, prefs::McpMode::Standard);
    });
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("mcp-automation.png"))
        .unwrap();
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    check_fuzzy_access(view, w, c, root);
    click(w, c, 226., 189., MouseButton::Right, 1);
    assert!(matches!(view.read(c).popup, Some((Popup::Card(_), _))));
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("host-menu.png"))
        .unwrap();
    click(w, c, 279., 249., MouseButton::Left, 1);
    view.update(c, |a, c| {
        let parent = a.sessions[0].id;
        assert_eq!(a.sessions.len(), 2);
        assert_eq!(a.current().unwrap().agent.as_ref().unwrap().parent, parent);
        let agent = a.active;
        let mut host = a.connections[0].clone();
        a.open_host_agent(host.clone(), w, c);
        assert_eq!(a.active, agent);
        assert_eq!(a.sessions.len(), 2);
        a.close(agent, w, c);
        a.select(0, w, c);

        // Editing the same saved connection must not reuse a different account.
        host.username.push_str("-other");
        a.open_host_agent(host, w, c);
        assert!(matches!(
            a.modal,
            Some(Modal::Password(_, Some(LoginTarget::Agent(_))))
        ));
        a.cancel_modal(w, c);
        assert_eq!(a.sessions.len(), 1);
        assert!(a.sessions[0].open_agent_on_connect.is_none());
    });
}

fn check_tab_hover(view: &Entity<Rusth>, w: &mut Window, c: &mut App) {
    // The first tab is hovered while the second retains its centered indicator.
    let tabs = &view.read(c).tab_scroll;
    let tab = tabs.bounds_for_item(0).unwrap() + tabs.offset();
    let active = tabs.bounds_for_item(1).unwrap() + tabs.offset();
    w.simulate_mouse_move(tab.center(), c);
    w.draw(c).clear(c);
    let image = w.render_to_image().unwrap();
    let scale = image.width() as f32 / f32::from(w.viewport_size().width);
    let pixel = |x: Pixels| (f32::from(x) * scale).round() as u32;
    let (left, right, y) = (pixel(tab.left()), pixel(tab.right()), pixel(tab.center().y));
    let hover = image.get_pixel(pixel(tab.left() + px(5.)), y);
    assert_ne!(hover, image.get_pixel(0, y));
    let outside = |x: &u32| image.get_pixel(*x, y) != hover;
    let before = (left..right).take_while(outside).count();
    let after = (left..right).rev().take_while(outside).count();
    assert!(
        before > 0 && before.abs_diff(after) <= 1,
        "Unequal tab hover margins: {before} vs {after}"
    );
    let y = pixel(active.bottom() - px(7.));
    let accent = view.read(c).p.tab_accent.to_be_bytes();
    let mut line = (pixel(active.left())..pixel(active.right()))
        .filter(|&x| image.get_pixel(x, y).0[..3] == accent[1..]);
    let start = line.next().expect("missing active tab indicator");
    let end = line.next_back().unwrap();
    assert!((start + end + 1).abs_diff(pixel(active.center().x) * 2) <= 2);
    assert!((end - start + 1).abs_diff(pixel(px(24.))) <= 3);
}

fn check_sidebar(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let first = view.read(c).sessions[0].id;
    let second = view.read(c).sessions[1].id;
    let x = f32::from(w.viewport_size().width) - 165.;
    let snapshot = |open: bool, w: &mut Window, c: &mut App| {
        w.simulate_mouse_move(point(px(460.), px(300.)), c);
        w.draw(c).clear(c);
        let a = view.read(c);
        assert_eq!(a.prefs.sidebar, open);
        assert_eq!(Prefs::load(root).unwrap().sidebar, open);
        let image = w.render_to_image().unwrap();
        let scale = image.width() as f32 / f32::from(w.viewport_size().width);
        let pixel = |n: f32| (n * scale).round() as u32;
        let bar = image.get_pixel(0, pixel(21.));
        // Both states keep the same outline. Only the collapsed icon has a left chevron.
        assert_eq!(image.get_pixel(pixel(x), pixel(11.)), bar);
        let ink = |range: Range<u32>| {
            range
                .filter(|&x| image.get_pixel(x, pixel(21.)) != bar)
                .count()
        };
        let left = ink(pixel(x - 9.)..pixel(x));
        let right = ink(pixel(x)..pixel(x + 9.));
        (a.current().unwrap().term.rect.size.width, left, right)
    };
    click(w, c, x, 21., MouseButton::Left, 1);
    let (wide, chevron, right) = snapshot(false, w, c);
    w.dispatch_keystroke(Keystroke::parse("ctrl-tab").unwrap(), c);
    assert_eq!(view.read(c).active, second);
    assert_eq!(snapshot(false, w, c), (wide, chevron, right));
    w.dispatch_keystroke(Keystroke::parse("ctrl-b").unwrap(), c);
    let (narrow, outline, open_right) = snapshot(true, w, c);
    assert!(wide > narrow && chevron > outline);
    assert_eq!(right, open_right);
    w.dispatch_keystroke(Keystroke::parse("ctrl-shift-tab").unwrap(), c);
    assert_eq!(view.read(c).active, first);
    assert_eq!(snapshot(true, w, c), (narrow, outline, right));
}

async fn check_open_cancellation(
    view: &Entity<Rusth>,
    cx: &mut AsyncWindowContext,
    root: &std::path::Path,
) {
    let file = std::fs::File::options()
        .write(true)
        .open(root.join("remote/missing/one.txt"))
        .unwrap();
    let mut original = None;
    for keyboard in [true, false] {
        if !keyboard {
            // Seed a clean copy without launching an external editor. The
            // second double-click must refresh it and preserve it on cancel.
            file.set_len(4).unwrap();
            let (state, id) = cx
                .update(|_, c| {
                    let app = view.read(c);
                    (app.state.clone(), app.active.to_string())
                })
                .unwrap();
            original = state
                .runtime
                .clone()
                .spawn(async move {
                    let ssh = state.sessions.get(&id).await.unwrap();
                    let mut copy = None;
                    crate::local_edits::open_remote_locally(
                        &state.local_edits,
                        &id,
                        &ssh.sftp,
                        "/missing/one.txt".into(),
                        &sftp::new_cancel_flag(),
                        |_| {},
                        async |path| {
                            copy = Some(path);
                            Ok(())
                        },
                    )
                    .await
                    .unwrap();
                    copy
                })
                .await
                .unwrap();
            file.set_len(64 * 1024 * 1024).unwrap();
        }
        cx.update(|w, c| {
            click(w, c, 755., 163., MouseButton::Left, 2);
            let job = view.read(c).current().unwrap().job.as_ref().unwrap();
            assert!(matches!(&job.op, Job::Open(path, false) if path == "/missing/one.txt"));
            assert!(job.cancellable);
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut cancelled = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            assert!(
                Instant::now() < deadline,
                "timed out waiting for open progress or cancellation"
            );
            let finished = cx
                .update(|w, c| {
                    let t = view.read(c).current().unwrap();
                    let Some(job) = &t.job else {
                        assert!(
                            cancelled && matches!(t.tasks[0].result, Ok(Completion::Cancelled(_)))
                        );
                        assert!(t.edits.is_empty());
                        return true;
                    };
                    if !cancelled && matches!(job.percent, Some(1..=99)) {
                        assert!(job.status.contains("64.0 MB"));
                        w.draw(c).clear(c);
                        if keyboard {
                            w.render_to_image()
                                .unwrap()
                                .save(root.join("open-progress.png"))
                                .unwrap();
                            w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
                        } else {
                            click(w, c, 935., 561., MouseButton::Left, 1);
                        }
                        let job = view.read(c).current().unwrap().job.as_ref().unwrap();
                        assert!(job.cancel.load(Ordering::Acquire));
                        cancelled = true;
                    }
                    false
                })
                .unwrap();
            if finished {
                break;
            }
        }
    }
    let copy = original.unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), b"test");
    assert_eq!(
        std::fs::read_dir(copy.parent().unwrap()).unwrap().count(),
        1
    );
    file.set_len(4).unwrap();
}

fn check_context_menus(view: &Entity<Rusth>, w: &mut Window, c: &mut App) {
    click(w, c, 910., 510., MouseButton::Left, 1);
    for (x, y, index) in [(755., 219., 2), (890., 163., 0)] {
        click(w, c, x, y, MouseButton::Right, 1);
        let a = view.read(c);
        let t = a.current().unwrap();
        assert!(
            matches!(&a.popup, Some((Popup::Entry(entry), MenuAnchor::Pointer(pos)))
            if entry.path == t.files[index].path && *pos == point(px(x), px(y)))
        );
        assert_eq!(t.selection.cursor, Some(index));
    }
    for (x, y) in [(110., 300.), (420., 180.)] {
        click(w, c, x, y, MouseButton::Right, 1);
        assert!(
            matches!(view.read(c).popup, Some((Popup::Terminal, MenuAnchor::Pointer(pos)))
            if pos == point(px(x), px(y)))
        );
    }
    click(w, c, 910., 510., MouseButton::Right, 1);
    assert!(matches!(view.read(c).popup, Some((Popup::Files, _))));
    // The status bar has no context menu.
    click(w, c, 435., 628., MouseButton::Right, 1);
    assert!(view.read(c).popup.is_none());

    click(w, c, 110., 300., MouseButton::Right, 1);
    click(w, c, 755., 219., MouseButton::Left, 1);
    let a = view.read(c);
    assert!(a.popup.is_none());
    assert_eq!(a.current().unwrap().selection.cursor, Some(0));
}

fn check_path_dropdown(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let host = view.read(c).current().unwrap().host().to_lowercase();
    let path = view.read(c).current().unwrap().path.clone();
    let saved = |c: &App| {
        view.read(c)
            .prefs
            .favorites
            .get(&host)
            .is_some_and(|v| v.contains(&path))
    };
    click(w, c, 800., 102., MouseButton::Left, 1);
    assert!(view.read(c).editing_path && !saved(c));
    // Even without any saved paths, the current directory has its own toggle.
    click(w, c, 905., 143., MouseButton::Left, 1);
    assert!(saved(c) && view.read(c).editing_path);
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("path-saved.png"))
        .unwrap();
    w.dispatch_keystroke(Keystroke::parse("down").unwrap(), c);
    assert_eq!(
        view.read(c).fav_index,
        None,
        "current directory duplicated in favorites"
    );
    click(w, c, 905., 143., MouseButton::Left, 1);
    assert!(!saved(c));
    w.dispatch_keystroke(Keystroke::parse("ctrl-d").unwrap(), c);
    assert!(saved(c));
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    assert!(!view.read(c).editing_path);
}

fn check_filtered_favorites(
    view: &Entity<Rusth>,
    w: &mut Window,
    c: &mut App,
    root: &std::path::Path,
) {
    click(w, c, 910., 510., MouseButton::Left, 1);
    w.dispatch_keystroke(Keystroke::parse("ctrl-l").unwrap(), c);
    w.draw(c).clear(c);
    assert!(view.read(c).editing_path);
    w.render_to_image()
        .unwrap()
        .save(root.join("path-favorites.png"))
        .unwrap();
    w.dispatch_keystroke(Keystroke::parse("down").unwrap(), c);
    assert_eq!(view.read(c).fav_index, Some(0));
    view.read(c)
        .path_input
        .clone()
        .update(c, |f, c| f.set("no-match", c));
    click(w, c, 905., 143., MouseButton::Left, 1);
    let a = view.read(c);
    let host = a.current().unwrap().host().to_lowercase();
    assert_eq!(
        a.prefs.favorites[&host],
        ["/missing", "/projects/rusth/src"]
    );
    assert_eq!(a.path_input.read(c).content.as_ref(), "no-match");
    assert_eq!(a.fav_index, None);
    // Removing another favorite must not navigate or dismiss the dropdown.
    a.path_input.clone().update(c, |f, c| f.set("", c));
    click(w, c, 905., 174., MouseButton::Left, 1);
    let a = view.read(c);
    assert_eq!(a.prefs.favorites[&host], ["/missing"]);
    assert!(a.editing_path && a.current().unwrap().listing.is_none());
    assert_eq!(a.current().unwrap().path, "/missing");
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
}

fn check_connection_overlays(
    view: &Entity<Rusth>,
    w: &mut Window,
    c: &mut App,
    root: &std::path::Path,
) {
    view.update(c, |a, c| {
        a.prefs.sidebar = false;
        let err = "连接超时，服务器未响应。\n".repeat(12);
        a.receive(Msg::Failed(a.active, err), w, c);
        a.receive(Msg::Latency(a.active, Some(42)), w, c);
        assert_eq!(a.current().unwrap().latency_ms, None);
        a.error("传输中断，文件未保存。\n".repeat(10));
        c.notify();
    });
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("connection-failed.png"))
        .unwrap();
    // The bottom notification must leave both action buttons clickable.
    let x = f32::from(w.viewport_size().width) / 2.;
    let y = f32::from(w.viewport_size().height) / 2. + 92.;
    for offset in [-80., -158.] {
        click(w, c, x + offset, y, MouseButton::Left, 1);
        assert!(matches!(view.read(c).modal, Some(Modal::Password(..))));
        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
        assert!(view.read(c).modal.is_none());
    }
}

impl Rusth {
    pub(super) fn smoke(w: &Window, cx: &mut Context<Self>) {
        let Some(port) = std::env::var("RUSTH_SMOKE_PORT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
        else {
            return;
        };
        let path =
            PathBuf::from(std::env::var_os("RUSTH_PROFILE").expect("isolated profile required"));
        assert!(!path.join("connections.json").exists());
        cx.spawn_in(w, async move |weak, cx| {
            for step in 0..=57 {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                if step == 57 {
                    check_open_cancellation(&weak.upgrade().unwrap(), cx, &path).await;
                }
                cx.update(|w, c| {
                    w.draw(c).clear(c);
                    if step == 2 {
                        let view = weak.upgrade().unwrap();
                        assert_eq!(view.read(c).shell_integration, ShellIntegration::Detect);
                        let center = w.viewport_size().map(f32::from) * 0.5;
                        for (offset, mode) in [(241., ShellIntegration::Auto), (141., ShellIntegration::Off), (191., ShellIntegration::Detect)] {
                            click(w, c, center.width + offset, center.height + 168., MouseButton::Left, 1);
                            assert_eq!(view.read(c).shell_integration, mode);
                            w.draw(c).clear(c);
                        }
                    }
                    let capture = match step {
                        0 => Some("vault"), 2 => Some("form"), 4 => Some("host"), 5 => Some("connected"), 11 => Some("session"),
                        12 => Some("settings"), 13 => Some("gruvbox-dark"), 14 => Some("library"), 15 => Some("search"), 17 => Some("properties"),
                        20 => Some("compact"), 22 => Some("commands"), 26 => Some("undo"), 31 => Some("rename"), 39 => Some("tabs"), 40 => Some("long-error"),
                        41 => Some("breadcrumbs"), 45 => Some("files-menu"), 47 => Some("retry"), 54 => Some("multi-menu"), 56 => Some("tasks-compact"), _ => None,
                    };
                    if let Some(name) = capture {
                        w.render_to_image().unwrap().save(path.join(format!("{name}.png"))).unwrap();
                    }
                    eprintln!("step {step}");
                    let width = f32::from(w.viewport_size().width);
                    if step == 14 {
                        check_host_agent(&weak.upgrade().unwrap(), w, c, &path);
                        w.dispatch_keystroke(Keystroke::parse("ctrl-f").unwrap(), c);
                    }
                    if step == 15 { click(w, c, width / 2. + ((width - 60.).min(1180.) / 2.) - 18., 90., MouseButton::Left, 1); }
                    if step == 38 { check_tab_hover(&weak.upgrade().unwrap(), w, c); }
                    if step == 39 { check_sidebar(&weak.upgrade().unwrap(), w, c, &path); }
                    if step == 41 { check_path_dropdown(&weak.upgrade().unwrap(), w, c, &path); }
                    if step == 57 {
                        let view = weak.upgrade().unwrap();
                        check_context_menus(&view, w, c);
                        check_filtered_favorites(&view, w, c, &path);
                        check_connection_overlays(&view, w, c, &path);
                    }
                    if step == 30 {w.dispatch_keystroke(Keystroke::parse("f2").unwrap(),c); return;}
                    if step == 1 {
                        w.dispatch_keystroke(Keystroke::parse("ctrl-n").unwrap(), c);
                        w.draw(c).clear(c);
                        return;
                    }
                    if (6..=9).contains(&step) {
                        let command = ["pwd", "ls", "whoami", "date"][step-6];
                        for i in 0..command.len() { w.dispatch_keystroke(Keystroke::parse(&command[i..i+1]).unwrap(), c); }
                        w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), c);
                        return;
                    }
                    weak.update(c, |a, c| {
                        match step {
                            0 => a.prefs.theme = 1,
                            2 => {
                                assert!(matches!(a.modal, Some(Modal::Form(None))));
                                for (i, s) in ["Rusth 本地联调", "127.0.0.1", &port.to_string(), "tester", "test-password"].iter().enumerate() {
                                    a.fields[i].update(c, |f, c| f.set(s, c));
                                }
                                a.save = false;
                                a.confirm(true, w, c);
                            }
                            4 => {
                                assert!(matches!(&a.modal, Some(Modal::Host(_,h,false)) if h.host=="127.0.0.1" && h.port==port));
                                a.confirm(false,w,c);
                            }
                            10 => {
                                let t = a.current().unwrap();
                                assert!(t.term.online && t.files.iter().any(|e|e.name=="welcome.txt"));
                                assert!(t.latency_ms.is_some());
                                assert_eq!(t.term.markers.len(), 4);
                                assert_eq!(a.prefs.history.iter().map(|v|v.command.as_str()).collect::<Vec<_>>(), ["date", "whoami", "ls", "pwd"]);
                                assert!(t.term.selection().is_none());
                                a.toast = None;
                                a.terminal().unwrap().hover = Some(2);
                            }
                            11 => {
                                a.terminal().unwrap().hover = None;
                                a.prefs.theme = 3;
                                assert!(!a.prefs.parent_single_click);
                            }
                            12 => assert!(matches!(a.popup, Some((Popup::Settings, MenuAnchor::Button(_))))),
                            13 => {
                                assert!(a.prefs.parent_single_click);
                                assert_eq!(a.p.fg, 0xebdbb2);
                                assert_eq!(a.p.term, 0x282828);
                                a.prefs.parent_single_click = false;
                                a.select(0,w,c);
                                a.prefs.theme = 1;
                            }
                            14 => {
                                assert!(a.query.read(c).focus_handle.is_focused(w));
                                a.query.update(c, |f,c| f.set("tester",c));
                            }
                            15 => {
                                assert!(a.query.read(c).content.is_empty());
                                let id = a.sessions[0].id;
                                a.select(id,w,c);
                            }
                            16 => {
                                // Simulate a timeout. A later probe must repopulate the reading.
                                a.receive(Msg::Latency(a.active, None), w, c);
                                assert_eq!(a.current().unwrap().latency_ms, None);
                                let entry = a.current().unwrap().files.iter().find(|e|e.name=="welcome.txt").unwrap().clone();
                                a.inspect(a.active, entry.clone(), false);
                                assert!(a.current().unwrap().inspecting.is_some());
                                let seq = a.current().unwrap().inspection_seq;
                                a.inspect(a.active, entry, false);
                                assert_eq!(a.current().unwrap().inspection_seq, seq);
                            }
                            17 => {
                                assert!(matches!(a.modal, Some(Modal::Properties(..))));
                                a.dismiss(w,c);
                                w.resize(size(px(960.),px(640.)));
                            }
                            20 => {assert_eq!(a.current().unwrap().term.markers.len(), 4); a.prefs.commands=true;}
                            22 => {
                                a.prefs.commands=false;
                                let entry = a.current().unwrap().files.iter().find(|e|e.name=="welcome.txt").unwrap().clone();
                                a.inspect(a.active, entry, true);
                            }
                            24 => {
                                assert!(matches!(a.modal, Some(Modal::Confirm(_, Job::Delete(..), _))));
                                a.confirm(false, w, c);
                            }
                            26 => {
                                let t = a.tab(a.active).unwrap();
                                assert!(t.locked("/welcome.txt"));
                                a.show(Modal::Name(a.active, None), w, c);
                                a.fields[0].update(c, |f,c| f.set("keep-my-input",c));
                                a.confirm(false, w, c);
                                assert!(matches!(a.modal, Some(Modal::Name(_, None))));
                                assert!(!a.form_error.is_empty());
                                assert_eq!(a.text(0,c), "keep-my-input");
                                a.cancel_modal(w, c);
                                a.tab(a.active).unwrap().pending = None;
                                a.refresh_files(a.active);
                            }
                            28 => {
                                assert!(a.current().unwrap().files.iter().any(|e|e.name=="welcome.txt"));
                                assert!(!a.current().unwrap().files.iter().any(|e| e.name=="rusth-smoke" || e.name=="rusth-renamed"));
                                a.show(Modal::Name(a.active,None),w,c);
                                a.fields[0].update(c, |f,c| f.set("rusth-smoke",c));
                                a.confirm(false,w,c);
                            }
                            29 => {
                                let t = a.tab(a.active).unwrap();
                                t.selection.single(t.files.iter().position(|e|e.name=="rusth-smoke").unwrap());
                                w.focus(&a.file_focus,c);
                            }
                            31 => {
                                assert!(matches!(a.modal,Some(Modal::Name(_,Some(_)))));
                                a.fields[0].update(c, |f,c|f.set("rusth-renamed",c));
                                a.confirm(false,w,c);
                            }
                            33 => {
                                let t = a.current().unwrap();
                                assert!(t.files.iter().any(|e|e.name=="rusth-renamed"));
                                a.job(a.active,Job::Delete(vec!["/rusth-renamed".into()],1));
                            }
                            35 => {
                                let t = a.current().unwrap();
                                assert!(!t.files.iter().any(|e|e.name=="rusth-renamed"));
                                a.start(t.c.clone(),Some("test-password".into()),None,None,w,c);
                            }
                            38 => {
                                assert_eq!(a.sessions.len(),2);
                                assert!(a.sessions.iter().all(|t|t.term.online && t.files.iter().any(|e|e.name=="welcome.txt")));
                                assert!(a.sessions.iter().all(|t| t.latency_ms.is_some()));
                                assert!(a.current().unwrap().term.markers.is_empty());
                                a.select(a.sessions[0].id,w,c);
                                assert_eq!(a.current().unwrap().term.markers.len(),4);
                                a.toast=None;
                            }
                            39 => {
                                a.error(format!("传输未完成\n{}", (1..=15).map(|i| format!("文档 {i}.txt · 目标文件已存在")).collect::<Vec<_>>().join("\n")));
                                a.note("后台操作完成");
                                assert!(matches!(&a.toast, Some((msg, _, true)) if msg.contains("文档 15.txt")));
                            }
                            40 => {
                                a.toast = None;
                                std::fs::create_dir_all(path.join("remote/projects/rusth/src")).unwrap();
                                a.browse(a.active, "/projects/rusth/src".into());
                                let seq = a.current().unwrap().seq;
                                a.browse(a.active, "/projects/rusth/src".into());
                                a.refresh_files(a.active);
                                assert_eq!(a.current().unwrap().seq, seq);
                                assert!(a.current().unwrap().changing_directory());
                            }
                            41 => assert_eq!(a.current().unwrap().path, "/projects/rusth/src"),
                            42 => {
                                let t = a.current().unwrap();
                                assert_eq!(t.path, "/projects/rusth/src");
                                assert!(t.listing.is_none());
                            }
                            43 => {
                                assert_eq!(a.current().unwrap().path, "/projects/rusth");
                                a.prefs.parent_single_click = true;
                            }
                            44 => assert_eq!(a.current().unwrap().path, "/projects"),
                            45 => {
                                assert!(a.prefs.follow);
                                assert!(matches!(a.popup, Some((Popup::Files, MenuAnchor::Pointer(_)))));
                            }
                            46 => {
                                assert!(a.prefs.follow && a.current().unwrap().at_terminal_directory());
                                assert_eq!(a.current().unwrap().path, "/");
                                a.follow_terminal();
                                assert!(!a.prefs.follow);
                                a.follow_terminal();
                                assert!(a.prefs.follow);
                                let entry = a.current().unwrap().files.iter().find(|e| e.name == "welcome.txt").unwrap().clone();
                                a.inspect(a.active, entry, true);
                                a.browse(a.active, "/missing".into());
                                assert!(a.current().unwrap().inspecting.is_none());
                            }
                            47 => {
                                let t = a.current().unwrap();
                                assert_eq!(t.fs_error.as_ref().unwrap().0, "/missing");
                                assert_eq!(t.path, "/");
                                assert!(a.modal.is_none());
                                std::fs::create_dir(path.join("remote/missing")).unwrap();
                            }
                            48 => {
                                assert_eq!(a.current().unwrap().path, "/missing");
                                assert!(a.current().unwrap().fs_error.is_none());
                                // Rejoining while cd is being verified must still follow its eventual result.
                                let id = a.active;
                                let t = a.tab(id).unwrap();
                                t.pending_cwd = Some(PendingCwd { path: "/projects".into(), listing_seq: t.seq - 1 });
                                let change = t.shell_seq;
                                a.follow_terminal();
                                a.receive(Msg::ShellPath(id, change, Some("/projects".into())), w, c);
                                assert_eq!(a.current().unwrap().listing.as_ref().map(|l| l.path.as_str()), Some("/projects"));
                            }
                            49 => {
                                let t = a.current().unwrap();
                                assert_eq!(t.path, "/projects");
                                assert!(t.at_terminal_directory());
                                let id = t.id;
                                let change = t.shell_seq;
                                let listing_seq = t.seq;
                                a.tab(id).unwrap().pending_cwd = Some(PendingCwd { path: "/".into(), listing_seq });
                                a.browse(id, "/missing".into());
                                a.receive(Msg::ShellPath(id, change, Some("/".into())), w, c);
                                assert_eq!(a.current().unwrap().listing.as_ref().map(|l| l.path.as_str()), Some("/missing"));
                                for file in ["one.txt", "two.txt", "three.txt"] {
                                    std::fs::write(path.join("remote/missing").join(file),b"test").unwrap();
                                }
                                std::fs::File::options().write(true).open(path.join("remote/missing/one.txt")).unwrap()
                                    .set_len(64 * 1024 * 1024).unwrap();
                            }
                            50 => {
                                assert_eq!(a.current().unwrap().path, "/missing");
                                a.refresh_files(a.active);
                                a.prefs.resize_sidebar(288.);
                                a.prefs.theme = 3;
                            }
                            51 => assert_eq!(a.current().unwrap().files.len(),3),
                            52 => assert_eq!(a.current().unwrap().selection.indices.len(),1),
                            53 => assert_eq!(a.current().unwrap().selection.indices.len(),2),
                            54 => {
                                assert_eq!(a.current().unwrap().selection.indices.len(),2);
                                assert!(matches!(a.popup, Some((Popup::Selection,_))));
                                a.popup=None;
                            }
                            55 => assert_eq!(a.current().unwrap().selection.indices.len(),3),
                            56 => assert!(a.current().unwrap().tasks_open),
                            57 => {
                                assert!(!a.current().unwrap().tasks_open);
                                a.sessions.clear(); w.remove_window(); c.quit();
                            }
                            _ => (),
                        }
                        c.notify();
                    }).unwrap();
                    if matches!(step, 11 | 39) { w.draw(c).clear(c); }
                    match step {
                        11 => {
                            w.render_to_image().unwrap().save(path.join("light-session.png")).unwrap();
                            click(w, c, width - 136., 21., MouseButton::Left, 1);
                            w.draw(c).clear(c);
                        }
                        12 => {
                            // Theme order: Midnight, Dark Pine, Sandalwood, Morning Mountain.
                            click(w, c, width - 246., 101., MouseButton::Left, 1);
                            assert_eq!(Prefs::load(&path).unwrap().theme, 1);
                            w.draw(c).clear(c);
                            w.render_to_image().unwrap().save(path.join("ayu-settings.png")).unwrap();
                            click(w, c, width - 202., 101., MouseButton::Left, 1);
                            assert_eq!(Prefs::load(&path).unwrap().theme, 2);
                            w.draw(c).clear(c);
                            w.render_to_image().unwrap().save(path.join("gruvbox-settings.png")).unwrap();
                            click(w, c, width - 158., 273., MouseButton::Left, 1);
                            w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
                        }
                        13 => w.simulate_mouse_move(point(px(460.), px(300.)), c),
                        35 => {
                            // Capture the progress panel before the local server replies.
                            w.draw(c).clear(c);
                            w.render_to_image().unwrap().save(path.join("connecting.png")).unwrap();
                        }
                        16 | 40 => {
                            // Capture the first frame before the async response can be processed.
                            w.draw(c).clear(c);
                            let name = if step == 16 { "inspecting.png" } else { "opening.png" };
                            w.render_to_image().unwrap().save(path.join(name)).unwrap();
                            if step == 40 { w.simulate_mouse_move(point(px(664.), px(102.)), c); }
                        }
                        41 | 43 => click(w, c, 640., 135., MouseButton::Left, 1),
                        42 => click(w, c, 640., 135., MouseButton::Left, 2),
                        44 => click(w, c, 930., 578., MouseButton::Right, 1),
                        45 => click(w, c, 805., 550., MouseButton::Left, 1),
                        47 => click(w, c, 920., 143., MouseButton::Left, 1),
                        51 => click(w,c,755.,163.,MouseButton::Left,1),
                        52 => click_modified(w,c,point(px(755.),px(219.)),MouseButton::Left,1,Modifiers::control()),
                        53 => click(w,c,755.,163.,MouseButton::Right,1),
                        54 => click_modified(w,c,point(px(755.),px(163.)),MouseButton::Left,1,Modifiers::shift()),
                        55 => click(w,c,918.,598.,MouseButton::Left,1),
                        56 => { w.dispatch_keystroke(Keystroke::parse("escape").unwrap(),c); }
                        _ => (),
                    }
                }).unwrap();
            }
        }).detach();
    }
}
