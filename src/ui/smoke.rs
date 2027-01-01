//! Optional Windows integration test. Always run with an empty, isolated profile.
use super::*;

// Use the actual hit targets at the current scale, including controls inside
// anchored and scrolling panels. The canvas is out of flow and has no hitbox.
thread_local! {
    static CONTROLS: std::cell::RefCell<std::collections::HashMap<String, Bounds<Pixels>>> =
        std::cell::RefCell::default();
}

pub(super) fn start_frame() {
    CONTROLS.with_borrow_mut(|targets| targets.clear());
}

pub(super) fn track_control(name: String) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            CONTROLS.with_borrow_mut(|targets| targets.insert(name, bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

pub(super) fn control(name: &str) -> Bounds<Pixels> {
    CONTROLS.with_borrow(|targets| {
        *targets
            .get(name)
            .unwrap_or_else(|| panic!("missing control: {name}"))
    })
}

pub(super) fn press(w: &mut Window, c: &mut App, name: &str) {
    w.draw(c).clear(c);
    let at = control(name).center();
    assert!(
        w.bounds().size.width > at.x && w.bounds().size.height > at.y,
        "{name} is outside the window"
    );
    click_modified(w, c, at, MouseButton::Left, 1, Modifiers::default());
    w.draw(c).clear(c);
}

pub(super) fn click(
    w: &mut Window,
    cx: &mut App,
    x: f32,
    y: f32,
    button: MouseButton,
    click_count: usize,
) {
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

fn identify_test_bridge(a: &mut Rusth, w: &mut Window, c: &mut Context<Rusth>) -> uuid::Uuid {
    let pipe = uuid::Uuid::new_v4();
    let mut session = [0; 32];
    session[..16].copy_from_slice(pipe.as_bytes());
    let peer = crate::agent::Peer {
        session,
        signer: None,
    };
    a.agent_event(
        a.mcp.as_ref().unwrap().id,
        pipe,
        crate::agent::Event::Identified(peer),
        w,
        c,
    );
    pipe
}

fn check_fuzzy_access(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    use crate::{agent::Event, agent_ipc::Request};
    view.update(c, |a, c| {
        let client = identify_test_bridge(a, w, c);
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
    press(w, c, "access-target-1");
    assert!(matches!(&view.read(c).modal, Some(Modal::Access(access))
        if access.host().unwrap().host == "192.0.2.140" && access.reusable.is_none()));
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("agent-selected.png"))
        .unwrap();
    press(w, c, "重新选择");
    assert!(matches!(&view.read(c).modal, Some(Modal::Access(access)) if access.host().is_none()));
    press(w, c, "access-target-0");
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
    press(w, c, "MCP 服务器");
    assert!(matches!(view.read(c).popup, Some((Popup::Mcp, _))));
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("mcp-menu.png"))
        .unwrap();
    press(w, c, "启用 MCP 服务器");
    assert!(view.read(c).prefs.mcp_enabled);
    assert!(Prefs::load(root).unwrap().mcp_enabled);
    press(w, c, "配置指南");
    assert!(matches!(
        view.read(c).modal,
        Some(Modal::AgentGuide {
            bridge: Some(_),
            ..
        })
    ));
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    press(w, c, "MCP 服务器");
    press(w, c, "权限设置");
    press(w, c, "share-host-0");
    assert!(view.read(c).prefs.mcp.full_access_hosts.is_empty());
    w.render_to_image()
        .unwrap()
        .save(root.join("mcp-permissions.png"))
        .unwrap();
    press(w, c, "保存");
    assert!(Prefs::load(root)
        .unwrap()
        .mcp
        .allows(&view.read(c).connections[0]));
    view.update(c, |a, c| {
        use crate::{
            agent::{Control, Event},
            agent_ipc::Request,
        };
        let parent = a.sessions[0].id;
        a.open_agent(parent, w, c);
        let client = identify_test_bridge(a, w, c);
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        a.agent_event(
            a.mcp.as_ref().unwrap().id,
            client,
            Event::Request(Request::Connect, tx),
            w,
            c,
        );
        let reply = rx.try_recv().unwrap();
        assert!(matches!(
            reply["state"].as_str(),
            Some("connecting" | "ready")
        ));
        assert!(a.sessions[1].agent.as_ref().unwrap().control == Control::Active);
        a.show_mcp_settings(w, c);
    });
    press(w, c, "share-host-0");
    press(w, c, "取消");
    assert!(view.read(c).prefs.mcp.allows(&view.read(c).connections[0]));
    view.update(c, |a, c| a.show_mcp_settings(w, c));
    press(w, c, "share-host-0");
    press(w, c, "保存");
    assert!(Prefs::load(root).unwrap().mcp.full_access_hosts.is_empty());
    view.update(c, |a, c| {
        assert!(a.sessions[1].agent.as_ref().unwrap().grant.is_none());
        a.close(a.sessions[1].id, w, c);
        a.select(0, w, c);
    });
    check_fuzzy_access(view, w, c, root);
    click(w, c, 226., 228., MouseButton::Right, 1);
    assert!(matches!(view.read(c).popup, Some((Popup::Card(_), _))));
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("host-menu.png"))
        .unwrap();
    press(w, c, "Agent 控制");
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

fn check_about(
    view: &Entity<Rusth>,
    w: &mut Window,
    c: &mut App,
    root: &std::path::Path,
    name: &str,
) {
    let reduced = c.reduce_motion();
    c.set_reduce_motion(true);
    let focus = w.focused(c);
    let active = view.read(c).active;
    let logo = control("关于 Rusth");
    w.simulate_mouse_move(logo.center(), c);
    w.draw(c).clear(c);
    assert_eq!(view.read(c).logo_hover.mix(w, c), 1.);
    assert_eq!(control("关于 Rusth"), logo);
    w.render_to_image()
        .unwrap()
        .save(root.join(format!("{name}-hover.png")))
        .unwrap();
    w.simulate_mouse_move(point(px(118.), px(88.)), c);
    w.draw(c).clear(c);
    assert_eq!(view.read(c).logo_hover.mix(w, c), 0.);
    press(w, c, "关于 Rusth");
    assert!(matches!(view.read(c).modal, Some(Modal::About { .. })));
    for label in [
        "about-version",
        "rusth.cc",
        "GitHub",
        "MIT 许可证",
        "关闭弹窗",
    ] {
        let bounds = control(label);
        assert!(bounds.left() > px(0.) && bounds.right() < w.viewport_size().width);
        assert!(bounds.top() > px(0.) && bounds.bottom() < w.viewport_size().height);
    }
    assert_eq!(
        CONTROLS.with_borrow(|v| v.contains_key("发布说明")),
        !env!("RUSTH_RELEASE_DATE").is_empty()
    );
    w.simulate_mouse_move(point(px(118.), px(88.)), c);
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join(format!("{name}.png")))
        .unwrap();
    let site = control("rusth.cc");
    assert!(control("about-version").right() < site.left());
    assert!(control("关闭弹窗").bottom() <= site.top());
    assert!(site.bottom() <= control("GitHub").top());
    assert!(control("GitHub").bottom() <= control("MIT 许可证").top());
    if !env!("RUSTH_RELEASE_DATE").is_empty() {
        let notes = control("发布说明");
        assert!(site.bottom() <= notes.top() && notes.bottom() <= control("GitHub").top());
        let baseline = control("about-version").center().y;
        assert!((baseline - control("MIT 许可证").center().y).abs() <= px(1.));
    }
    if name == "about" {
        w.simulate_mouse_move(control("GitHub").center(), c);
        w.draw(c).clear(c);
        assert_eq!(control("rusth.cc"), site);
        w.render_to_image()
            .unwrap()
            .save(root.join("about-link.png"))
            .unwrap();
        w.simulate_mouse_move(point(px(118.), px(88.)), c);
    }
    if matches!(name, "about" | "about-light") {
        check_update_states(view, w, c, root, name);
    }
    match name {
        "about" => press(w, c, "关闭弹窗"),
        "about-light" => click(w, c, 100., 100., MouseButton::Left, 1),
        _ => {
            w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
        }
    }
    w.draw(c).clear(c);
    assert!(view.read(c).modal.is_none());
    assert_eq!(view.read(c).active, active);
    assert_eq!(w.focused(c), focus);
    c.set_reduce_motion(reduced);
}

// Exercise the real dialog without contacting GitHub or launching a browser in CI.
fn check_update_states(
    view: &Entity<Rusth>,
    w: &mut Window,
    c: &mut App,
    root: &std::path::Path,
    name: &str,
) {
    use crate::update::{Package, Status};
    let version = control("about-version");
    let mut next = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    next.patch += 1;
    let available = |package| Status::Available(next.clone(), package);
    for (state, suffix, target) in [
        (Status::Checking, "checking", None),
        (Status::Current, "current", None),
        (
            Status::Failed("连接 GitHub 超时"),
            "failed",
            Some("查看发布页"),
        ),
        (available(Package::Unknown), "unknown", Some("选择下载包")),
        (
            available(Package::Portable),
            "portable",
            Some("下载免安装版"),
        ),
        (
            available(Package::Installer),
            "installer",
            Some("下载安装包"),
        ),
    ] {
        view.update(c, |a, c| {
            a.update_status = state;
            c.notify();
        });
        w.draw(c).clear(c);
        assert_eq!(
            CONTROLS.with_borrow(|v| v.contains_key("about-version")),
            target.is_some()
        );
        if let Some(label) = target {
            assert_eq!(control("about-version").right(), version.right());
            let bounds = control(label);
            assert!(bounds.top() >= control("MIT 许可证").bottom());
            assert!(bounds.bottom() < w.viewport_size().height);
            assert!(bounds.right() < w.viewport_size().width);
        }
        w.render_to_image()
            .unwrap()
            .save(root.join(format!("{name}-{suffix}.png")))
            .unwrap();
    }
    press(w, c, "关闭弹窗");
    press(w, c, "关于 Rusth");
    assert!(control("查看更新内容").right() < control("下载安装包").left());
    view.update(c, |a, c| {
        a.update_status = Status::Idle;
        c.notify();
    });
    w.draw(c).clear(c);
}

fn check_badge_scroll(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    // Use a disconnected writer so synthetic scrollback never reaches the test server.
    let original = view.update(c, |a, c| {
        let mut term = Terminal::new();
        term.online = true;
        c.notify();
        std::mem::replace(a.terminal().unwrap(), term)
    });
    for minimap in [false, true] {
        w.draw(c).clear(c);
        view.update(c, |a, c| {
            let t = &mut a
                .sessions
                .iter_mut()
                .find(|s| s.id == a.active)
                .unwrap()
                .term;
            if minimap {
                t.write(b"$ ", &a.prefs, a.p);
                for _ in 0..3 {
                    t.input("ls\r");
                    t.write(b"ls\r\nfile\r\n$ ", &a.prefs, a.p);
                }
            }
            let (cols, rows) = t.size();
            let lines = format!("{}\r\n", "X".repeat(cols as usize)).repeat(rows as usize + 10);
            t.write(lines.as_bytes(), &a.prefs, a.p);
            assert_eq!(t.markers.len() > 2, minimap);
            c.notify();
        });
        w.draw(c).clear(c);
        w.draw(c).clear(c);
        let badge = control("ssh-latency");
        let expected = view.update(c, |a, _| {
            let t = a.terminal().unwrap();
            t.scroll(3);
            assert!(t.scrolled());
            let expected = t.scroll_info();
            t.follow();
            expected
        });
        for position in [
            point(badge.left() + px(10.), badge.center().y),
            badge.center(),
            point(badge.right() - px(3.), badge.top() + px(3.)),
            point(badge.right() - px(12.), badge.center().y),
        ] {
            w.simulate_mouse_move(position, c);
            w.draw(c).clear(c);
            w.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position,
                    delta: ScrollDelta::Lines(point(0., 3.)),
                    ..Default::default()
                }),
                c,
            );
            view.update(c, |a, c| {
                let t = a.terminal().unwrap();
                assert_eq!(
                    t.scroll_info(),
                    expected,
                    "at {position:?}, minimap={minimap}"
                );
                t.follow();
                c.notify();
            });
        }
        if !minimap {
            w.draw(c).clear(c);
            w.render_to_image()
                .unwrap()
                .save(root.join("badge-output.png"))
                .unwrap();
        }
    }
    view.update(c, |a, c| {
        *a.terminal().unwrap() = original;
        c.notify();
    });
    w.draw(c).clear(c);
}

