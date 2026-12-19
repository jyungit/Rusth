use super::controls::*;
use super::*;

// 42 px of title bar content plus the bottom border.
pub(super) const TITLE_BAR_HEIGHT: f32 = 43.;

fn latency_label(ms: Option<u64>, p: Palette) -> (String, u32) {
    match ms {
        None => ("-- ms".into(), p.dim),
        Some(0) => ("<1 ms".into(), p.ansi[2]),
        Some(ms @ 1..=99) => (format!("{ms} ms"), p.ansi[2]),
        Some(ms @ 100..=200) => (format!("{ms} ms"), p.warn),
        Some(ms) => (format!("{ms} ms"), p.bad),
    }
}

fn wordmark(p: Palette) -> impl IntoElement {
    // The two strokes from assets/rusth.svg share a tight viewBox. GPUI tints each SVG separately.
    const R: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="90 94 324 324">
        <path d="M121 132H295A66 66 0 0 1 295 264H266L382 380" fill="none" stroke="black" stroke-width="52" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#;
    const PROMPT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="90 94 324 324">
        <path d="M121 232 195 306 121 380" fill="none" stroke="black" stroke-width="52" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#;
    let stroke = |data: &[u8], color| svg().data(data).size_full().text_color(rgb(color));
    row()
        .id("wordmark")
        .role(Role::Image)
        .aria_label("Rusth")
        .flex_shrink_0()
        .gap(px(1.))
        .child(
            div()
                .relative()
                .size(px(15.))
                .child(stroke(R, p.text))
                .child(stroke(PROMPT, p.logo_prompt).absolute().inset_0()),
        )
        .child(label("usth", 18., p.text).font_weight(FontWeight::BOLD))
}

