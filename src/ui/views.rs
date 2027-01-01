use super::controls::*;
use super::*;

pub(super) const TITLE_BAR_HEIGHT: f32 = 42.;
const UI_FONT: &str = "Segoe UI";
const TAB_FONT_SIZE: f32 = 13.;
const WORDMARK_WIDTH: Pixels = px(68.);

fn tab_label_width(text: &str, w: &Window) -> Pixels {
    // Reserve the wider of both weights so selection never resizes adjacent tabs.
    let measure = |weight| {
        let mut face = font(UI_FONT);
        face.weight = weight;
        let run = TextRun {
            font: face,
            len: text.len(),
            ..Default::default()
        };
        w.text_system()
            .layout_line(text, px(TAB_FONT_SIZE), &[run], None)
            .width
    };
    let width = measure(FontWeight::NORMAL).max(measure(FontWeight::SEMIBOLD));
    // Keep a small device-pixel cushion for fallback CJK glyph metrics.
    w.pixel_snap(width.ceil() + px(2.))
}

// Two quarter-circle cutouts join the selected tab to the surface below.
fn selected_tab(surface: Div, fill: u32, radius: Pixels) -> Div {
    const LEFT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M0 8A8 8 0 0 0 8 0V8Z"/></svg>"#;
    const RIGHT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M0 0A8 8 0 0 0 8 8H0Z"/></svg>"#;
    let corner = |data: &'static [u8]| {
        svg()
            .data(data)
            .absolute()
            .bottom_0()
            .size(radius)
            .text_color(rgb(fill))
    };
    surface
        .bottom_0()
        .rounded_t(radius)
        .bg(rgb(fill))
        .child(corner(LEFT).left(-radius))
        .child(corner(RIGHT).right(-radius))
}

fn latency_label(ms: Option<u64>, p: Palette) -> (String, u32) {
    match ms {
        None => ("-- ms".into(), p.dim),
        Some(0) => ("<1 ms".into(), p.online),
        Some(ms @ 1..=99) => (format!("{ms} ms"), p.online),
        Some(ms @ 100..=200) => (format!("{ms} ms"), p.warn),
        Some(ms) => (format!("{ms} ms"), p.bad),
    }
}

fn signal_strength(ms: Option<u64>) -> usize {
    match ms {
        None => 1,
        Some(0..=99) => 3,
        Some(100..=200) => 2,
        Some(_) => 1,
    }
}

pub(super) fn logo(size: f32, letter: Rgba, prompt: Rgba) -> Div {
    // The two strokes from assets/rusth.svg share a tight viewBox. GPUI tints each SVG separately.
    const R: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="90 94 324 324">
        <path d="M121 132H295A66 66 0 0 1 295 264H266L382 380" fill="none" stroke="black" stroke-width="52" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#;
    const PROMPT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="90 94 324 324">
        <path d="M121 232 195 306 121 380" fill="none" stroke="black" stroke-width="52" stroke-linecap="round" stroke-linejoin="round"/>
    </svg>"#;
    let stroke = |data: &[u8], color: Rgba| svg().data(data).size_full().text_color(color);
    div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .child(stroke(R, letter))
        .child(stroke(PROMPT, prompt).absolute().inset_0())
}

fn wordmark(app: &Rusth, w: &Window, cx: &Context<Rusth>) -> Stateful<Div> {
    let p = app.p;
    let t = app.logo_hover.mix(w, cx);
    let letter = rgb(p.text);
    let prompt = rgb(p.logo_prompt);
    action(cx, "关于 Rusth", Rusth::show_about)
        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
        .aria_label("关于 Rusth")
        .flex_shrink_0()
        .w(WORDMARK_WIDTH)
        .px(px(7.))
        .ml(px(-7.))
        .mr(px(5.))
        .on_hover(cx.listener(|a, hovered: &bool, _, c| {
            a.logo_hover
                .set(*hovered, Instant::now(), c.reduce_motion());
            c.notify();
        }))
        .tooltip(move |_, c| c.new(|_| Hint("关于 Rusth".into(), p)).into())
        .gap(px(1.))
        .child(logo(
            15.,
            letter.blend(prompt.alpha(t)),
            prompt.blend(letter.alpha(t)),
        ))
        .child(label("usth", 19., p.text).font_weight(FontWeight::BOLD))
}