fn check_latency(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let badge = control("ssh-latency");
    let term = &view.read(c).current().unwrap().term;
    assert_eq!(badge.top(), term.rect.top() - px(6.));
    let grid = term.size();
    let position = badge.center();
    w.simulate_mouse_move(position, c);
    w.draw(c).clear(c);
    assert!(view.read(c).popup.is_none(), "hover must not open details");
    for close in ["escape", "button", "outside", "close"] {
        press(w, c, "ssh-latency");
        assert!(matches!(
            view.read(c).popup,
            Some((Popup::Connection, MenuAnchor::Button(_)))
        ));
        assert_eq!(grid, view.read(c).current().unwrap().term.size());
        match close {
            "escape" => {
                w.render_to_image()
                    .unwrap()
                    .save(root.join("connection-details.png"))
                    .unwrap();
                w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
            }
            "button" => press(w, c, "ssh-latency"),
            "outside" => click(w, c, 200., 300., MouseButton::Left, 1),
            _ => press(w, c, "关闭连接详情"),
        }
        assert!(view.read(c).popup.is_none(), "cannot close via {close}");
        assert!(view.read(c).modal.is_none());
    }
    let id = view.read(c).active;
    for shortcut in [false, true] {
        if shortcut {
            w.dispatch_keystroke(Keystroke::parse("ctrl-w").unwrap(), c);
        } else {
            press(w, c, "关闭标签页");
        }
        assert!(matches!(view.read(c).modal, Some(Modal::Close(tab)) if tab == id));
        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
        assert!(view.read(c).modal.is_none());
        assert!(view.read(c).get(id).unwrap().term.online);
    }
    // Check the cursor and alternate screen independently of ordinary output.
    for (bytes, visible) in [
        ("\x1b7\x1b[1;999H", false),
        ("\x1b8", true),
        ("\x1b[?1049h", false),
        ("\x1b[?1049l", true),
    ] {
        view.update(c, |a, c| {
            let t = a.sessions.iter_mut().find(|s| s.id == a.active).unwrap();
            t.term.write(bytes.as_bytes(), &a.prefs, a.p);
            c.notify();
        });
        w.draw(c).clear(c);
        let bounds = CONTROLS.with_borrow(|targets| targets.get("ssh-latency").copied());
        assert_eq!(bounds.is_some(), visible, "after {bytes:?}");
        if let Some(bounds) = bounds {
            assert_eq!(
                bounds.top(),
                view.read(c).current().unwrap().term.rect.top() - px(6.)
            );
        }
    }

    // A connection may drop while its details are open.
    press(w, c, "ssh-latency");
    for online in [false, true] {
        view.update(c, |a, c| {
            a.tab(a.active).unwrap().term.online = online;
            c.notify();
        });
        w.draw(c).clear(c);
        assert_eq!(
            CONTROLS.with_borrow(|targets| targets.contains_key("ssh-latency")),
            online
        );
        assert!(CONTROLS.with_borrow(|targets| !targets.contains_key("断开当前会话")));
    }
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    check_badge_scroll(view, w, c, root);
}

// Extra hosts exist only in the view. The fixture never writes their credentials,
// performs network I/O, or passes them to the SSH or MCP layers.
fn preview_hosts(template: &ConnectionInfo) -> Vec<ConnectionInfo> {
    [
        ("Orion", "dev", "orion.example.com"),
        ("Staging", "deploy", "staging.example.com"),
        ("PostgreSQL", "postgres", "10.0.1.24"),
        ("WSL Ubuntu", "jyun", "127.0.0.1"),
        ("东京节点", "ops", "tyo.example.com"),
        ("构建服务器", "runner", "build.example.com"),
        ("NAS", "admin", "192.168.1.20"),
        ("新加坡节点", "ops", "sg.example.com"),
        ("Raspberry Pi", "pi", "192.168.1.36"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, user, host))| ConnectionInfo {
        id: format!("preview-{i}"),
        name: name.into(),
        username: user.into(),
        host: host.into(),
        port: if i == 3 { 2222 } else { 22 },
        auth_method: if matches!(i, 2 | 6 | 8) {
            AuthMethod::Password
        } else {
            AuthMethod::PrivateKey
        },
        has_saved_secret: !matches!(i, 5 | 8),
        ..template.clone()
    })
    .collect()
}

fn check_help(
    view: &Entity<Rusth>,
    w: &mut Window,
    c: &mut App,
    root: &std::path::Path,
    compact: bool,
) {
    let filter = view.read(c).query.clone();
    filter.update(c, |f, c| f.set("Orion", c));
    press(w, c, "帮助");
    w.simulate_mouse_move(point(px(18.), px(92.)), c);
    w.draw(c).clear(c);
    let capture = |name: &str, w: &mut Window| {
        w.render_to_image()
            .unwrap()
            .save(root.join(format!("{name}.png")))
            .unwrap();
    };
    capture(if compact { "help-compact" } else { "help" }, w);
    press(w, c, "为什么 Ctrl+C 有时会中断命令？");
    press(w, c, "文件与目录");
    if compact {
        capture("help-files", w);
        press(w, c, "返回连接库");
    } else {
        w.dispatch_keystroke(Keystroke::parse("ctrl-f").unwrap(), c);
        let query = view.read(c).help.as_ref().unwrap().query.clone();
        assert!(query.read(c).focus_handle.is_focused(w));
        query.update(c, |f, c| f.set("Ctrl+C", c));
        w.draw(c).clear(c);
        control("help-results-4");
        capture("help-search", w);
        query.update(c, |f, c| f.set("F2", c));
        w.draw(c).clear(c);
        control("help-results-2");
        query.update(c, |f, c| f.set("F5", c));
        w.draw(c).clear(c);
        control("help-results-2");
        query.update(c, |f, c| f.set("no matching shortcut", c));
        press(w, c, "清空帮助关键词");
        assert!(query.read(c).content.is_empty());
        query.update(c, |f, c| f.set("路径", c));
        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
        assert!(query.read(c).content.is_empty());
        press(w, c, "怎样让文件面板跟随终端目录？");
        press(w, c, "性能侧栏");
        press(w, c, "为什么有些数据不可用？");
        capture("help-performance", w);
        press(w, c, "MCP 与 Agent");
        press(w, c, "勾选主机授权意味着什么？");
        capture("help-agent", w);
        press(w, c, "终端");
        view.update(c, |a, c| {
            a.prefs.theme = 3;
            c.notify();
        });
        w.draw(c).clear(c);
        capture("help-light", w);
        view.update(c, |a, c| {
            a.prefs.theme = 0;
            c.notify();
        });
        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    }
    assert!(view.read(c).help.is_none());
    w.draw(c).clear(c);
    assert_eq!(filter.read(c).content.as_ref(), "Orion");
    press(w, c, "清空搜索内容");
    view.update(c, |a, c| w.focus(&a.focus, c));
    w.draw(c).clear(c);
}