impl Rusth {
    pub(super) fn copy(&mut self, s: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(s));
        self.note("已复制")
    }
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.terminal().and_then(|t| t.selection()) {
            self.copy(v, cx)
        }
    }
    pub(super) fn clip(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|s| s.text()) {
            self.paste(text, w, cx)
        }
    }
    pub(super) fn clear(&mut self) {
        if let Some(t) = self.sessions.iter_mut().find(|s| s.id == self.active) {
            if t.term.read_only {
                return;
            }
            t.term.write(b"\x1b[3J\x1b[2J\x1b[H", &self.prefs, self.p);
            t.term.raw(vec![12])
        }
    }
    pub(super) fn pick(&mut self, folder: bool, w: &mut Window, cx: &mut Context<Self>) {
        let id = self.active;
        let path = self.current().map(|t| t.path.clone());
        cx.spawn_in(w, async move |weak, cx| {
            let picker = rfd::AsyncFileDialog::new();
            let list = if folder {
                picker.pick_folders().await
            } else {
                picker.pick_files().await
            };
            if let Some(list) = list {
                let _ = weak.update_in(cx, |a, w, c| {
                    if a.active == id && a.current().map(|t| t.path.clone()) == path {
                        a.upload(list.iter().map(|h| h.path().to_owned()).collect(), w, c);
                        c.notify()
                    }
                });
            }
        })
        .detach()
    }
    pub(super) fn up(&mut self) {
        if let Some(t) = self.current() {
            if !t.path.is_empty() && t.path != "/" {
                self.browse(t.id, sftp::remote_parent(&t.path))
            }
        }
    }
    pub(super) fn open_cwd(&mut self, path: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.current().is_some_and(|s| s.term.ready()) {
            self.error("终端正在运行命令或已有输入");
            return;
        }
        if let Some(cmd) = prefs::cd(path) {
            self.send(&cmd);
            w.focus(&self.focus, cx)
        }
    }
    fn title(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        // Snap both insets alike, even when a control spans an odd number of device pixels.
        let content_height = w.pixel_snap(px(TITLE_BAR_HEIGHT)) - w.pixel_snap(px(1.));
        let item_height = |inset| content_height - w.pixel_snap(px(inset)) * 2.;
        let button_height = item_height(7.);
        let tab_inset = w.pixel_snap(px(6.));
        let half_gap = w.pixel_snap(px(1.5));
        let tab = |key: ElementId, id: Id| {
            let active = self.active == id;
            // Keep the whole tab clickable, including the space around the rounded background.
            let surface = div()
                .absolute()
                .top(tab_inset)
                .bottom(tab_inset)
                .left(half_gap)
                .right(half_gap)
                .rounded(px(6.));
            let surface = if active {
                surface
                    .bg(rgb(p.tab_bg))
                    .flex()
                    .justify_center()
                    .items_end()
                    .child(
                        div()
                            .w(px(24.))
                            .h(w.pixel_snap(px(2.)))
                            .rounded_full()
                            .bg(rgb(p.tab_accent)),
                    )
            } else {
                surface.group_hover("title-tab", move |s| s.bg(rgb(p.tab_hover)))
            };
            action(cx, key, move |a, w, c| a.select(id, w, c))
                .group("title-tab")
                .relative()
                .h(content_height)
                .px(px(9.) + half_gap)
                .gap(px(7.))
                .flex_shrink_0()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if active { p.text } else { p.dim }))
                .hover(move |s| s.text_color(rgb(p.text)))
                .child(surface)
        };
        let mut tabs = row()
            .id("tabs")
            .track_scroll(&self.tab_scroll)
            .min_w_0()
            .max_w((w.viewport_size().width - px(435.)).max(px(120.)))
            .overflow_x_scroll();
        for (index, s) in self.sessions.iter().enumerate() {
            let id = s.id;
            let n = self.sessions[..index]
                .iter()
                .filter(|v| v.c.id == s.c.id && v.agent.is_none())
                .count();
            let mut name = s.c.name.clone();
            if self
                .connections
                .iter()
                .any(|v| v.id != s.c.id && v.name == s.c.name)
            {
                name += &format!(" · {}", s.c.host)
            }
            if s.agent.is_some() {
                name = format!("Agent · {name}")
            } else if n > 0 {
                name += &format!(" #{}", n + 1)
            }
            let status = if s
                .agent
                .as_ref()
                .is_some_and(|a| a.locked() && a.output.running)
            {
                p.info
            } else if s.term.online {
                p.accent
            } else if s.failed.is_some() {
                p.bad
            } else if s.reconnecting {
                p.warn
            } else {
                p.info
            };
            tabs = tabs.child(
                tab(("tab", id).into(), id)
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |a, e: &MouseDownEvent, _, c| {
                            a.popup = Some((Popup::Tab(id), MenuAnchor::Pointer(e.position)));
                            c.notify()
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |a, _, w, c| a.request_close(id, w, c)),
                    )
                    .child(dot(status))
                    .child(div().max_w(px(180.)).truncate().child(name))
                    .child(
                        self.ib(cx, "关闭标签页", "x", false, move |a, w, c| {
                            a.request_close(id, w, c)
                        })
                        .size(px(18.)),
                    ),
            )
        }
        let vault = tab("vault".into(), 0)
            .child(ico("layout-grid", 14., p.dim).when_else(
                self.active == 0,
                |icon| icon.text_color(rgb(p.tab_accent)),
                |icon| icon.group_hover("title-tab", move |s| s.text_color(rgb(p.text))),
            ))
            .child("连接库");
        row()
            .h(px(TITLE_BAR_HEIGHT))
            .flex_shrink_0()
            .pl(px(12.))
            .pr(px(6.))
            .gap(w.pixel_snap(px(5.)))
            .border_b_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.bar))
            .child(wordmark(p))
            .child(
                div()
                    .h(item_height(12.))
                    .w(w.pixel_snap(px(1.)))
                    .bg(rgb(p.line))
                    .ml(px(5.))
                    .mr(px(5.) - half_gap)
                    .flex_shrink_0(),
            )
            .child(
                row()
                    .min_w_0()
                    .child(vault)
                    .when(!self.sessions.is_empty(), |group| group.child(tabs)),
            )
            .child(
                self.menu_button(cx, "添加连接或会话", "plus", Popup::Add)
                    .h(button_height),
            )
            .child(
                spacer()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .when_some(self.current().filter(|t| t.agent.is_none()), |bar, t| {
                let (hint, icon) = match (self.prefs.sidebar, t.term.alt()) {
                    (true, false) => ("收起侧栏 · Ctrl+B", "panel-right"),
                    (false, false) => ("展开侧栏 · Ctrl+B", "panel-right-open"),
                    (true, true) => ("收起侧栏 · Ctrl+Shift+B", "panel-right"),
                    (false, true) => ("展开侧栏 · Ctrl+Shift+B", "panel-right-open"),
                };
                bar.child(
                    self.ib(cx, hint, icon, false, Self::toggle_side)
                        .h(button_height),
                )
            })
            .child(
                self.menu_button(cx, "设置", "sliders-horizontal", Popup::Settings)
                    .h(button_height)
                    .mr(px(16.)),
            )
            .child(
                self.ib(cx, "最小化", "minus", false, |_, w, _| {
                    w.minimize_window()
                })
                .h(button_height),
            )
            .child(
                self.ib(
                    cx,
                    "最大化或还原",
                    if w.is_maximized() { "copy" } else { "square" },
                    false,
                    |_, w, _| w.zoom_window(),
                )
                .h(button_height)
                .window_control_area(WindowControlArea::Max),
            )
            .child(
                self.ib(cx, "关闭窗口", "x", false, |a, w, c| {
                    if a.sessions.is_empty() {
                        w.remove_window()
                    } else {
                        a.show(Modal::Quit, w, c)
                    }
                })
                .h(button_height),
            )
    }
    fn vault(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let filter = self.query.read(cx).content.to_lowercase();
        let hosts = self
            .connections
            .iter()
            .filter(|s| {
                format!("{} {} {}", s.name, s.host, s.username)
                    .to_lowercase()
                    .contains(filter.trim())
            })
            .collect::<Vec<_>>();
        let width = (f32::from(w.viewport_size().width) - 60.).min(1180.);
        let n = ((width + 12.) / 280.).floor().max(1.);
        let cw = ((width + 12.) / n - 12.).floor();
        let mut grid = row().flex_wrap().gap(px(12.)).w_full();
        for s in &hosts {
            let h = (*s).clone();
            let host = h.clone();
            let conn = h.clone();
            let id = h.id.clone();
            let cmd = ssh_command(s);
            let item = h.clone();
            let auth = if h.auth_method == AuthMethod::PrivateKey {
                "OpenSSH 私钥"
            } else {
                "密码"
            };
            let copy = h.clone();
            grid = grid.child(
                col()
                    .id(format!("host-{}", h.id))
                    .cursor_pointer()
                    .w(px(cw))
                    .min_h(px(140.))
                    .rounded(px(10.))
                    .bg(rgb(p.surface))
                    .border_1()
                    .border_color(rgb(p.line))
                    .hover(move |s| s.border_color(rgb(p.edge)).shadow_md())
                    .px(px(14.))
                    .py(px(12.))
                    .gap(px(12.))
                    .on_click(cx.listener(move |a, e: &ClickEvent, w, c| {
                        if e.click_count() == 2 {
                            a.start(host.clone(), None, None, None, w, c)
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |a, e: &MouseDownEvent, _, c| {
                            a.popup =
                                Some((Popup::Card(copy.clone()), MenuAnchor::Pointer(e.position)));
                            c.notify()
                        }),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                row()
                                    .size(px(32.))
                                    .rounded(px(8.))
                                    .justify_center()
                                    .bg(rgb(p.soft))
                                    .child(ico("server", 17., p.accent)),
                            )
                            .child(
                                label(h.name.clone(), 14., p.text)
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(self.ib(cx, "编辑连接", "pencil", false, move |a, w, c| {
                                a.show(Modal::Form(Some(id.clone())), w, c)
                            }))
                            .child(self.ib(
                                cx,
                                "复制 SSH 命令",
                                "copy",
                                false,
                                move |a, _, c| a.copy(cmd.clone(), c),
                            ))
                            .child(self.ib(
                                cx,
                                "删除连接",
                                "trash-2",
                                false,
                                move |a, w, c| a.show(Modal::Remove(item.clone()), w, c),
                            )),
                    )
                    .child(
                        label(format!("{}@{}:{}", h.username, h.host, h.port), 13., p.dim)
                            .font_family("Consolas")
                            .truncate(),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .border_t_1()
                            .border_color(rgb(p.line))
                            .pt(px(9.))
                            .child(dot(if h.has_saved_secret { p.accent } else { p.warn }))
                            .child(
                                label(
                                    format!(
                                        "{} · {}",
                                        auth,
                                        if h.has_saved_secret {
                                            "凭据已保存"
                                        } else {
                                            "未保存凭据"
                                        }
                                    ),
                                    11.,
                                    p.quiet,
                                )
                                .truncate(),
                            )
                            .child(spacer())
                            .child(
                                self.btn(cx, "连接", false, move |a, w, c| {
                                    a.start(conn.clone(), None, None, None, w, c)
                                })
                                .h(px(26.))
                                .text_color(rgb(p.accent)),
                            ),
                    ),
            )
        }
        if self.connections.is_empty() {
            grid = grid.child(
                col()
                    .items_center()
                    .w_full()
                    .py(px(42.))
                    .gap(px(9.))
                    .child(
                        row()
                            .size(px(46.))
                            .justify_center()
                            .rounded(px(12.))
                            .bg(rgb(p.raised))
                            .border_1()
                            .border_color(rgb(p.line))
                            .child(ico("server", 22., p.dim)),
                    )
                    .child(label("还没有保存的主机", 14., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(label(
                        "添加一台主机之后，就能通过 SSH 终端和 SFTP 文件面板同时进去。",
                        13.,
                        p.dim,
                    ))
                    .child(
                        self.btn(cx, "＋ 添加第一台主机", true, |a, w, c| {
                            a.show(Modal::Form(None), w, c)
                        })
                        .mt(px(5.)),
                    ),
            )
        } else if hosts.is_empty() {
            grid = grid.child(
                row()
                    .justify_center()
                    .h(px(160.))
                    .w_full()
                    .gap(px(12.))
                    .child("没有匹配的连接")
                    .child(self.btn(cx, "清空搜索", false, |a, _, c| {
                        a.query.update(c, |f, c| f.set("", c))
                    })),
            )
        } else {
            grid = grid.child(
                action(cx, "add-card", |a, w, c| a.show(Modal::Form(None), w, c))
                    .w(px(cw))
                    .min_h(px(140.))
                    .flex_col()
                    .justify_center()
                    .gap(px(7.))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(p.edge))
                    .rounded(px(10.))
                    .hover(move |s| s.bg(rgb(p.raised)))
                    .child(ico("plus", 20., p.dim))
                    .child(label("新建连接", 13., p.dim)),
            )
        }
        let focused = self.query.read(cx).focus_handle.is_focused(w);
        let summary = if filter.trim().is_empty() {
            format!("共 {} 台主机 · 双击卡片即可连接", self.connections.len())
        } else {
            format!(
                "匹配 {} 台主机，共 {} 台",
                hosts.len(),
                self.connections.len()
            )
        };
        let search = row()
            .id("vault-search")
            .aria_label("搜索连接")
            .w(px(320.))
            .h(px(36.))
            .pl(px(10.))
            .pr(px(5.))
            .gap(px(4.))
            .rounded(px(7.))
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgb(if focused { p.accent } else { p.line }))
            .when(!focused, |v| v.hover(move |s| s.border_color(rgb(p.edge))))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, _, w, c| {
                    w.focus(&a.query.read(c).focus_handle.clone(), c);
                    c.notify();
                }),
            )
            .child(ico("search", 16., if focused { p.accent } else { p.dim }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.query.clone()),
            )
            .when(!filter.is_empty(), |v| {
                v.child(
                    self.ib(cx, "清空搜索内容", "x", false, |a, w, c| {
                        a.query.update(c, |f, c| f.set("", c));
                        w.focus(&a.query.read(c).focus_handle.clone(), c);
                    })
                    .size(px(25.)),
                )
            })
            .when(filter.is_empty() && !focused, |v| {
                v.child(
                    label("Ctrl+F", 11., p.dim)
                        .flex_shrink_0()
                        .px(px(5.))
                        .mr(px(3.))
                        .rounded(px(4.))
                        .bg(rgb(p.raised)),
                )
            });
        let heading = col()
            .gap(px(3.))
            .child(label("已保存的连接", 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(label(summary, 12., p.dim));
        let footer = row()
            .gap(px(7.))
            .mt(px(8.))
            .pt(px(14.))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(ico("shield-check", 14., p.quiet))
            .child(label(
                "凭据使用当前 Windows 用户加密（DPAPI）；主机密钥会在身份验证前核对，并保存在本机。",
                12., p.quiet,
            ))
            .child(spacer())
            .child(action(cx, "location", |a, _, c| c.reveal_path(&a.state.dir.join("connections.json")))
                .child(label("存储位置 ↗", 12., p.info)));
        col()
            .id("vault-scroll")
            .track_scroll(&self.vault_scroll)
            .size_full()
            .items_center()
            .overflow_y_scroll()
            .pt(px(26.))
            .child(
                col()
                    .w(px(width))
                    .gap(px(18.))
                    .pb(px(40.))
                    .child(
                        row().justify_between().child(heading).child(
                            row()
                                .gap(px(10.))
                                .child(self.menu_button(cx, "MCP 服务器", "mcp", Popup::Mcp))
                                .child(search),
                        ),
                    )
                    .child(grid)
                    .child(footer),
            )
    }
    fn status(&self, w: &Window) -> Div {
        let p = self.p;
        let separator = || {
            div()
                .w(px(1. / w.scale_factor()))
                .h(w.pixel_snap(px(12.)))
                .flex_shrink_0()
                .bg(Hsla::from(rgb(p.edge)).opacity(0.7))
        };
        let mut bar = row()
            .h(px(26.))
            .flex_shrink_0()
            .px(w.pixel_snap(px(12.)))
            .gap(w.pixel_snap(px(10.)))
            .bg(rgb(p.bar))
            .border_t_1()
            .border_color(rgb(p.line))
            .text_color(rgb(p.bar_text))
            .text_size(px(11.));
        if let Some(t) = self.current() {
            let (state, color, latency) = if t
                .agent
                .as_ref()
                .is_some_and(|a| a.control == crate::agent::Control::Stopped)
            {
                ("已停止", p.dim, None)
            } else if t.term.online {
                let ms = self.get(t.ssh_id()).and_then(|s| s.latency_ms);
                let (text, dot_color) = latency_label(ms, p);
                ("已连接", dot_color, Some(text))
            } else if t.failed.is_some() {
                ("已断开", p.bad, None)
            } else if t.reconnecting {
                ("正在重连", p.warn, None)
            } else {
                ("连接中", p.info, None)
            };
            bar = bar
                .child(dot(color))
                .child(state)
                .when_some(latency, |bar, text| {
                    bar.child(
                        div()
                            .id("ssh-latency")
                            .font_family("Consolas")
                            .flex_shrink_0()
                            .child(text)
                            .tooltip(move |_, c| {
                                c.new(|_| Hint("SSH 往返延迟，每 5 秒测量一次".into(), p))
                                    .into()
                            }),
                    )
                })
                .child(separator())
                .child(if t.agent.is_some() {
                    "SSH / PTY"
                } else {
                    "SSH / PTY + SFTP"
                })
                .child(separator())
                .child(
                    label(t.host(), 11., p.dim)
                        .font_family("Consolas")
                        .min_w_0()
                        .max_w(px(300.))
                        .truncate(),
                )
                .when(!t.cwd.is_empty(), |bar| {
                    bar.child(label(t.cwd.clone(), 11., p.dim).min_w_0().truncate())
                });
            if !self.prefs.sidebar {
                if let Some(job) = &t.job {
                    bar = bar.child(
                        label(job.status.clone(), 11., p.accent)
                            .max_w(px(200.))
                            .truncate(),
                    );
                } else if t.pending.is_some() {
                    bar = bar.child(label("等待删除 · 打开侧栏可撤销", 11., p.warn));
                }
            }
        } else {
            bar = bar
                .child(dot(p.accent))
                .child("连接库已就绪")
                .child(separator())
                .child("本地连接库")
        }
        bar.child(spacer())
            .child("UTF-8")
            .child(separator())
            .child(concat!("Rusth v", env!("CARGO_PKG_VERSION")))
    }
    fn release(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.side_drag {
            self.side_drag = false;
            self.store()
        }
        self.file_drag = None;
        if let Some(t) = self.terminal() {
            if t.dragging {
                t.mouse(e.position, 0, true, e.modifiers.shift);
            }
            t.dragging = false;
            t.scroll_drag = None
        }
        cx.notify()
    }
    fn moved(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !e.dragging() {
            self.file_drag = None;
            self.side_drag = false;
            if let Some(t) = self.terminal() {
                t.dragging = false;
                t.scroll_drag = None
            }
            return;
        }
        if self.side_drag {
            self.prefs
                .resize_sidebar(f32::from(w.viewport_size().width - e.position.x));
            cx.notify()
        } else if let Some((start, _)) = &self.file_drag {
            if (start.x - e.position.x).abs() + (start.y - e.position.y).abs() > px(6.) {
                let (_, file) = self.file_drag.take().unwrap();
                if let Ok(RawWindowHandle::Win32(h)) = w.window_handle().map(|h| h.as_raw()) {
                    self.job(self.active, Job::Drag(h.hwnd.get() as usize, file));
                    cx.notify()
                }
            }
        } else if let Some(t) = self.terminal() {
            t.drag(e);
            cx.notify()
        }
    }
    pub(super) fn toggle_side(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.prefs.sidebar = !self.prefs.sidebar;
        self.editing_path = false;
        self.store();
        w.focus(&self.focus, cx)
    }
    fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let key = k.key.as_str();
        let m = k.modifiers;
        let ctrl = m.control;
        let id = self.active;
        if self.popup.is_some() {
            if key == "escape" {
                self.popup = None;
                cx.notify()
            }
            cx.stop_propagation();
            return;
        }
        if self.modal.is_some() {
            if self.fields.iter().any(|f| f.read(cx).composing()) {
                return;
            }
            match key {
                "escape" => self.cancel_modal(w, cx),
                "enter"
                    if !matches!(
                        self.modal,
                        Some(Modal::Access(_) | Modal::FileAccess(_) | Modal::McpSettings(_))
                    ) =>
                {
                    self.confirm(false, w, cx)
                }
                "tab" if !self.fields.is_empty() => {
                    let i = self
                        .fields
                        .iter()
                        .position(|f| f.read(cx).focus_handle.is_focused(w))
                        .unwrap_or(0);
                    let n = if self.fields.len() == 6 && !self.key {
                        5
                    } else {
                        self.fields.len()
                    };
                    let j = if m.shift {
                        (i + n - 1) % n
                    } else {
                        (i + 1) % n
                    };
                    w.focus(&self.fields[j].read(cx).focus_handle.clone(), cx)
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if id == 0 && ctrl && key == "f" && !m.alt && !m.shift {
            self.vault_scroll.set_offset(Point::default());
            w.focus(&self.query.read(cx).focus_handle.clone(), cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.query.read(cx).focus_handle.is_focused(w) {
            if key == "escape" && !self.query.read(cx).composing() {
                self.query.update(cx, |f, c| f.set("", c));
                w.focus(&self.focus, cx);
                cx.stop_propagation();
                cx.notify()
            }
            return;
        }
        if self.filter.read(cx).focus_handle.is_focused(w) {
            if self.filter.read(cx).composing() {
                return;
            }
            match key {
                "escape" => self.toggle_filter(w, cx),
                "down" if !self.prefs.commands && !ctrl && !m.alt && !m.shift => {
                    self.file_key("home", m, w, cx);
                    if self
                        .current()
                        .is_some_and(|s| !s.selection.indices.is_empty())
                    {
                        w.focus(&self.file_focus, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.editing_path && self.path_input.read(cx).focus_handle.is_focused(w) {
            self.path_key(k, w, cx);
            return;
        }
        // Vim, tmux and other alternate-screen programs own their control keys.
        // Ctrl+Shift+B/W/N remain available for the app in those programs.
        let app_shortcuts =
            m.shift || !self.focus.is_focused(w) || !self.current().is_some_and(|t| t.term.alt());
        if ctrl && key == "n" && app_shortcuts {
            self.show(Modal::Form(None), w, cx)
        } else if ctrl && key == "tab" && !self.sessions.is_empty() {
            let n = self.sessions.len() + 1;
            let i = self
                .sessions
                .iter()
                .position(|s| s.id == id)
                .map_or(0, |v| v + 1);
            let j = if m.shift {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            };
            self.select(if j == 0 { 0 } else { self.sessions[j - 1].id }, w, cx)
        } else if id == 0 {
            return;
        } else if ctrl && key == "b" && app_shortcuts {
            if self.current().is_some_and(|t| t.agent.is_none()) {
                self.toggle_side(w, cx)
            }
        } else if ctrl && key == "w" && app_shortcuts {
            self.request_close(id, w, cx)
        } else if self.file_focus.is_focused(w) {
            self.file_key(key, m, w, cx)
        } else if self.focus.is_focused(w) {
            if let Some(t) = self.terminal() {
                if !t.composition.is_empty() {
                    return;
                }
            }
            if ctrl && matches!(key, "-" | "=" | "+" | "0") {
                self.prefs.font = match key {
                    "0" => 12,
                    "-" => (self.prefs.font - 1).max(9),
                    _ => (self.prefs.font + 1).min(26),
                };
                self.store();
                self.note(format!("终端字号 {}px", self.prefs.font))
            } else if ctrl
                && key == "c"
                && (m.shift || self.current().is_some_and(|t| t.term.selection().is_some()))
            {
                self.copy_selection(cx)
            } else if ctrl && key == "end" && !self.current().is_some_and(|t| t.term.alt()) {
                if let Some(term) = self.terminal() {
                    term.follow();
                }
            } else if ctrl && key == "v" && app_shortcuts {
                self.clip(w, cx)
            } else if let Some(text) = self.terminal().and_then(|t| t.key(k)) {
                self.send(&text)
            } else {
                return;
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify()
    }
}
impl Render for Rusth {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.p = theme::resolve(self.prefs.theme, w.appearance());
        let p = self.p;
        if cx.try_global() != Some(&p.input) {
            cx.set_global(p.input);
        }
        let main = if let Some(t) = self.current() {
            let workspace = self.workspace(t, w, cx);
            if let Some(agent) = &t.agent {
                col()
                    .size_full()
                    .child(self.agent_bar(t, agent, cx))
                    .child(div().relative().flex_1().min_h_0().child(workspace))
                    .into_any_element()
            } else {
                workspace.into_any_element()
            }
        } else {
            self.vault(w, cx).into_any_element()
        };
        let mut root = col()
            .relative()
            .size_full()
            .overflow_hidden()
            .font_family("Segoe UI")
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(rgb(p.text))
            .bg(rgb(p.bg))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .child(self.title(w, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(main),
            )
            .child(self.status(w));
        let inline = matches!(&self.modal, Some(Modal::Name(tab, Some(path))) if self.prefs.sidebar && !self.prefs.commands && self.active == *tab && self.current().is_some_and(|t| t.files.iter().any(|e| &e.path == path)));
        let modal_open = self.modal.is_some() && !inline;
        let connection = self
            .current()
            .filter(|t| !t.term.online && t.agent.is_none());
        if let Some(t) = connection.filter(|_| !modal_open) {
            root = root.child(self.connection_panel(t, cx));
        }
        if let Some((msg, since, err)) = self.toast.as_ref().filter(|_| !modal_open) {
            let age = since.elapsed().as_secs_f32();
            let reduced = cx.reduce_motion();
            let fade = if *err || reduced {
                1.
            } else {
                ((3.2 - age) / 0.18).clamp(0., 1.)
            };
            if !*err && !reduced && (2.95..3.2).contains(&age) && w.is_visible() {
                w.request_animation_frame();
            }
            // Keep the connection actions accessible even with a multi-line error.
            let max_text_height = if connection.is_some() {
                px(112.)
            } else {
                w.viewport_size().height * 0.32
            };
            let toast = row()
                .occlude()
                .px(px(13.))
                .py(px(8.))
                .gap(px(9.))
                .max_w(px(560.).min(w.viewport_size().width - px(32.)))
                .rounded(px(9.))
                .shadow_lg()
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.surface))
                .child(ico(
                    if *err { "circle-x" } else { "circle-check" },
                    16.,
                    if *err { p.bad } else { p.accent },
                ))
                .child(
                    label(msg.clone(), 13., p.text)
                        .id("toast-message")
                        .min_w_0()
                        .max_h(max_text_height)
                        .overflow_y_scroll(),
                )
                .child(self.ib(cx, "关闭提示", "x", false, |a, _, _| a.toast = None));
            root = root.child(window_row().bottom(px(40.)).child(toast).with_animation(
                "toast-open",
                Animation::new(Duration::from_millis(150)),
                move |v, t| {
                    let ease = 1. - (1. - t).powi(3);
                    v.opacity(ease * fade).bottom(px(34. + 6. * ease))
                },
            ))
        }
        if self.popup.is_some() {
            root = root.child(self.menu(w, cx).with_animation(
                "popup-open",
                Animation::new(Duration::from_millis(110)),
                |v, t| v.opacity(1. - 0.12 * (1. - t).powi(3)),
            ))
        }
        if modal_open {
            root = root.child(self.overlay(w, cx).with_animation(
                ("modal-open", self.form_no),
                Animation::new(Duration::from_millis(150)),
                |v, t| v.opacity(1. - (1. - t).powi(3)),
            ))
        }
        root
    }
}
impl EntityInputHandler for Rusth {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(self.terminal()?.composition.clone())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let n = self.terminal()?.composition.encode_utf16().count();
        Some(UTF16Selection {
            range: n..n,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let s = &self.current()?.term.composition;
        (!s.is_empty()).then(|| 0..s.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.terminal() {
            t.composition.clear()
        }
        cx.notify()
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_none() && self.popup.is_none() && self.focus.is_focused(w) {
            if let Some(t) = self.terminal() {
                t.composition.clear()
            }
            self.send(s);
            cx.notify()
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        s: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(t) = self.terminal() {
            if !t.read_only {
                t.composition = s.into()
            }
        }
        cx.notify()
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.terminal()?.caret)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::{latency_label, theme};

    #[test]
    fn latency_label_handles_thresholds_and_missing_samples() {
        let p = theme::DARK;
        for (ms, text, color) in [
            (None, "-- ms", p.dim),
            (Some(0), "<1 ms", p.ansi[2]),
            (Some(99), "99 ms", p.ansi[2]),
            (Some(100), "100 ms", p.warn),
            (Some(200), "200 ms", p.warn),
            (Some(201), "201 ms", p.bad),
        ] {
            assert_eq!(latency_label(ms, p), (text.to_owned(), color));
        }
    }
}