impl Rusth {
    pub(super) fn show_about(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let previous = w.focused(cx);
        self.show(Modal::About { previous }, w, cx);
    }

    fn tab_labels(&self, w: &Window) -> Vec<(SharedString, Pixels)> {
        let mut copies = std::collections::HashMap::new();
        self.sessions
            .iter()
            .map(|s| {
                let mut name = s.c.name.clone();
                if self
                    .connections
                    .iter()
                    .any(|v| v.id != s.c.id && v.name == s.c.name)
                {
                    name += &format!(" · {}", s.c.host);
                }
                if s.agent.is_some() {
                    name = format!("Agent · {name}");
                } else {
                    let n = copies.entry(&s.c.id).or_insert(0);
                    *n += 1;
                    if *n > 1 {
                        name += &format!(" #{n}");
                    }
                }
                let width = tab_label_width(&name, w);
                (name.into(), width)
            })
            .collect()
    }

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
    fn title(&mut self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        // Snap both insets alike, even when a control spans an odd number of device pixels.
        let content_height = w.pixel_snap(px(TITLE_BAR_HEIGHT));
        let task = self
            .current()
            .filter(|_| !self.prefs.sidebar)
            .and_then(|t| {
                if let Some(pending) = &t.pending {
                    Some((
                        format!("{} · 展开撤销", pending.caption(Instant::now())),
                        p.warn,
                    ))
                } else if t.transfer_failure().is_some() {
                    Some(("传输失败 · 展开重试".into(), p.bad))
                } else {
                    t.job.as_ref().map(|job| {
                        if job.cancel.load(Ordering::Acquire) {
                            ("正在取消…".into(), p.dim)
                        } else {
                            (
                                job.status.clone(),
                                job.flow.map_or(p.accent, |flow| flow.color(p)),
                            )
                        }
                    })
                }
            });
        let button_height = content_height - w.pixel_snap(px(6.)) * 2.;
        let tab_inset = w.pixel_snap(px(6.));
        let radius = w.pixel_snap(px(8.));
        let half_gap = w.pixel_snap(px(2.));
        let bar_gap = w.pixel_snap(px(4.));
        let padding = w.pixel_snap(px(12.)) + half_gap;
        let gap = w.pixel_snap(px(8.));
        let compact_padding = w.pixel_snap(px(6.)) + half_gap;
        let compact_gap = w.pixel_snap(px(6.));
        let arrow_width = w.pixel_snap(px(26.));
        let left = w.pixel_snap(px(15.));
        let side_toggle = self
            .current()
            .filter(|t| t.agent.is_none())
            .map(|t| t.term.alt());
        // Leave a draggable area between the add button and the right-hand controls.
        let icon_width = w.pixel_snap(px(30.));
        let settings_margin = w.pixel_snap(px(20.));
        let task_width = w.pixel_snap(px(170.));
        let caption_width = content_height * 3.;
        let mut tools = caption_width + settings_margin + icon_width * 2. + bar_gap * 4. + px(48.);
        if side_toggle.is_some() {
            tools += icon_width + bar_gap;
        }
        if task.is_some() {
            tools += task_width + bar_gap;
        }
        // The selected tab's flared corners must still meet the terminal surface.
        if self.prefs.sidebar && side_toggle.is_some() {
            tools = tools.max(w.pixel_snap(px(self.sidebar_width(w))) + px(12.));
        }
        let logo_width =
            w.pixel_snap(WORDMARK_WIDTH) + w.pixel_snap(px(-7.)) + w.pixel_snap(px(5.)) + bar_gap;
        let vault_label = tab_label_width("连接库", w);
        let vault_width = padding * 2. + w.pixel_snap(px(14.)) + gap + vault_label;
        let corner_overhang = radius - half_gap;
        let fixed = w.pixel_snap(px(6.)) + w.pixel_snap(px(18.)); // status dot and close
        let preferred = |name: Pixels| fixed + (padding + gap) * 2. + name.min(px(180.));
        let minimum =
            |name: Pixels| fixed + (compact_padding + compact_gap) * 2. + name.min(px(60.));
        let labels = self.tab_labels(w);
        let corners = corner_overhang * 2. * f32::from(!labels.is_empty());
        let mut full_width = corners;
        let mut min_width = corners;
        for &(_, width) in &labels {
            full_width += preferred(width);
            min_width += minimum(width);
        }
        let layout = tabs::Layout::new(
            w.pixel_snap(w.viewport_size().width - left - tools),
            logo_width,
            vault_width,
            arrow_width,
            full_width,
            min_width,
        );
        let resized = self.tab_layout.width != layout.width;
        self.tab_layout = layout;
        if !layout.logo {
            self.logo_hover = Default::default();
        }
        let selected_fill = match self.current() {
            None => p.bg,
            Some(t) if t.agent.is_some() => p.sidebar_bg,
            Some(_) => p.term,
        };
        let tab = |key: ElementId, id: Id, divider_before: bool| {
            let active = self.active == id;
            // Only inset the background. The dot, label and close button stay centered
            // on the full bar, independent of the selected background's top inset.
            let surface = div()
                .absolute()
                .top(tab_inset)
                .left(half_gap)
                .right(half_gap);
            let surface = if active {
                selected_tab(surface, selected_fill, radius)
            } else {
                surface
                    .bottom(tab_inset - px(1.))
                    .rounded(px(6.))
                    .group_hover("title-tab", move |s| s.bg(rgb(p.tab_hover)))
            };
            let divider = Hsla::from(rgb(p.line)).opacity(0.34);
            action(cx, key, move |a, w, c| a.select(id, w, c))
                .role(Role::Tab)
                .aria_selected(active)
                .group("title-tab")
                .relative()
                .h(content_height)
                .px(padding)
                .gap(gap)
                .flex_shrink_0()
                .text_size(px(TAB_FONT_SIZE))
                .when(active, |v| v.font_weight(FontWeight::SEMIBOLD))
                .text_color(rgb(if active { p.text } else { p.dim }))
                .hover(move |s| s.text_color(rgb(p.text)))
                .when(divider_before, |tab| {
                    tab.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(13.))
                            .bottom(px(11.))
                            .w(px(1.5))
                            .bg(divider),
                    )
                })
                .child(surface)
        };
        let tab_padding = w.pixel_snap(layout.fit(padding, compact_padding));
        let tab_gap = w.pixel_snap(layout.fit(gap, compact_gap));
        let mut tabs = row()
            .id("tabs")
            .track_scroll(&self.tab_scroll)
            .flex_shrink_0()
            .w(layout.width)
            .overflow_x_scroll();
        // Snap cumulative edges, so rounding each tab never creates extra overflow.
        let mut edge = px(0.);
        for (index, (s, (name, name_width))) in self.sessions.iter().zip(labels).enumerate() {
            let id = s.id;
            // Don't undo manual scrolling on a normal repaint.
            if resized && id == self.active {
                self.tab_scroll.scroll_to_item(index);
            }
            let start = w.pixel_snap(edge);
            edge += layout.fit(preferred(name_width), minimum(name_width));
            let width = w.pixel_snap(edge) - start;
            let truncated = name_width > width - fixed - (tab_padding + tab_gap) * 2.;
            let previous_inactive = if index == 0 {
                layout.vault && self.active != 0
            } else {
                self.active != self.sessions[index - 1].id
            };
            let button = tab(
                ("tab", id).into(),
                id,
                previous_inactive && self.active != id,
            )
            .w(width)
            .px(tab_padding)
            .gap(tab_gap)
            .aria_label(name.clone())
            .when(truncated, |b| {
                let full_name = name.clone();
                b.tooltip(move |_, c| c.new(|_| Hint(full_name.clone(), p)).into())
            })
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
            .child(div().mt(px(2.)).flex_shrink_0().child(motion::status_dot(
                s,
                self.active == id,
                p,
            )))
            .child(
                div()
                    .mt(px(2.))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle()
                    .child(name),
            )
            .child(
                self.ib(cx, "关闭标签页", "x", false, move |a, w, c| {
                    a.request_close(id, w, c)
                })
                .size(px(18.))
                .mt(px(2.))
                .when(id != self.active, |b| {
                    b.opacity(0.).group_hover("title-tab", |s| s.opacity(1.))
                }),
            );
            // scroll_to_item reveals the entire outline. Only the transparent
            // margins overlap, so adjacent buttons keep separate hit targets.
            tabs = tabs.child(
                row()
                    .flex_shrink_0()
                    .px(corner_overhang)
                    .when(index > 0, |item| item.ml(-corner_overhang * 2.))
                    .child(button),
            );
        }
        let vault = tab("vault".into(), 0, false)
            .aria_label("连接库")
            .child(
                div()
                    .mt(px(2.))
                    .child(ico("layout-grid", 14., p.dim).when_else(
                        self.active == 0,
                        |icon| icon.text_color(rgb(p.tab_accent)),
                        |icon| icon.group_hover("title-tab", move |s| s.text_color(rgb(p.text))),
                    )),
            )
            .child(div().mt(px(2.)).w(vault_label).child("连接库"));
        let caption_button = |button: Stateful<Div>| button.size(content_height).rounded(px(0.));
        let window_controls = row()
            .flex_shrink_0()
            .child(caption_button(self.ib(
                cx,
                "最小化",
                "minus",
                false,
                |_, w, _| w.minimize_window(),
            )))
            .child(
                caption_button(self.ib(
                    cx,
                    "最大化或还原",
                    if w.is_maximized() { "copy" } else { "square" },
                    false,
                    |_, w, _| w.zoom_window(),
                ))
                .window_control_area(WindowControlArea::Max),
            )
            .child(caption_button(self.ib(
                cx,
                "关闭窗口",
                "x",
                false,
                |a, w, c| {
                    if a.sessions.is_empty() {
                        w.remove_window()
                    } else {
                        a.show(Modal::Quit, w, c)
                    }
                },
            )));
        row()
            .h(content_height)
            .flex_shrink_0()
            .pl(left)
            .gap(bar_gap)
            .bg(rgb(p.bar))
            .when(layout.logo, |bar| {
                bar.child(wordmark(self, w, cx).h(button_height))
            })
            .child(
                row()
                    .id("title-tabs")
                    .role(Role::TabList)
                    .aria_label("标签页")
                    .flex_shrink_0()
                    .when(layout.vault, |group| group.child(vault))
                    .when(!self.sessions.is_empty(), |group| {
                        group.child(self.tab_group(tabs, arrow_width, button_height, cx))
                    }),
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
            .when_some(task, |bar, (text, color)| {
                bar.child(
                    action(cx, "展开侧栏查看任务", Self::toggle_side)
                        .px(px(8.))
                        .h(px(28.))
                        .max_w(task_width)
                        .rounded(px(7.))
                        .hover(move |v| v.bg(rgb(p.hover)))
                        .child(label(text, 12., color).truncate()),
                )
            })
            .when_some(side_toggle, |bar, alt| {
                let (hint, icon) = match (self.prefs.sidebar, alt) {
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
                self.menu_button(cx, "设置", "sliders-horizontal", Popup::Settings(None))
                    .h(button_height)
                    .mr(settings_margin),
            )
            .child(window_controls)
    }
    pub(super) fn connection_state(&self, t: &Session) -> (&'static str, u32, Option<String>) {
        let p = self.p;
        if t.agent
            .as_ref()
            .is_some_and(|a| a.control == crate::agent::Control::Stopped)
        {
            ("已停止", p.dim, None)
        } else if t.term.online {
            let ms = self.connection_latency(t);
            let (text, color) = latency_label(ms, p);
            ("已连接", color, Some(text))
        } else if t.failed.is_some() {
            ("已断开", p.bad, None)
        } else if t.reconnecting {
            ("正在重连", p.warn, None)
        } else {
            ("连接中", p.info, None)
        }
    }

    fn connection_latency(&self, t: &Session) -> Option<u64> {
        t.term
            .online
            .then(|| self.get(t.ssh_id()).and_then(|s| s.latency_ms))
            .flatten()
    }

    pub(super) fn connection_badge(&self, t: &Session, cx: &Context<Self>) -> Div {
        let p = self.p;
        let (state, color, latency) = self.connection_state(t);
        let value = latency.as_deref().unwrap_or(state);
        let strength = signal_strength(self.connection_latency(t));
        let heights = [3., 6., 9.];
        // Center the 9 px bars with 1 px below them so their base sits 4 px below center.
        let mut signal = row().items_end().gap(px(1.5)).mb(px(1.));
        for (index, height) in heights.into_iter().enumerate() {
            let bar = div()
                .w(px(2.5))
                .h(px(height))
                .rounded(px(0.75))
                .when(index < strength, |bar| bar.bg(rgb(color)))
                .when(index >= strength, |bar| {
                    bar.bg(Hsla::from(rgb(p.quiet)).opacity(0.3))
                });
            signal = signal.child(bar);
        }
        self.popup_button(cx, "ssh-latency", Popup::Connection, |button| {
            button
                .aria_label(format!("连接详情 · {value}"))
                .h(px(24.))
                .min_w(px(0.))
                .max_w(px(94.))
                .justify_center()
                .items_center()
                .gap(px(6.))
                .px(px(5.))
                .rounded(px(5.))
                .bg(rgb(p.term).alpha(0.92))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(signal)
                .child(
                    label(value.to_owned(), 12., p.quiet)
                        .truncate()
                        .font_family("Consolas"),
                )
        })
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
        self.poll_performance(false);
        self.store();
        w.focus(&self.focus, cx)
    }
    pub(super) fn query_prediction(&mut self) -> bool {
        if !self.prefs.autocomplete {
            return false;
        }
        let id = self.active;
        let Some(t) = self.tab(id).filter(|s| s.agent.is_none() && s.term.online) else {
            return false;
        };
        if t.term.prediction.querying() {
            return true;
        }
        let cwd = if t.pending_cwd.is_none() { &t.cwd } else { "" };
        let Some((token, query)) = t.term.request_prediction(cwd, &t.home) else {
            return false;
        };
        let state = self.state.clone();
        let tx = self.tx.clone();
        self.state.run(async move {
            let result = state.lookup(id, query).await;
            let _ = tx.try_send(Msg::Suggestions(id, token, result));
        });
        true
    }
    fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let key = k.key.as_str();
        let m = k.modifiers;
        let ctrl = m.control;
        let id = self.active;
        if self.popup.is_some() {
            if key == "escape" {
                self.popup = match self.popup {
                    Some((Popup::Themes | Popup::Settings(Some(_)), target)) => {
                        Some((Popup::Settings(None), target))
                    }
                    _ => None,
                };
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
                    // Private keys are stored last but appear above the username.
                    let order: &[usize] = match self.modal {
                        Some(Modal::Form(_)) if self.key => &[0, 1, 2, 5, 3, 4],
                        Some(Modal::Form(_)) => &[0, 1, 2, 3, 4],
                        _ => &[0],
                    };
                    let current = order
                        .iter()
                        .position(|&i| self.fields[i].read(cx).focus_handle.is_focused(w));
                    let next = if m.shift {
                        (current.unwrap_or(0) + order.len() - 1) % order.len()
                    } else {
                        current.map_or(0, |i| (i + 1) % order.len())
                    };
                    w.focus(&self.fields[order[next]].read(cx).focus_handle.clone(), cx)
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(help) = &self.help {
            let field = help.query.read(cx);
            if field.focus_handle.is_focused(w) && field.composing() {
                return;
            }
            if key == "escape" {
                if field.content.is_empty() {
                    self.select(0, w, cx);
                } else {
                    self.clear_query(w, cx);
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if id == 0 && ctrl && key == "f" && !m.alt && !m.shift {
            let field = if let Some(help) = &self.help {
                &help.query
            } else if !self.connections.is_empty() {
                self.vault_scroll.set_offset(Point::default());
                &self.query
            } else {
                return;
            };
            w.focus(&field.read(cx).focus_handle.clone(), cx);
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
                "down"
                    if self.prefs.sidebar_view == SidebarView::Files
                        && !ctrl
                        && !m.alt
                        && !m.shift =>
                {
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
                    "0" => prefs::DEFAULT_FONT,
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
            } else if self.prefs.autocomplete
                && ((key == "space"
                    && ctrl
                    && !m.shift
                    && !m.alt
                    && !m.platform
                    && self.query_prediction())
                    || self.terminal().is_some_and(|t| t.prediction_key(k)))
            {
                if key == "f2" {
                    if let Some(t) = self
                        .current()
                        .filter(|s| s.term.prediction.suffix().is_none())
                    {
                        self.note(if t.term.prediction.list {
                            "自动补全 · 候选列表"
                        } else {
                            "自动补全 · 行内预测"
                        });
                    }
                }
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
        #[cfg(feature = "smoke")]
        super::smoke::start_frame();
        self.p = theme::resolve(self.prefs.theme, w.appearance());
        let p = self.p;
        if cx.try_global() != Some(&p.input) {
            cx.set_global(p.input);
        }
        let focused = self.focus.is_focused(w) && self.modal.is_none() && self.popup.is_none();
        if let Some(t) = self.sessions.iter_mut().find(|s| s.id == self.active) {
            let scope = t.command_scope.as_deref();
            t.term
                .prediction
                .enable(self.prefs.autocomplete && scope.is_some() && t.agent.is_none());
            let history = scope.map(|s| self.prefs.history(s)).unwrap_or_default();
            let sources = crate::terminal::completion::Sources {
                history,
                cwd: if t.pending_cwd.is_none() { &t.cwd } else { "" },
                home: &t.home,
                cached: &|path| t.directories.get(path),
            };
            t.term.update_prediction(sources, focused);
        }
        if let Some(help) = &mut self.help {
            help.refresh(cx);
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
        } else if let Some(help) = &self.help {
            self.help_page(help, w, cx).into_any_element()
        } else {
            self.vault(w, cx).into_any_element()
        };
        let mut root = col()
            .relative()
            .size_full()
            .overflow_hidden()
            .font_family(UI_FONT)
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
            );
        let inline = matches!(&self.modal, Some(Modal::Name(tab, Some(path))) if self.prefs.sidebar && self.prefs.sidebar_view == SidebarView::Files && self.active == *tab && self.current().is_some_and(|t| t.files.iter().any(|e| &e.path == path)));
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
            // Cap by complete lines, leaving room for connection actions above.
            let lines = if connection.is_some() {
                5.
            } else {
                (f32::from(w.viewport_size().height) * 0.3 / 19.).floor()
            };
            let max_text_height = px(19. * lines);
            let toast = row()
                .occlude()
                .items_start()
                .pl(px(14.))
                .pr(px(8.))
                .py(px(9.))
                .gap(px(10.))
                .max_w(px(540.).min(w.viewport_size().width - px(32.)))
                .rounded(px(11.))
                .shadow_lg()
                .bg(rgb(p.popup))
                .child(
                    ico(
                        if *err { "circle-x" } else { "circle-check" },
                        17.,
                        if *err { p.bad } else { p.online },
                    )
                    .mt(px(4.)),
                )
                .child(
                    label(msg.trim().to_owned(), 13., p.text)
                        .id("toast-message")
                        .mt(px(3.))
                        .min_w_0()
                        .max_h(max_text_height)
                        .overflow_y_scroll(),
                )
                .child(
                    self.ib(cx, "关闭提示", "x", false, |a, _, _| a.toast = None)
                        .size(px(25.)),
                );
            root = root.child(window_row().bottom(px(24.)).child(toast).with_animation(
                "toast-open",
                Animation::new(Duration::from_millis(150)),
                move |v, t| {
                    let ease = 1. - (1. - t).powi(3);
                    v.opacity(ease * fade).bottom(px(18. + 6. * ease))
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
    use super::{latency_label, signal_strength, theme};

    #[test]
    fn latency_label_handles_thresholds_and_missing_samples() {
        let p = theme::DARK;
        for (ms, text, color) in [
            (None, "-- ms", p.dim),
            (Some(0), "<1 ms", p.online),
            (Some(99), "99 ms", p.online),
            (Some(100), "100 ms", p.warn),
            (Some(200), "200 ms", p.warn),
            (Some(201), "201 ms", p.bad),
        ] {
            assert_eq!(latency_label(ms, p), (text.to_owned(), color));
        }
    }

    #[test]
    fn signal_strength_uses_three_latency_bands() {
        assert_eq!(signal_strength(None), 1);
        assert_eq!(signal_strength(Some(0)), 3);
        assert_eq!(signal_strength(Some(99)), 3);
        assert_eq!(signal_strength(Some(100)), 2);
        assert_eq!(signal_strength(Some(200)), 2);
        assert_eq!(signal_strength(Some(201)), 1);
    }
}