fn check_library(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let image = w.render_to_image().unwrap();
    let scale = image.width() as f32 / f32::from(w.viewport_size().width);
    for i in 0..9 {
        let tile = control(&format!("host-icon-{i}"));
        let at = |fraction: f32| {
            let x = (f32::from(tile.center().x) * scale).round() as u32;
            let y = (f32::from(tile.top() + tile.size.height * fraction) * scale).round() as u32;
            image.get_pixel(x, y)
        };
        assert_ne!(at(0.15), at(0.52), "missing landscape {i} on first draw");
    }
    // The last card owns the last registered connect target. Hovering its
    // landscape should reveal the label without shifting the button.
    let connect = control("连接");
    let pixel = |v: Pixels| (f32::from(v) * scale).round() as u32;
    let x0 = pixel(connect.left() + px(6.));
    let y0 = pixel(connect.top() + px(6.));
    let mut caption = (x0..pixel(connect.center().x))
        .flat_map(|x| (y0..pixel(connect.bottom() - px(6.))).map(move |y| (x, y)));
    let idle = image.get_pixel(x0, y0);
    assert!(caption.clone().all(|(x, y)| image.get_pixel(x, y) == idle));
    w.simulate_mouse_move(control("host-icon-8").center(), c);
    w.draw(c).clear(c);
    assert_eq!(control("连接"), connect);
    let hovered = w.render_to_image().unwrap();
    let fill = hovered.get_pixel(x0, y0);
    assert!(caption
        .clone()
        .any(|(x, y)| hovered.get_pixel(x, y) != fill));
    hovered.save(root.join("library-hover.png")).unwrap();
    w.simulate_mouse_move(point(px(18.), px(92.)), c);
    w.draw(c).clear(c);
    assert_eq!(control("连接"), connect);
    let restored = w.render_to_image().unwrap();
    assert!(caption.all(|(x, y)| restored.get_pixel(x, y) == idle));
    press(w, c, "更多连接操作");
    assert!(
        matches!(&view.read(c).popup, Some((Popup::Card(h), MenuAnchor::Button(_))) if h.name == "Raspberry Pi")
    );
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    view.update(c, |a, c| {
        a.prefs.theme = 3;
        c.notify();
    });
    w.simulate_mouse_move(control("host-icon-8").center(), c);
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("library-light.png"))
        .unwrap();
    view.update(c, |a, c| {
        a.prefs.theme = 0;
        c.notify();
    });
    check_help(view, w, c, root, false);
    press(w, c, "列表视图");
    assert!(Prefs::load(root).unwrap().library_list);
    w.render_to_image()
        .unwrap()
        .save(root.join("library-list.png"))
        .unwrap();
    press(w, c, "更多连接操作");
    assert!(
        matches!(&view.read(c).popup, Some((Popup::Card(h), MenuAnchor::Button(_))) if h.name == "Raspberry Pi")
    );
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    press(w, c, "网格视图");
    assert!(!Prefs::load(root).unwrap().library_list);
    press(w, c, "设置");
    press(w, c, "选择主题");
    w.render_to_image()
        .unwrap()
        .save(root.join("library-themes.png"))
        .unwrap();
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    press(w, c, "连接图标");
    press(w, c, "简约");
    assert!(Prefs::load(root).unwrap().simple_icons);
    press(w, c, "命令间隔");
    w.render_to_image()
        .unwrap()
        .save(root.join("settings-dark-expanded.png"))
        .unwrap();
    press(w, c, "留白");
    assert_eq!(Prefs::load(root).unwrap().divider, 3);
    press(w, c, "命令间隔");
    press(w, c, "渐淡");
    assert_eq!(Prefs::load(root).unwrap().divider, 1);
    press(w, c, "光标样式");
    press(w, c, "竖线");
    assert_eq!(Prefs::load(root).unwrap().cursor, 1);
    press(w, c, "光标样式");
    press(w, c, "方块");
    assert!(Prefs::load(root).unwrap().autocomplete);
    press(w, c, "自动补全");
    press(w, c, "停用");
    assert!(!Prefs::load(root).unwrap().autocomplete);
    press(w, c, "自动补全");
    press(w, c, "启用");
    assert!(Prefs::load(root).unwrap().autocomplete);
    let undo = view.read(c).prefs.undo;
    press(w, c, "延长撤销时间");
    assert_eq!(Prefs::load(root).unwrap().undo, undo + 1);
    press(w, c, "缩短撤销时间");
    assert_eq!(Prefs::load(root).unwrap().undo, undo);
    w.render_to_image()
        .unwrap()
        .save(root.join("completion-settings.png"))
        .unwrap();
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("library-simple.png"))
        .unwrap();
    press(w, c, "设置");
    press(w, c, "连接图标");
    press(w, c, "像素风景");
    assert!(!Prefs::load(root).unwrap().simple_icons);
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    press(w, c, "new-connection");
    assert!(matches!(view.read(c).modal, Some(Modal::Form(None))));
    press(w, c, "OpenSSH 私钥");
    assert!(view.read(c).key);
    w.render_to_image()
        .unwrap()
        .save(root.join("form-key.png"))
        .unwrap();
    for (key, index) in [
        ("tab", 1),
        ("tab", 2),
        ("tab", 5),
        ("tab", 3),
        ("shift-tab", 5),
    ] {
        w.dispatch_keystroke(Keystroke::parse(key).unwrap(), c);
        assert!(view.read(c).fields[index]
            .read(c)
            .focus_handle
            .is_focused(w));
    }
    press(w, c, "密码");
    assert!(view.read(c).fields[3].read(c).focus_handle.is_focused(w));
    press(w, c, "保存");
    assert!(view.read(c).fields[1].read(c).focus_handle.is_focused(w));
    view.update(c, |a, c| {
        a.fields[1].update(c, |f, c| f.set("host.example.com", c))
    });
    press(w, c, "保存");
    assert!(view.read(c).fields[3].read(c).focus_handle.is_focused(w));
    press(w, c, "取消");
    assert!(view.read(c).modal.is_none());

    // Switching methods must not silently discard a saved credential.
    view.update(c, |a, c| {
        a.show(Modal::Form(Some(a.connections[0].id.clone())), w, c)
    });
    assert!(view.read(c).matching_login().is_some());
    press(w, c, "密码");
    assert!(view.read(c).matching_login().is_none());
    press(w, c, "保存");
    assert!(view.read(c).form_error.contains("原有凭据"));
    assert!(!view.read(c).saving);
    press(w, c, "取消");

    view.update(c, |a, c| {
        a.query.update(c, |f, c| f.set("no matching host", c));
        c.notify();
    });
    press(w, c, "清空搜索");
    assert!(view.read(c).query.read(c).content.is_empty());
    view.update(c, |a, c| {
        a.connections = vec![a.sessions[0].c.clone()];
        w.focus(&a.focus, c);
        c.notify();
    });
    w.draw(c).clear(c);
}

fn check_compact_library(
    view: &Entity<Rusth>,
    w: &mut Window,
    c: &mut App,
    root: &std::path::Path,
) {
    let reduced = c.reduce_motion();
    c.set_reduce_motion(true);
    let session = view.update(c, |a, c| {
        let id = a.active;
        a.select(0, w, c);
        a.connections = preview_hosts(&a.sessions[0].c);
        a.connections[1].name = "集成测试 · ".repeat(16);
        a.connections[1].host = format!("{}.example.com", "long-address".repeat(5));
        id
    });
    w.simulate_mouse_move(point(px(18.), px(92.)), c);
    w.draw(c).clear(c);
    let left = control("host-icon-0");
    let right = control("host-icon-1");
    assert_eq!(left.top(), right.top());
    assert_eq!(left.left(), control("host-icon-2").left());
    assert!(right.right() < w.viewport_size().width);
    w.render_to_image()
        .unwrap()
        .save(root.join("library-compact.png"))
        .unwrap();
    let location = control("location");
    let scroll = view.read(c).vault_scroll.clone();
    scroll.set_offset(point(px(0.), -scroll.max_offset().y));
    w.draw(c).clear(c);
    assert!(scroll.offset().y < px(0.));
    assert_eq!(control("location"), location);
    assert!(control("连接").bottom() < location.top());
    w.render_to_image()
        .unwrap()
        .save(root.join("library-scrolled.png"))
        .unwrap();
    scroll.set_offset(Point::default());
    w.draw(c).clear(c);
    check_help(view, w, c, root, true);
    press(w, c, "列表视图");
    assert_eq!(control("host-icon-0").left(), control("host-icon-1").left());
    w.render_to_image()
        .unwrap()
        .save(root.join("list-compact.png"))
        .unwrap();
    press(w, c, "网格视图");
    press(w, c, "new-connection");
    press(w, c, "OpenSSH 私钥");
    view.update(c, |a, c| {
        a.fields[2].update(c, |f, c| f.set("65536", c));
        c.notify();
    });
    press(w, c, "保存");
    assert!(view.read(c).form_error.contains("端口"));
    assert!(view.read(c).fields[2].read(c).focus_handle.is_focused(w));
    assert!(control("仅检测").bottom() + px(19.) < control("保存").top() - px(32.));
    assert!(control("保存").bottom() < w.viewport_size().height);
    w.render_to_image()
        .unwrap()
        .save(root.join("form-error.png"))
        .unwrap();
    press(w, c, "取消");
    view.update(c, |a, c| {
        a.connections = vec![a.sessions[0].c.clone()];
        a.select(session, w, c);
    });
    c.set_reduce_motion(reduced);
    w.draw(c).clear(c);
}

fn check_window_controls(w: &Window) {
    let side = w.pixel_snap(px(views::TITLE_BAR_HEIGHT));
    let mut right = w.pixel_snap(w.viewport_size().width);
    for id in ["关闭窗口", "最大化或还原", "最小化"] {
        let button = control(id);
        assert_eq!(button.size, size(side, side), "{id}");
        assert_eq!(button.top(), px(0.), "{id}");
        assert_eq!(button.right(), right, "{id}");
        right = button.left();
    }
}

fn check_tab_hover(view: &Entity<Rusth>, w: &mut Window, c: &mut App) {
    // Hovering a background tab keeps the active tab filled, with no underline.
    let tabs = &view.read(c).tab_scroll;
    let tab = tabs.bounds_for_item(0).unwrap() + tabs.offset();
    let active = tabs.bounds_for_item(1).unwrap() + tabs.offset();
    w.simulate_mouse_move(tab.center(), c);
    w.draw(c).clear(c);
    let image = w.render_to_image().unwrap();
    let scale = image.width() as f32 / f32::from(w.viewport_size().width);
    let pixel = |x: Pixels| (f32::from(x) * scale).round() as u32;
    let (left, right, y) = (pixel(tab.left()), pixel(tab.right()), pixel(tab.center().y));
    let hover = image.get_pixel(pixel(tab.left() + px(11.)), y);
    assert_ne!(hover, image.get_pixel(0, y));
    let outside = |x: &u32| image.get_pixel(*x, y) != hover;
    let before = (left..right).take_while(outside).count();
    let after = (left..right).rev().take_while(outside).count();
    assert!(
        before > 0 && before.abs_diff(after) <= 1,
        "Unequal tab hover margins: {before} vs {after}"
    );
    let active_fill = view.read(c).p.term.to_be_bytes();
    let center = pixel(active.center().x);
    let bar = image.get_pixel(0, y);
    let top = pixel(w.pixel_snap(px(6.)));
    assert_eq!(image.get_pixel(center, top - 1), bar);
    for y in [top, pixel(active.bottom()) - 1, pixel(active.bottom())] {
        assert_eq!(image.get_pixel(center, y).0[..3], active_fill[1..]);
    }
    assert_ne!(hover.0[..3], active_fill[1..]);
    for edge in [active.left() + px(5.), active.right() - px(5.)] {
        assert_eq!(
            image.get_pixel(pixel(edge), pixel(active.bottom()) - 1).0[..3],
            active_fill[1..]
        );
    }
    let dot = control(&format!("tab-dot-{}", view.read(c).active));
    assert!(pixel(dot.center().y).abs_diff(y) <= 1);
}

fn check_tab_scroll(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let original_width = view.read(c).prefs.sidebar_width();
    let reduced = c.reduce_motion();
    c.set_reduce_motion(true);
    let names = view.update(c, |a, c| {
        let names = a
            .sessions
            .iter_mut()
            .map(|s| {
                std::mem::replace(
                    &mut s.c.name,
                    "长名称测试 · 开发环境 · 新加坡数据同步服务".into(),
                )
            })
            .collect::<Vec<_>>();
        a.select(a.sessions[1].id, w, c);
        names
    });
    let tabs = view.read(c).tab_scroll.clone();
    let capture_arrows = |w: &Window, name: &str, left: bool, right: bool| {
        let image = w.render_to_image().unwrap();
        image.save(root.join(format!("tabs-{name}.png"))).unwrap();
        let scale = image.width() as f32 / f32::from(w.viewport_size().width);
        let pixel = |x: Pixels| (f32::from(x) * scale).round() as u32;
        let bg = image.get_pixel(0, 0);
        let contrast = |id| {
            let center = control(id).center();
            let color = image.get_pixel(pixel(center.x), pixel(center.y));
            (0..3)
                .map(|i| u32::from(color[i].abs_diff(bg[i])))
                .sum::<u32>()
        };
        let l = contrast("向左滚动标签页");
        let r = contrast("向右滚动标签页");
        assert!(l > 0 && r > 0);
        assert_eq!((l * 2 > r, r * 2 > l), (left, right), "{name}: {l}, {r}");
    };
    let visible = |index| {
        let item = tabs.bounds_for_item(index).unwrap() + tabs.offset();
        item.left() >= tabs.bounds().left() - px(0.1)
            && item.right() <= tabs.bounds().right() + px(0.1)
    };
    let resize = |width, w: &mut Window, c: &mut App| {
        view.update(c, |a, c| {
            a.prefs.resize_sidebar(width);
            c.notify();
        });
        w.draw(c).clear(c);
        check_window_controls(w);
    };
    let add_tabs = |count, c: &mut App| {
        // Only the original two sessions need a real SSH connection.
        view.update(c, |a, c| {
            while a.sessions.len() < count {
                a.serial += 1;
                let mut tab = Session::new(a.serial, a.sessions[0].c.clone(), None);
                tab.term.online = true;
                a.sessions.push(tab);
            }
            c.notify();
        });
    };
    resize(288., w, c);
    let wide = tabs.bounds_for_item(0).unwrap().size.width;
    resize(480., w, c);
    assert!(tabs.bounds_for_item(0).unwrap().size.width < wide);
    assert!(visible(0) && visible(1));
    assert_eq!(tabs.max_offset().x, px(0.));
    w.render_to_image()
        .unwrap()
        .save(root.join("tabs-resized.png"))
        .unwrap();

    add_tabs(4, c);
    for (width, vault, logo, arrows, name) in [
        (288., true, true, false, "compressed"),
        (360., false, true, false, "no-vault"),
        (448., false, false, false, "no-logo"),
        (535., false, false, true, "overflow"),
    ] {
        resize(width, w, c);
        let shown = |name: &str| CONTROLS.with_borrow(|v| v.contains_key(name));
        assert_eq!(shown("vault"), vault, "sidebar {width}");
        assert_eq!(shown("关于 Rusth"), logo);
        assert_eq!(shown("向左滚动标签页"), arrows);
        assert_eq!(shown("向右滚动标签页"), arrows);
        assert_eq!(tabs.max_offset().x > px(0.), arrows);
        assert!(visible(1));
        if arrows {
            capture_arrows(w, name, false, true);
        } else {
            assert!(visible(0) && visible(3));
            w.render_to_image()
                .unwrap()
                .save(root.join(format!("tabs-{name}.png")))
                .unwrap();
        }
    }
    add_tabs(10, c);
    let active = view.read(c).active;
    press(w, c, "向左滚动标签页");
    assert_eq!(tabs.offset().x, px(0.));
    press(w, c, "向右滚动标签页");
    let scrolled = tabs.offset().x;
    assert!(scrolled < px(0.) && visible(3));
    capture_arrows(w, "middle", true, true);
    w.draw(c).clear(c);
    assert_eq!(tabs.offset().x, scrolled);
    press(w, c, "向左滚动标签页");
    assert!(visible(0));
    let position = tabs.bounds().center();
    w.simulate_mouse_move(position, c);
    w.draw(c).clear(c);
    w.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Lines(point(0., -3.)),
            ..Default::default()
        }),
        c,
    );
    w.draw(c).clear(c);
    assert!(tabs.offset().x < px(0.));
    for _ in 0..10 {
        press(w, c, "向右滚动标签页");
    }
    assert!(visible(9) && !visible(0));
    assert_eq!(view.read(c).active, active);
    capture_arrows(w, "scroll-1", true, false);

    press(w, c, "设置");
    press(w, c, "关于 Rusth");
    assert!(matches!(view.read(c).modal, Some(Modal::About { .. })));
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    press(w, c, "添加连接或会话");
    press(w, c, "打开连接库");
    assert_eq!(view.read(c).active, 0);
    w.dispatch_keystroke(Keystroke::parse("ctrl-tab").unwrap(), c);
    w.draw(c).clear(c);
    assert!(visible(0));
    capture_arrows(w, "scroll-0", false, true);
    for _ in 0..2 {
        w.dispatch_keystroke(Keystroke::parse("ctrl-shift-tab").unwrap(), c);
        w.draw(c).clear(c);
    }
    assert_eq!(view.read(c).active, view.read(c).sessions[9].id);
    for width in [288., 480., 535.] {
        resize(width, w, c);
        assert!(visible(9));
    }
    // Closing from the right edge restores the fixed items in reverse order.
    resize(448., w, c);
    for count in (2..10).rev() {
        let last = tabs.bounds_for_item(count).unwrap() + tabs.offset();
        view.update(c, |a, _| a.sessions[count].term.online = false);
        click_modified(
            w,
            c,
            last.center(),
            MouseButton::Middle,
            1,
            Modifiers::default(),
        );
        w.draw(c).clear(c);
        let a = view.read(c);
        assert_eq!(a.sessions.len(), count);
        assert_eq!(a.active, a.sessions[count - 1].id);
        assert!(visible(count - 1));
        assert_eq!(a.tab_layout.scrolling, count >= 5);
        assert_eq!(a.tab_layout.logo, count <= 3);
        assert_eq!(a.tab_layout.vault, count == 2);
    }
    // Short titles keep their natural width. Changing the font weight on
    // selection must not move any label, separator or close button.
    add_tabs(4, c);
    view.update(c, |a, c| {
        a.sessions[0].c.name = "DB".into();
        a.sessions[2].c.name = "测试".into();
        a.sessions[3].c.name = "API".into();
        c.notify();
    });
    resize(330., w, c);
    assert!(view.read(c).tab_layout.vault);
    let bounds = || {
        (0..4)
            .map(|i| tabs.bounds_for_item(i).unwrap())
            .collect::<Vec<_>>()
    };
    let before = bounds();
    assert!(before[0].size.width < before[1].size.width);
    click_modified(
        w,
        c,
        before[0].center(),
        MouseButton::Left,
        1,
        Modifiers::default(),
    );
    w.draw(c).clear(c);
    assert_eq!(view.read(c).active, view.read(c).sessions[0].id);
    assert_eq!(bounds(), before);
    w.render_to_image()
        .unwrap()
        .save(root.join("tabs-mixed.png"))
        .unwrap();
    view.update(c, |a, c| {
        a.sessions.truncate(2);
        a.prefs.resize_sidebar(original_width);
        for (s, name) in a.sessions.iter_mut().zip(names) {
            s.c.name = name;
        }
        a.select(a.sessions[0].id, w, c);
    });
    c.set_reduce_motion(reduced);
    w.draw(c).clear(c);
    assert_eq!(tabs.max_offset().x, px(0.));
    assert_eq!(tabs.offset().x, px(0.));
    assert!(visible(0) && visible(1));
}

fn check_performance(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    use rusth_core::performance::{Cpu, Disk, Gpu, Memory, ProbeError, Snapshot};
    let gb = 1 << 30;
    let reduced = c.reduce_motion();
    c.set_reduce_motion(true);
    let original = view.read(c).prefs.clone();
    let id = view.read(c).active;
    let original_visible = view.read(c).window_visible;
    // Draw known values at both sidebar limits without running any remote probes.
    view.update(c, |a, c| {
        a.window_visible = false;
        let t = a.tab(id).unwrap();
        t.term.hover = None;
        t.performance.update(Snapshot {
            os: "Ubuntu 24.04".into(),
            cpu: Cpu {
                model: "AMD Ryzen 9 7950X".into(),
                cores: Some(16),
                logical: false,
                temperature: Some(53.),
                mhz: Some(3820),
                usage: Some(37.),
            },
            memory: Memory {
                kind: "DDR5".into(),
                total: Some(64 * gb),
                available: Some(25 * gb),
                speed: Some("5600 MT/s".into()),
                swap_total: Some(8 * gb),
                swap_free: Some(7 * gb),
            },
            gpus: [72., 19.]
                .into_iter()
                .enumerate()
                .map(|(i, u)| Gpu {
                    id: i.to_string(),
                    model: "NVIDIA GeForce RTX 4090".into(),
                    usage: Some(u),
                    temperature: Some(if i == 0 { 68. } else { 46. }),
                    vram_used: Some(if i == 0 { 168 * gb / 10 } else { 43 * gb / 10 }),
                    vram_total: Some(24 * gb),
                })
                .collect(),
            disks: [("/", 412, 931), ("/data", 1248, 1863)]
                .into_iter()
                .enumerate()
                .map(|(i, (mount, used, total))| Disk {
                    device: format!("nvme{i}n1"),
                    mounts: vec![mount.into()],
                    ssd: true,
                    total: total * gb,
                    used: used * gb,
                    read_per_sec: Some(124 * gb / 1024),
                    write_per_sec: Some(38 * gb / 1024),
                    healthy: (i == 0).then_some(true),
                })
                .collect(),
        });
        c.notify();
    });
    let tabs = || ["文件", "命令", "性能"].map(control);
    let check_metadata = || {
        let [user, os, time] =
            ["performance-user", "performance-os", "performance-time"].map(control);
        assert!(user.right() < os.left() && os.right() < time.left());
        assert!(
            user.size.width >= px(44.) && os.size.width >= px(70.) && time.size.width >= px(68.)
        );
        assert!((user.center().y - os.center().y).abs() <= px(1.));
        assert!((time.center().y - os.center().y).abs() <= px(1.));
        let toolbar_bottom = control("性能").bottom() + px(3.);
        let cards_top = control("device-0").top();
        assert!((os.center().y - (toolbar_bottom + cards_top) * 0.5).abs() <= px(1.));
        [user, os, time]
    };
    let stationary = tabs();
    press(w, c, "命令");
    assert_eq!(tabs(), stationary);
    press(w, c, "搜索");
    assert!(view.read(c).filter_open);
    press(w, c, "性能");
    assert_eq!(tabs(), stationary);
    assert!(!view.read(c).filter_open);
    assert_eq!(
        Prefs::load(root).unwrap().sidebar_view,
        SidebarView::Performance
    );
    for (theme, width) in [(0, 360.), (1, 338.), (2, 337.), (3, 288.), (4, 620.)] {
        view.update(c, |a, c| {
            a.prefs.theme = theme;
            a.prefs.resize_sidebar(width);
            c.notify();
        });
        w.draw(c).clear(c);
        press(w, c, "device-2");
        let gpu = control("device-2");
        let ram = control("device-1");
        let side = control("性能");
        let pause = control("暂停采样");
        assert!(gpu.right() < ram.left() && ram.bottom() < gpu.top());
        assert!(side.right() < pause.left());
        let [user, os, time] = check_metadata();
        assert!((os.center().x - (user.left() + time.right()) * 0.5).abs() <= px(1.));
        for index in [0, 2, 3] {
            let card = control(&format!("device-{index}"));
            let temp = control(&format!("device-temp-{index}"));
            let inset = if width <= 303. {
                7.
            } else if width <= 339. {
                9.
            } else {
                12.
            };
            assert!((card.right() - temp.right() - px(inset)).abs() <= px(1.));
            assert!(temp.top() > card.center().y && temp.bottom() <= card.bottom());
        }
        assert_eq!(view.read(c).current().unwrap().performance.selected, 2);
        w.simulate_mouse_move(ram.center(), c);
        w.draw(c).clear(c);
        let image = w.render_to_image().unwrap();
        let p = view.read(c).p;
        let scale = image.width() as f32 / f32::from(w.viewport_size().width);
        let pixel = |v: Pixels| (f32::from(v) * scale).round() as u32;
        let color = |ctrl: Bounds<Pixels>, x: f32, y: f32| {
            let pt = ctrl.origin + point(px(x), px(y));
            image.get_pixel(pixel(pt.x), pixel(pt.y)).0
        };
        assert_eq!(color(pause, 5., 14.)[..3], p.sidebar_bg.to_be_bytes()[1..]);
        assert_eq!(color(side, 15., 3.)[..3], p.hover.to_be_bytes()[1..]);
        assert_eq!(color(gpu, 10., 5.)[..3], p.hover.to_be_bytes()[1..]);
        // The entire gap below the metadata is clear, including the old rule.
        for y in 2..13 {
            let pt = point(os.center().x, os.bottom() + px(y as f32));
            assert_eq!(
                image.get_pixel(pixel(pt.x), pixel(pt.y)).0[..3],
                p.sidebar_bg.to_be_bytes()[1..]
            );
        }
        let hover = controls::sidebar_hover(p);
        assert!(color(ram, 10., 5.)[..3]
            .iter()
            .zip([hover.r, hover.g, hover.b])
            .all(|(&n, v)| n.abs_diff((v * 255.).round() as u8) <= 1));
        assert!(
            (11..=22).any(|x| color(pause, x as f32, 14.)[..3] != p.sidebar_bg.to_be_bytes()[1..]),
            "pause icon must be drawn"
        );
        image
            .save(root.join(format!("performance-{theme}.png")))
            .unwrap();
        if theme == 0 || theme == 3 {
            let positions = tabs();
            press(w, c, "文件");
            assert_eq!(tabs(), positions);
            let file_tools = ["搜索", "刷新 · F5", "更多远程文件操作"].map(control);
            assert!(control("性能").right() < file_tools[0].left());
            w.simulate_mouse_move(control("命令").center(), c);
            w.draw(c).clear(c);
            let files = w.render_to_image().unwrap();
            for tool in file_tools {
                let pt = tool.origin + point(px(5.), px(14.));
                assert_eq!(
                    files.get_pixel(pixel(pt.x), pixel(pt.y)).0[..3],
                    p.sidebar_bg.to_be_bytes()[1..]
                );
            }
            let pt = control("命令").origin + point(px(15.), px(3.));
            assert_eq!(
                files.get_pixel(pixel(pt.x), pixel(pt.y)).0[..3],
                color(ram, 10., 5.)[..3]
            );
            files
                .save(root.join(format!("sidebar-files-{theme}.png")))
                .unwrap();
            press(w, c, "命令");
            assert_eq!(tabs(), positions);
            assert!(control("性能").right() < control("搜索").left());
            press(w, c, "性能");
            assert_eq!(tabs(), positions);
        }
    }
    for (index, name) in [(4, "ssd"), (5, "unknown")] {
        press(w, c, &format!("device-{index}"));
        w.render_to_image()
            .unwrap()
            .save(root.join(format!("performance-{name}.png")))
            .unwrap();
    }
    w.dispatch_keystroke(Keystroke::parse("delete").unwrap(), c);
    assert!(view.read(c).modal.is_none() && view.read(c).current().unwrap().inspecting.is_none());
    w.dispatch_keystroke(Keystroke::parse("space").unwrap(), c);
    assert!(view.read(c).current().unwrap().performance.paused);
    w.dispatch_keystroke(Keystroke::parse("space").unwrap(), c);
    assert!(!view.read(c).current().unwrap().performance.paused);
    w.dispatch_keystroke(Keystroke::parse("up").unwrap(), c);
    assert_eq!(view.read(c).current().unwrap().performance.selected, 3);
    // Keep all three entries visible with long labels at the minimum width.
    let username = view.update(c, |a, c| {
        a.prefs.resize_sidebar(288.);
        a.prefs.theme = 0;
        let t = a.tab(id).unwrap();
        let old = std::mem::replace(&mut t.c.username, "administration-production".into());
        t.performance = Default::default();
        t.performance.update(Snapshot {
            os: "Debian GNU/Linux 12 (bookworm)".into(),
            cpu: Cpu {
                cores: Some(128),
                logical: true,
                ..Default::default()
            },
            gpus: vec![Gpu {
                vram_used: Some(1895 * gb / 2048),
                vram_total: Some(24 * gb),
                temperature: Some(101.),
                ..Default::default()
            }],
            disks: vec![Disk {
                device: "nvme0n1".into(),
                mounts: vec!["/data".into()],
                ssd: true,
                total: 1863 * gb,
                used: 943 * gb,
                ..Default::default()
            }],
            ..Default::default()
        });
        c.notify();
        old
    });
    press(w, c, "暂停采样");
    let [user, _, time] = check_metadata();
    assert!((time.right() - user.left() - px(264.)).abs() <= px(1.));
    w.render_to_image()
        .unwrap()
        .save(root.join("performance-narrow-paused.png"))
        .unwrap();
    // Exercise a grid taller than the viewport and the two-digit GPU label
    // at the minimum sidebar width. The selected details must be reachable.
    view.update(c, |a, c| {
        let t = a.tab(id).unwrap();
        t.c.username = username;
        let state = &mut t.performance;
        *state = Default::default();
        state.update(Snapshot {
            os: "Linux".into(),
            gpus: (0..20)
                .map(|i| Gpu {
                    id: i.to_string(),
                    model: format!("Example graphics processor with a long model name {i}"),
                    usage: Some(100.),
                    vram_used: Some(64 * gb),
                    vram_total: Some(64 * gb),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        c.notify();
    });
    w.draw(c).clear(c);
    assert!(
        control("device-21").top() > w.viewport_size().height,
        "first {:?}, last {:?}, viewport {:?}",
        control("device-0"),
        control("device-21"),
        w.viewport_size()
    );
    press(w, c, "device-5");
    w.draw(c).clear(c);
    assert!(control("device-21").bottom() < w.viewport_size().height - px(120.));
    press(w, c, "device-21");
    assert_eq!(view.read(c).current().unwrap().performance.selected, 21);
    w.render_to_image()
        .unwrap()
        .save(root.join("performance-many.png"))
        .unwrap();
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    assert!(view.read(c).focus.is_focused(w));
    view.update(c, |a, c| {
        a.prefs = original;
        a.prefs.sidebar_view = SidebarView::Performance;
        a.window_visible = original_visible;
        let state = &mut a.tab(id).unwrap().performance;
        *state = Default::default();
        state.error = Some(ProbeError::Unsupported);
        c.notify();
    });
    w.draw(c).clear(c);
    w.render_to_image()
        .unwrap()
        .save(root.join("performance-unavailable.png"))
        .unwrap();
    press(w, c, "文件");
    view.update(c, |a, c| {
        a.tab(id).unwrap().performance = Default::default();
        w.focus(&a.focus, c);
        c.notify();
    });
    c.set_reduce_motion(reduced);
    w.draw(c).clear(c);
}

fn check_sidebar(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let first = view.read(c).sessions[0].id;
    let second = view.read(c).sessions[1].id;
    let x = f32::from(control("收起侧栏 · Ctrl+B").center().x);
    let snapshot = |open: bool, w: &mut Window, c: &mut App| {
        w.simulate_mouse_move(point(px(460.), px(300.)), c);
        w.draw(c).clear(c);
        let a = view.read(c);
        assert_eq!(a.prefs.sidebar, open);
        assert_eq!(Prefs::load(root).unwrap().sidebar, open);
        let image = w.render_to_image().unwrap();
        let scale = image.width() as f32 / f32::from(w.viewport_size().width);
        let pixel = |n: f32| (n * scale).round() as u32;
        let middle = pixel(views::TITLE_BAR_HEIGHT / 2.);
        let bar = image.get_pixel(0, middle);
        let t = &a.current().unwrap().term;
        let term_right = w.viewport_size().width
            - if open {
                px(a.prefs.sidebar_width())
            } else {
                px(0.)
            };
        let map_width = if t.markers.len() > 2 && !t.alt() {
            px(26.)
        } else {
            px(0.)
        };
        assert_eq!(t.rect.left(), px(20.));
        assert_eq!(term_right - t.rect.right(), px(20.) + map_width);
        assert_eq!(t.rect.top(), px(views::TITLE_BAR_HEIGHT + 14.));
        assert_eq!(w.viewport_size().height - t.rect.bottom(), px(14.));
        let edge = pixel(f32::from(term_right)) - 1;
        let term = image.get_pixel(edge, image.height() - 1);
        assert_ne!(term, bar);
        let top_right = image.get_pixel(edge, pixel(views::TITLE_BAR_HEIGHT) + 1);
        let sidebar = image.get_pixel(image.width() - 1, image.height() - 1);
        assert_eq!(top_right, if open { sidebar } else { term });
        assert_eq!(image.get_pixel(0, pixel(views::TITLE_BAR_HEIGHT) + 1), term);
        if !open {
            image.save(root.join("sidebar-closed.png")).unwrap();
        }
        // Both states keep the same outline. Only the collapsed icon has a left chevron.
        assert_eq!(
            image.get_pixel(pixel(x), pixel(views::TITLE_BAR_HEIGHT / 2. - 11.)),
            bar
        );
        let ink = |range: Range<u32>| range.filter(|&x| image.get_pixel(x, middle) != bar).count();
        let left = ink(pixel(x - 9.)..pixel(x));
        let right = ink(pixel(x)..pixel(x + 9.));
        (t.rect.size.width + map_width, left, right)
    };
    press(w, c, "收起侧栏 · Ctrl+B");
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
            click(w, c, 755., 185., MouseButton::Left, 2);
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
                            press(w, c, "取消操作");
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
    for (x, y, index) in [(755., 249., 2), (890., 185., 0)] {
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
    // The terminal extends to the bottom, with a quiet margin outside the grid.
    click(w, c, 435., 628., MouseButton::Right, 1);
    assert!(view.read(c).popup.is_none());

    click(w, c, 110., 300., MouseButton::Right, 1);
    click(w, c, 755., 249., MouseButton::Left, 1);
    let a = view.read(c);
    assert!(a.popup.is_none());
    assert_eq!(a.current().unwrap().selection.cursor, Some(0));
}

fn check_path_dropdown(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let host = view.read(c).current().unwrap().host().to_lowercase();
    let path = view.read(c).current().unwrap().path.clone();
    let width = view.read(c).prefs.sidebar_width();
    view.update(c, |a, c| {
        a.prefs.resize_sidebar(288.);
        a.tab(a.active).unwrap().path =
            "/srv/production/services/项目归档/nebula/releases/current".into();
        c.notify();
    });
    w.draw(c).clear(c);
    assert!(control("crumb-7").size.width > px(40.));
    w.render_to_image()
        .unwrap()
        .save(root.join("path-narrow.png"))
        .unwrap();
    press(w, c, "展开上级目录");
    assert!(matches!(view.read(c).popup, Some((Popup::Ancestors(_), _))));
    let item = control("/srv/production/services/项目归档");
    assert!(item.left() >= w.viewport_size().width - px(288.));
    assert!(CONTROLS
        .with_borrow(|v| !v.contains_key("/srv/production/services/项目归档/nebula/releases")));
    w.render_to_image()
        .unwrap()
        .save(root.join("path-ancestors.png"))
        .unwrap();
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    view.update(c, |a, c| {
        assert!(a.popup.is_none());
        a.prefs.resize_sidebar(width);
        a.tab(a.active).unwrap().path = path.clone();
        c.notify();
    });
    w.draw(c).clear(c);
    let saved = |c: &App| {
        view.read(c)
            .prefs
            .favorites
            .get(&host)
            .is_some_and(|v| v.contains(&path))
    };
    click(w, c, 800., 111., MouseButton::Left, 1);
    assert!(view.read(c).editing_path && !saved(c));
    // Even without any saved paths, the current directory has its own toggle.
    press(w, c, "toggle-favorite-0");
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
    press(w, c, "toggle-favorite-0");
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
    press(w, c, "toggle-favorite-0");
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
    press(w, c, "toggle-favorite-1");
    let a = view.read(c);
    assert_eq!(a.prefs.favorites[&host], ["/missing"]);
    assert!(a.editing_path && a.current().unwrap().listing.is_none());
    assert_eq!(a.current().unwrap().path, "/missing");
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
}

// Measure the painted fill, not just the layout or the reported byte count.
pub(super) fn task_fraction(w: &Window, color: u32) -> Option<f32> {
    let bar = CONTROLS.with_borrow(|v| v.get("task-track").copied())?;
    assert!(bar.left() > w.viewport_size().width * 0.5);
    let image = w.render_to_image().unwrap();
    let scale = image.width() as f32 / f32::from(w.viewport_size().width);
    let pixel = |v: Pixels| (f32::from(v) * scale).round() as u32;
    let y = pixel(bar.center().y);
    let range = pixel(bar.left())..pixel(bar.right());
    let width = range.len();
    assert!(width > 80);
    let rgb = color.to_be_bytes();
    let filled = range
        .filter(|&x| {
            image.get_pixel(x, y).0[..3]
                .iter()
                .zip(&rgb[1..])
                .all(|(&a, &b)| a.abs_diff(b) <= 3)
        })
        .count();
    Some(filled as f32 / width as f32)
}

fn check_status_dot(w: &Window, id: Id, color: u32) {
    let image = w.render_to_image().unwrap();
    let scale = image.width() as f32 / f32::from(w.viewport_size().width);
    let pixel = |v: Pixels| (f32::from(v) * scale).round() as u32;
    let at = control(&format!("tab-dot-{id}")).center();
    assert_eq!(
        image.get_pixel(pixel(at.x), pixel(at.y)).0[..3],
        color.to_be_bytes()[1..]
    );
    // Connecting and disconnected sessions must leave the terminal edge untouched.
    assert!((pixel(px(views::TITLE_BAR_HEIGHT + 1.))..image.height())
        .all(|y| image.get_pixel(1, y) == image.get_pixel(pixel(px(9.)), y)));
}

fn check_activity(view: &Entity<Rusth>, w: &mut Window, c: &mut App, root: &std::path::Path) {
    let reduced = c.reduce_motion();
    c.set_reduce_motion(true);
    let id = view.read(c).active;
    let p = view.read(c).p;
    for (connecting, retry, color) in [
        (true, false, p.info),
        (true, true, p.warn),
        (false, false, p.accent),
    ] {
        view.update(c, |a, c| {
            let t = a.tab(id).unwrap();
            t.term.online = !connecting;
            t.reconnecting = retry;
            c.notify();
        });
        w.draw(c).clear(c);
        check_status_dot(w, id, color);
    }

    assert!(CONTROLS.with_borrow(|v| !v.contains_key("task-center")));
    view.update(c, |a, c| {
        a.tab(id).unwrap().job = Some(RunningJob::new(Job::Mkdir("/example".into())));
        c.notify();
    });
    w.draw(c).clear(c);
    assert!(CONTROLS.with_borrow(|v| !v.contains_key("task-center")));
    view.update(c, |a, _| a.tab(id).unwrap().job = None);
    // Draw known byte counts without depending on loopback transfer speed.
    for (op, verb, percent, file) in [
        (Job::Upload(vec![]), "上传", 36, "upload"),
        (Job::Download(vec![]), "下载", 68, "download"),
    ] {
        view.update(c, |a, c| {
            let t = a.tab(id).unwrap();
            assert!(t.job.is_none());
            t.job = Some(RunningJob::new(op));
            c.notify();
        });
        w.draw(c).clear(c);
        assert!(
            CONTROLS.with_borrow(|v| !v.contains_key("task-center") && v.contains_key("取消操作"))
        );
        assert!(task_fraction(w, p.accent).is_none());
        view.update(c, |a, c| {
            a.receive(
                Msg::Progress(
                    id,
                    format!("{verb} 1/2 · {percent}%  nebula.tar.gz"),
                    Some(percent),
                ),
                w,
                c,
            );
            c.notify();
        });
        w.draw(c).clear(c);
        let fraction = task_fraction(w, p.accent).unwrap();
        assert!(
            (fraction - percent as f32 / 100.).abs() < 0.02,
            "{file} fill = {fraction}"
        );
        check_status_dot(w, id, p.accent);
        w.render_to_image()
            .unwrap()
            .save(root.join(format!("{file}.png")))
            .unwrap();
        // An updated target starts at the last drawn fill. Disabling motion
        // must immediately finish interpolation, even in a hidden test window.
        c.set_reduce_motion(false);
        view.update(c, |a, c| {
            a.receive(
                Msg::Progress(id, format!("{verb} 2/2 · 90%"), Some(90)),
                w,
                c,
            );
            c.notify();
        });
        w.draw(c).clear(c);
        assert_eq!(task_fraction(w, p.accent), Some(fraction));
        c.set_reduce_motion(true);
        w.refresh();
        w.draw(c).clear(c);
        assert!((task_fraction(w, p.accent).unwrap() - 0.9).abs() < 0.02);
        view.update(c, |a, c| {
            a.tab(id).unwrap().job = None;
            c.notify();
        });
    }
    w.draw(c).clear(c);
    assert!(CONTROLS.with_borrow(|v| !v.contains_key("task-center")));
    check_transfer_failure(view, w, c, root);
    c.set_reduce_motion(reduced);
    w.draw(c).clear(c);
}

fn check_transfer_failure(
    view: &Entity<Rusth>,
    w: &mut Window,
    c: &mut App,
    root: &std::path::Path,
) {
    let id = view.read(c).active;
    let local = root.join("retry-existing.txt");
    std::fs::write(&local, b"keep").unwrap();
    let op = Job::Download(vec![DownloadItem {
        local_path: local.to_string_lossy().into_owned(),
        remote_path: "/nebula.tar.gz".into(),
        overwrite: false,
    }]);
    let finish = |result, w: &mut Window, c: &mut App| {
        view.update(c, |a, c| {
            let t = a.tab(id).unwrap();
            t.retire_retries(&op);
            t.job = Some(RunningJob::new(op.clone()));
            a.toast = None;
            a.receive(Msg::Done(id, result), w, c);
            c.notify();
        });
        w.draw(c).clear(c);
    };
    let prompt = || CONTROLS.with_borrow(|v| v.contains_key("关闭传输提示"));
    assert!(view.read(c).current().unwrap().tasks.is_empty());
    finish(Err("连接中断".into()), w, c);
    assert!(prompt() && view.read(c).toast.is_none());
    w.render_to_image()
        .unwrap()
        .save(root.join("transfer-failed.png"))
        .unwrap();
    press(w, c, "收起侧栏 · Ctrl+B");
    assert!(!prompt());
    press(w, c, "展开侧栏查看任务");
    press(w, c, "重试传输");
    assert!(matches!(
        view.read(c).modal,
        Some(Modal::Confirm(_, Job::Download(_), _))
    ));
    w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
    w.draw(c).clear(c);
    assert!(prompt());
    assert_eq!(std::fs::read(local).unwrap(), b"keep");
    press(w, c, "关闭传输提示");
    assert!(!prompt());
    press(w, c, "更多远程文件操作");
    press(w, c, "任务记录");
    assert!(CONTROLS.with_borrow(|v| v.contains_key("重试传输")));
    press(w, c, "关闭任务记录");
    assert!(!prompt());
    finish(Err("远程文件无法读取".into()), w, c);
    assert!(prompt());
    finish(Ok(Completion::Finished("下载完成".into())), w, c);
    assert!(!prompt() && matches!(view.read(c).toast, Some((_, _, false))));
    finish(Ok(Completion::Cancelled("下载已取消".into())), w, c);
    assert!(!prompt());
    assert_eq!(view.read(c).current().unwrap().tasks.len(), 4);
    view.update(c, |a, _| a.toast = None);
    press(w, c, "更多远程文件操作");
    press(w, c, "任务记录");
    assert!(CONTROLS.with_borrow(|v| v.contains_key("重试传输")));
    press(w, c, "clear-tasks");
    assert!(!view.read(c).current().unwrap().tasks_open);
    w.draw(c).clear(c);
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
    check_status_dot(w, view.read(c).active, view.read(c).p.bad);
    // The bottom notification must leave all action buttons clickable.
    for name in ["修改凭据", "重试"] {
        press(w, c, name);
        assert!(matches!(view.read(c).modal, Some(Modal::Password(..))));
        w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
        assert!(view.read(c).modal.is_none());
    }
    press(w, c, "关闭");
    assert!(view.read(c).sessions.iter().all(|s| s.failed.is_none()));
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
                        for (label, mode) in [("自动", ShellIntegration::Auto), ("关闭", ShellIntegration::Off), ("仅检测", ShellIntegration::Detect)] {
                            press(w, c, label);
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
                    if matches!(step, 0 | 20) {
                        check_window_controls(w);
                    }
                    if step == 0 {
                        w.simulate_mouse_move(control("关闭窗口").center(), c);
                        w.draw(c).clear(c);
                        w.render_to_image().unwrap().save(path.join("close-hover.png")).unwrap();
                        press(w,c,"帮助");
                        press(w,c,"返回连接库");
                    }
                    if step == 11 {
                        check_about(&weak.upgrade().unwrap(), w, c, &path, "about");
                        check_latency(&weak.upgrade().unwrap(), w, c, &path);
                        check_activity(&weak.upgrade().unwrap(), w, c, &path);
                        check_performance(&weak.upgrade().unwrap(), w, c, &path);
                    }
                    if step == 14 {
                        // Capture dialogs in their settled state even when several
                        // interactions happen in one frame.
                        let reduced = c.reduce_motion();
                        c.set_reduce_motion(true);
                        check_about(&weak.upgrade().unwrap(), w, c, &path, "about-library");
                        check_library(&weak.upgrade().unwrap(), w, c, &path);
                        check_host_agent(&weak.upgrade().unwrap(), w, c, &path);
                        c.set_reduce_motion(reduced);
                        w.dispatch_keystroke(Keystroke::parse("ctrl-f").unwrap(), c);
                    }
                    if step == 15 { press(w, c, "清空搜索内容"); }
                    if step == 20 {
                        check_about(&weak.upgrade().unwrap(), w, c, &path, "about-compact");
                        check_compact_library(&weak.upgrade().unwrap(), w, c, &path);
                    }
                    if step == 26 {
                        let p = weak.upgrade().unwrap().read(c).p;
                        assert!(CONTROLS.with_borrow(|v| !v.contains_key("task-center") && v.contains_key("撤销")));
                        let remaining = task_fraction(w, p.warn).unwrap();
                        assert!(remaining > 0. && remaining <= 1.);
                        press(w, c, "收起侧栏 · Ctrl+B");
                        assert!(task_fraction(w, p.warn).is_none());
                        assert!(!weak.upgrade().unwrap().read(c).prefs.sidebar);
                        press(w, c, "展开侧栏查看任务");
                        assert!(task_fraction(w, p.warn).unwrap() <= remaining + 0.01);
                        assert!(weak.upgrade().unwrap().read(c).prefs.sidebar);
                    }
                    if step == 38 { check_tab_hover(&weak.upgrade().unwrap(), w, c); }
                    if step == 39 {
                        let view = weak.upgrade().unwrap();
                        check_tab_scroll(&view, w, c, &path);
                        check_sidebar(&view, w, c, &path);
                    }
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
                            0 => assert_eq!(a.prefs.theme, 0),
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
                                assert_eq!(a.commands().iter().map(|v|v.command.as_str()).collect::<Vec<_>>(), ["date", "whoami", "ls", "pwd"]);
                                assert!(t.term.selection().is_none());
                                a.toast = None;
                                a.terminal().unwrap().hover = Some(2);
                            }
                            11 => {
                                a.terminal().unwrap().hover = None;
                                a.prefs.theme = 3;
                                assert!(!a.prefs.parent_single_click);
                            }
                            12 => assert!(matches!(a.popup, Some((Popup::Settings(None), MenuAnchor::Button(_))))),
                            13 => {
                                assert!(a.prefs.parent_single_click);
                                assert_eq!(a.p.fg, 0xebdbb2);
                                assert_eq!(a.p.term, 0x282828);
                                a.prefs.parent_single_click = false;
                                a.select(0,w,c);
                                a.prefs.theme = 0;
                                a.connections = preview_hosts(&a.connections[0]);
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
                            20 => {assert_eq!(a.current().unwrap().term.markers.len(), 4); a.prefs.sidebar_view=SidebarView::Commands;}
                            22 => {
                                a.prefs.sidebar_view=SidebarView::Files;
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
                                for name in ["assets", "config", "docs", "scripts", "tests"] {
                                    std::fs::create_dir_all(path.join("remote/projects/rusth/src").join(name)).unwrap();
                                }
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
                            check_about(&weak.upgrade().unwrap(), w, c, &path, "about-light");
                            press(w, c, "设置");
                            w.draw(c).clear(c);
                        }
                        12 => {
                            assert!(CONTROLS.with_borrow(|v| !v.contains_key("断开当前会话")));
                            press(w, c, "命令间隔");
                            w.render_to_image().unwrap().save(path.join("settings-expanded.png")).unwrap();
                            press(w, c, "光标样式");
                            assert!(CONTROLS.with_borrow(|v| !v.contains_key("渐淡") && v.contains_key("竖线")));
                            w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
                            w.draw(c).clear(c);
                            assert!(CONTROLS.with_borrow(|v| !v.contains_key("竖线")));
                            press(w, c, "选择主题");
                            w.render_to_image().unwrap().save(path.join("light-themes.png")).unwrap();
                            for row in theme::DISPLAY_ORDER.chunks(2) {
                                let first = control(theme::THEMES[row[0]].0);
                                assert_eq!(first.size, control("星云").size);
                                if let [_, right] = row {
                                    let second = control(theme::THEMES[*right].0);
                                    assert_eq!(first.top(), second.top());
                                    assert!(first.right() < second.left());
                                }
                            }
                            press(w, c, "星云");
                            assert_eq!(Prefs::load(&path).unwrap().theme, 4);
                            w.draw(c).clear(c);
                            w.render_to_image().unwrap().save(path.join("nebula-settings.png")).unwrap();
                            press(w, c, "墨松");
                            assert_eq!(Prefs::load(&path).unwrap().theme, 1);
                            w.draw(c).clear(c);
                            w.render_to_image().unwrap().save(path.join("ayu-settings.png")).unwrap();
                            press(w, c, "檀木");
                            assert_eq!(Prefs::load(&path).unwrap().theme, 2);
                            w.draw(c).clear(c);
                            w.render_to_image().unwrap().save(path.join("gruvbox-settings.png")).unwrap();
                            press(w, c, "返回设置");
                            press(w, c, "返回上一级");
                            press(w, c, "单击");
                            w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), c);
                        }
                        13 => w.simulate_mouse_move(point(px(90.), px(180.)), c),
                        26 => {
                            press(w, c, "撤销");
                            assert!(weak.upgrade().unwrap().read(c).current().unwrap().pending.is_none());
                            weak.update(c, |a, _| a.refresh_files(a.active)).unwrap();
                        }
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
                            if step == 40 { w.simulate_mouse_move(point(px(580.), px(102.)), c); }
                        }
                        41 | 43 => click(w, c, 640., 153., MouseButton::Left, 1),
                        42 => click(w, c, 640., 153., MouseButton::Left, 2),
                        44 => click(w, c, 930., 578., MouseButton::Right, 1),
                        45 => press(w, c, "跟随终端目录"),
                        47 => press(w, c, "重试"),
                        51 => click(w,c,755.,185.,MouseButton::Left,1),
                        52 => click_modified(w,c,point(px(755.),px(249.)),MouseButton::Left,1,Modifiers::control()),
                        53 => click(w,c,755.,185.,MouseButton::Right,1),
                        54 => click_modified(w,c,point(px(755.),px(185.)),MouseButton::Left,1,Modifiers::shift()),
                        55 => {
                            assert!(CONTROLS.with_borrow(|v| !v.contains_key("task-center")));
                            press(w, c, "更多远程文件操作");
                            press(w, c, "任务记录");
                            assert!(CONTROLS.with_borrow(|v| !v.contains_key("task-center")));
                        }
                        56 => { w.dispatch_keystroke(Keystroke::parse("escape").unwrap(),c); }
                        _ => (),
                    }
                }).unwrap();
            }
        }).detach();
    }
}
