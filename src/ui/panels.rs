use super::controls::*;
use super::*;
const SIDEBAR_HEADER: f32 = 49.;
const FILTER_HEIGHT: f32 = 42.;
const PATH_HEIGHT: f32 = 32.;
pub(super) const FILE_HEIGHT: f32 = 32.;
const SIDEBAR_INSET: f32 = 15.;
const ANCESTOR_BUTTON: f32 = 24.;
const ROOT_WIDTH: f32 = 20.;
const PATH_LEADING: f32 = 5.;
pub(super) const PATH_MARGIN: f32 = 12.;
const SEPARATOR_WIDTH: f32 = 6.;

// Keep the current directory visible, then fit as many whole ancestors as possible.
// Only reserve the overflow button if the complete path does not fit.
fn path_start(parts: &[&str], width: f32, w: &Window) -> usize {
    let mut start = parts.len().saturating_sub(1);
    let mut used = 0.;
    for (i, part) in parts.iter().enumerate().rev() {
        let mut face = font("Segoe UI");
        if i == parts.len() - 1 {
            face.weight = FontWeight::SEMIBOLD;
        }
        let text = part.replace(['\n', '\r'], " ");
        let run = TextRun {
            font: face,
            len: text.len(),
            ..Default::default()
        };
        let line = w
            .text_system()
            .shape_line(text.into(), px(13.), &[run], None);
        used += f32::from(line.width()).ceil() + 10.;
        if i > 0 {
            used += SEPARATOR_WIDTH;
        }
        if used > width {
            return start;
        }
        if used + ANCESTOR_BUTTON <= width {
            start = i;
        }
    }
    0
}

struct CommandPreview(SharedString, Palette);
impl Render for CommandPreview {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.1;
        col()
            .max_w(px(480.).min(w.viewport_size().width - px(24.)))
            .max_h(w.viewport_size().height * 0.5)
            .overflow_hidden()
            .p(px(12.))
            .rounded(px(9.))
            .bg(rgb(p.popup))
            .shadow_lg()
            .gap(px(4.))
            .child(
                label(self.0.clone(), 13., p.text)
                    .font_family("Consolas")
                    .line_height(px(18.)),
            )
            .child(label("单击插入 · 右键更多操作", 11., p.dim))
    }
}
fn busy_icon(p: Palette, cx: &App) -> Svg {
    ico("refresh-cw", 14., p.accent).when(!cx.reduce_motion(), |icon| {
        icon.with_timed_transformation(
            TimedTransformation::rotation(Duration::from_millis(1200), Transformation::default())
                .with_max_fps(30.),
        )
    })
}

impl Rusth {
    pub(super) fn connection_panel(&self, t: &Session, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let mut panel = floating_panel(p).w(px(412.)).gap(px(14.)).p(px(22.)).child(
            row()
                .gap(px(9.))
                .child(if t.failed.is_some() {
                    ico("circle-x", 18., p.bad)
                } else {
                    busy_icon(p, cx).size(px(17.))
                })
                .child(
                    label(self.connection_state(t).0, 17., p.text)
                        .line_height(px(23.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(spacer())
                .child(label(t.c.name.clone(), 13., p.dim).min_w_0().truncate()),
        );
        if let Some(err) = &t.failed {
            let c = t.c.clone();
            let h = c.clone();
            panel = panel
                .child(
                    label(err.trim().to_owned(), 13., p.dim)
                        .id("connection-error")
                        .max_h(px(133.))
                        .overflow_y_scroll(),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .justify_end()
                        .child(self.btn(
                            cx,
                            "修改凭据",
                            ButtonKind::Secondary,
                            move |a, w, cx| {
                                a.show(
                                    Modal::Password(h.clone(), Some(LoginTarget::Replace(id))),
                                    w,
                                    cx,
                                )
                            },
                        ))
                        .child(self.btn(cx, "重试", ButtonKind::Primary, move |a, w, cx| {
                            a.start(c.clone(), None, Some(LoginTarget::Replace(id)), None, w, cx)
                        }))
                        .child(
                            self.btn(cx, "关闭", ButtonKind::Secondary, move |a, w, cx| {
                                a.close(id, w, cx)
                            }),
                        ),
                )
        } else {
            for (i, name) in ["建立传输", "核对主机密钥", "身份验证", "打开会话"]
                .into_iter()
                .enumerate()
            {
                panel = panel.child(
                    row()
                        .gap(px(9.))
                        .child(ico(
                            if t.stage > i { "circle-check" } else { "clock" },
                            15.,
                            if t.stage > i {
                                p.online
                            } else if t.stage == i {
                                p.accent
                            } else {
                                p.quiet
                            },
                        ))
                        .child(label(
                            name,
                            13.,
                            if i <= t.stage { p.text } else { p.quiet },
                        )),
                )
            }
            if let Some((h, changed)) = t.trust.clone() {
                panel = panel.child(self.btn(
                    cx,
                    "核对主机指纹",
                    ButtonKind::Primary,
                    move |a, w, c| a.show(Modal::Host(id, h.clone(), changed), w, c),
                ))
            }
            panel = panel.child(self.btn(
                cx,
                "取消连接",
                ButtonKind::Secondary,
                move |a, w, c| a.close(id, w, c),
            ))
        }
        window_row().top_0().bottom_0().child(panel)
    }
    pub(super) fn sidebar_width(&self, w: &Window) -> f32 {
        self.prefs
            .sidebar_width()
            .min(f32::from(w.viewport_size().width) * 0.56)
    }
    fn scroll_terminal(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.terminal() else { return };
        let n = t.wheel_lines(e);
        if n == 0 {
            return;
        }
        if !t.mouse(
            e.position,
            if n > 0 { 64 } else { 65 },
            false,
            e.modifiers.shift,
        ) {
            if t.alt() {
                t.raw(
                    if n > 0 { "\x1b[A" } else { "\x1b[B" }
                        .repeat(n.unsigned_abs().min(16) as usize),
                )
            } else {
                t.scroll(n)
            }
        }
        cx.notify()
    }
    pub(super) fn workspace(&self, t: &Session, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let width = f32::from(w.viewport_size().width);
        let sw = self.sidebar_width(w);
        let narrow = width - sw < 412.;
        let side = self.prefs.sidebar && t.agent.is_none();
        let badge_allowed = t.term.online && !(side && narrow);
        let show_badge = badge_allowed && t.term.badge_clear();
        let view = cx.entity();
        let show_minimap = t.term.markers.len() > 2 && !t.term.alt();
        let margin = px(20.);
        let minimap_width = px(26.);
        let mut surface = div()
            .absolute()
            .left(margin)
            .right(if show_minimap {
                margin + minimap_width
            } else {
                margin
            })
            .top(px(14.))
            .bottom(px(14.))
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, e: &MouseDownEvent, w, c| {
                    a.editing_path = false;
                    w.focus(&a.focus, c);
                    if let Some(t) = a.terminal() {
                        t.start_select(e)
                    }
                    c.notify()
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|a, e: &MouseDownEvent, w, c| {
                    w.focus(&a.focus, c);
                    a.popup = Some((Popup::Terminal, MenuAnchor::Pointer(e.position)));
                    c.notify()
                }),
            )
            .on_scroll(cx.listener(Self::scroll_terminal));
        surface = surface.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, c| {
                    let focus = view.read(c).focus.clone();
                    let focused = focus.is_focused(w) && view.read(c).modal.is_none();
                    if focused {
                        w.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), c)
                    }
                    view.update(c, |a, c| {
                        if let Some(t) = a.sessions.iter_mut().find(|t| t.id == id) {
                            let resized = bounds != t.term.rect;
                            t.term.paint(bounds, &a.prefs, a.p, focused, w, c);
                            if resized || (badge_allowed && show_badge != t.term.badge_clear()) {
                                c.notify();
                            }
                        }
                    })
                },
            )
            .size_full(),
        );
        let mut host = div()
            .relative()
            .size_full()
            .min_w_0()
            .flex_1()
            .bg(rgb(p.term))
            .when(side && !narrow, |host| host.rounded_tr(px(11.)))
            .overflow_hidden()
            .child(surface);
        if t.term.scrollable() {
            let (top, h) = t.term.scroll_info();
            host = host.child(
                div()
                    .id("term-scroll")
                    .absolute()
                    .right(px(4.))
                    .top(px(14.))
                    .bottom(px(14.))
                    .w(px(10.))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|a, e: &MouseDownEvent, _, c| {
                            if let Some(t) = a.terminal() {
                                t.grab_scrollbar(e.position.y);
                                c.notify()
                            }
                        }),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(2.))
                            .top(px(top))
                            .w(px(6.))
                            .h(px(h))
                            .rounded_full()
                            .bg(Hsla::from(rgb(p.fg)).opacity(0.22)),
                    ),
            )
        }
        if t.term.scrolled() {
            host = host.child(
                self.ib(cx, "滚动到底部", "arrow-down", false, |a, _, _| {
                    if let Some(t) = a.terminal() {
                        t.follow()
                    }
                })
                .absolute()
                .bottom(px(18.))
                .right(px(55.))
                .bg(rgb(p.raised)),
            )
        }
        if show_minimap {
            let cap =
                (((f32::from(w.viewport_size().height) - super::views::TITLE_BAR_HEIGHT - 86.)
                    / 14.) as usize)
                    .clamp(6, 40);
            let start = t.term.markers.len().saturating_sub(cap);
            let mut ticks = col()
                .absolute()
                .top(px(43.))
                .bottom(px(43.))
                .right(margin)
                .w(minimap_width)
                .justify_center();
            for (i, m) in t.term.markers.iter().enumerate().skip(start) {
                let dist = t.term.hover.map_or(10, |h| i.abs_diff(h));
                let width = match dist {
                    0 => 22.,
                    1 => 16.,
                    2 => 12.,
                    _ => 9.,
                };
                let color = if m.status.is_some_and(|code| code != 0)
                    || m.command.starts_with("rm ")
                    || m.command.starts_with("sudo rm ")
                {
                    p.bad
                } else if dist == 0 {
                    p.accent
                } else {
                    p.fg
                };
                ticks = ticks.child(
                    action(cx, ("tick", i), move |a, w, c| {
                        if let Some(t) = a.terminal() {
                            t.jump_to(i)
                        }
                        w.focus(&a.focus, c)
                    })
                    .relative()
                    .w(px(26.))
                    .h(px(14.))
                    .pr(px(4.))
                    .justify_end()
                    .on_hover(cx.listener(move |a, b: &bool, _, c| {
                        if let Some(t) = a.terminal() {
                            if *b {
                                t.hover = Some(i)
                            } else if t.hover == Some(i) {
                                t.hover = None
                            }
                        }
                        c.notify()
                    }))
                    .child(
                        div()
                            .w(px(width))
                            .h(px(2.))
                            .rounded(px(2.))
                            .bg(Hsla::from(rgb(color)).opacity([1., 0.68, 0.52, 0.3][dist.min(3)])),
                    )
                    .when(dist == 0, |b| {
                        let mut preview = m.command.clone();
                        if let Some(code) = m.status {
                            preview.push_str(&format!("  ·  退出码 {code}"));
                        }
                        if let Some(duration) = m.duration {
                            preview.push_str(&format!("  ·  {:.2}s", duration.as_secs_f32()));
                        }
                        let width = (preview.chars().count() as f32 * 8.0 + 22.).clamp(64., 340.);
                        b.child(
                            label(preview, 12., p.text)
                                .font_family("Consolas")
                                .absolute()
                                .right(px(36.))
                                .w(px(width))
                                .truncate()
                                .py(px(5.))
                                .px(px(8.))
                                .bg(rgb(p.popup))
                                .rounded(px(7.))
                                .shadow_md(),
                        )
                    }),
                )
            }
            host = host.child(ticks)
        }
        if show_badge {
            // Part of the badge sits outside the grid. Handle its whole hitbox
            // here and block the grid underneath from scrolling a second time.
            host = host.child(
                self.connection_badge(t, cx)
                    .absolute()
                    .top(px(8.))
                    .right(px(14.))
                    .occlude()
                    .on_scroll(cx.listener(Self::scroll_terminal)),
            );
        }
        if t.term.prediction.panel_open() {
            host = host.child(
                self.prediction_list(t, w, cx)
                    .absolute()
                    .ml(margin)
                    .mt(px(14.)),
            );
        }
        let mut workspace = row()
            .relative()
            .size_full()
            .bg(rgb(p.sidebar_bg))
            .child(host);
        if side {
            workspace = workspace
                .child(
                    self.sidebar(t, sw, w, cx)
                        .w(px(sw))
                        .when(narrow, |s| {
                            s.absolute().right_0().top_0().bottom_0().shadow_lg()
                        })
                        .with_animation(
                            ("sidebar-open", self.prefs.sidebar_view as usize),
                            Animation::new(Duration::from_millis(130)),
                            |v, t| v.opacity(1. - 0.18 * (1. - t).powi(3)),
                        ),
                )
                .child(
                    div()
                        .id("seam")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(sw - 4.))
                        .w(px(8.))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|a, _, _, _| a.side_drag = true),
                        ),
                )
        }
        workspace
    }
    fn prediction_list(&self, t: &Session, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let term = &t.term;
        let pred = &term.prediction;
        let (x, y) = term.cursor_offset();
        let width = f32::from(term.rect.size.width).min(488.);
        let visible = pred.visible_rows();
        let height = 32. * visible.len() as f32 + 42.;
        let bottom = y + term.lh + 5.;
        let top = if bottom + height <= f32::from(term.rect.size.height) {
            bottom
        } else {
            (y - height - 16.).max(0.)
        };
        let mut panel = floating_panel(p)
            .w(px(width))
            .on_scroll(cx.listener(|a, e: &ScrollEvent, _, c| {
                if let Some(t) = a.terminal() {
                    t.scroll_predictions(e);
                    c.stop_propagation();
                    c.notify();
                }
            }))
            .top(px(top))
            .left(px(x.min((f32::from(term.rect.size.width) - width).max(0.))))
            .border_1()
            .border_color(rgb(p.edge))
            .p(px(5.));
        for i in visible {
            let item = &pred.rows()[i];
            let active = pred.selected == i;
            let id = t.id;
            let command = item.command.clone();
            let preview = SharedString::from(command.clone());
            let text = StyledText::new(command.clone()).with_highlights([(
                0..pred.prefix().len(),
                HighlightStyle {
                    color: Some(rgb(p.accent).into()),
                    ..Default::default()
                },
            )]);
            panel = panel.child(
                action(
                    cx,
                    SharedString::from(format!("prediction-{i}")),
                    move |a, w, _| {
                        if a.active == id && a.prefs.autocomplete && a.focus.is_focused(w) {
                            if let Some(t) = a.terminal() {
                                t.click_prediction(i, &command);
                            }
                        }
                    },
                )
                .h(px(32.))
                .flex_shrink_0()
                .gap(px(12.))
                .px(px(10.))
                .rounded(px(6.))
                .when(preview.chars().count() > 32, |r| {
                    r.tooltip(move |_, c| c.new(|_| Hint(preview.clone(), p)).into())
                })
                .when(active, |r| r.bg(rgb(p.selected)))
                .when(!active, |r| r.hover(move |s| s.bg(rgb(p.hover))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(crate::terminal::terminal_font(w))
                        .text_size(px(14.))
                        .text_color(rgb(p.text))
                        .child(text),
                )
                .child(label(item.label, 12., if active { p.text } else { p.dim }).flex_shrink_0()),
            );
        }
        panel.child(
            row()
                .h(px(30.))
                .px(px(10.))
                .justify_between()
                .child(label(
                    if pred.querying() {
                        "正在查询远端…    Esc 取消"
                    } else if pred.rows().is_empty() {
                        "没有匹配的远端候选    Esc 隐藏"
                    } else {
                        "↑ ↓ 选择    → 补全    Esc 隐藏"
                    },
                    12.,
                    p.dim,
                ))
                .child(label(
                    if pred.rows().len() > 7 {
                        format!("{}/{}    F2 行内", pred.selected + 1, pred.rows().len())
                    } else {
                        "F2 行内".to_owned()
                    },
                    12.,
                    p.dim,
                )),
        )
    }
    fn sidebar_header(&self, t: &Session, width: f32, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let compact = width <= 337.;
        let tool_width = if compact { 30. } else { 34. };
        // Reserve space for all three file tools even on pages with two.
        let tab_width = if compact {
            (width - 120.) / 3.
        } else {
            ((width - 141.) / 3.).min(88.)
        };
        let view = self.prefs.sidebar_view;
        let mut tabs = row().flex_shrink_0();
        for (mode, name, glyph) in [
            (SidebarView::Files, "文件", "folder"),
            (SidebarView::Commands, "命令", "terminal"),
            (SidebarView::Performance, "性能", "pulse"),
        ] {
            let active = mode == view;
            tabs = tabs.child(
                action(cx, name, move |a, w, c| {
                    if a.prefs.sidebar_view != mode {
                        a.prefs.sidebar_view = mode;
                        a.store();
                    }
                    a.filter_open = false;
                    a.editing_path = false;
                    a.filter.update(c, |f, c| f.set("", c));
                    a.poll_performance(false);
                    w.focus(&a.file_focus, c)
                })
                .aria_label(name)
                .aria_selected(active)
                .group(name)
                .h(px(28.))
                .w(px(tab_width))
                .justify_center()
                .gap(px(if compact { 4. } else { 6. }))
                .rounded_full()
                .text_color(rgb(p.dim))
                .when_else(
                    active,
                    |v| {
                        v.bg(rgb(p.hover))
                            .text_color(rgb(p.text))
                            .font_weight(FontWeight::SEMIBOLD)
                    },
                    |v| v.hover(move |s| s.bg(sidebar_hover(p)).text_color(rgb(p.text))),
                )
                .child(
                    ico(glyph, 15., if active { p.text } else { p.dim })
                        .group_hover(name, move |s| s.text_color(rgb(p.text))),
                )
                .child(name),
            );
        }
        let tool =
            |button: Stateful<Div>, title: &'static str, glyph: &'static str, active: bool| {
                let color = if !active {
                    p.dim
                } else if glyph == "ellipsis" {
                    p.text
                } else {
                    p.accent
                };
                button
                    .aria_label(title)
                    .group(title)
                    .w(px(tool_width))
                    .h(px(28.))
                    .flex_shrink_0()
                    .justify_center()
                    .rounded_full()
                    .when_else(
                        active,
                        |b| b.bg(rgb(p.hover)),
                        |b| {
                            b.hover(move |s| s.bg(sidebar_hover(p)))
                                .active(move |s| s.bg(rgb(p.hover)))
                        },
                    )
                    .child(ico(glyph, 15., color).when(!active, |img| {
                        img.group_hover(title, move |s| s.text_color(rgb(p.text)))
                    }))
                    .tooltip(move |_, c| c.new(|_| Hint(title.into(), p)).into())
            };
        let mut tools = row().flex_shrink_0().rounded_full().bg(rgb(p.sidebar_bg));
        if view != SidebarView::Performance {
            tools = tools.child(tool(
                action(cx, "搜索", Self::toggle_filter),
                "搜索",
                "search",
                self.filter_open,
            ));
        }
        tools = match view {
            SidebarView::Files => {
                let reload = if t.listing.is_some() {
                    tool(
                        action(cx, "取消目录加载 · Esc", move |a, _, _| {
                            a.cancel_listing(id)
                        }),
                        "取消目录加载 · Esc",
                        "x",
                        false,
                    )
                } else {
                    tool(
                        action(cx, "刷新 · F5", move |a, _, _| a.refresh_files(id)),
                        "刷新 · F5",
                        "refresh-cw",
                        false,
                    )
                };
                let open = matches!(self.popup, Some((Popup::Files, _)));
                tools.child(reload).child(self.popup_button(
                    cx,
                    "更多远程文件操作",
                    Popup::Files,
                    |b| tool(b.aria_expanded(open), "更多远程文件操作", "ellipsis", open),
                ))
            }
            SidebarView::Commands => tools.child(tool(
                action(cx, "添加常用命令", |a, w, c| {
                    a.show(Modal::Snippet(a.active, None), w, c)
                }),
                "添加常用命令",
                "plus",
                false,
            )),
            SidebarView::Performance => {
                let paused = t.performance.paused;
                let (title, glyph) = if paused {
                    ("继续采样", "play")
                } else {
                    ("暂停采样", "pause")
                };
                tools
                    .child(tool(
                        action(cx, title, Self::toggle_sampling),
                        title,
                        glyph,
                        paused,
                    ))
                    .child(tool(
                        action(cx, "刷新性能数据", |a, w, c| {
                            a.poll_performance(true);
                            w.focus(&a.file_focus, c);
                        }),
                        "刷新性能数据 · F5",
                        "refresh-cw",
                        false,
                    ))
            }
        };
        row()
            .h(px(SIDEBAR_HEADER))
            .flex_shrink_0()
            .px(px(if compact { 8. } else { 10. }))
            .child(
                row()
                    .w_full()
                    .h(px(34.))
                    .p(px(3.))
                    .rounded_full()
                    .bg(rgb(p.sidebar_switch.track))
                    .justify_between()
                    .child(tabs)
                    .child(tools),
            )
    }
    fn sidebar(&self, t: &Session, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let mut panel = col()
            .relative()
            .track_focus(&self.file_focus)
            .h_full()
            .flex_shrink_0()
            .bg(rgb(p.sidebar_bg))
            .child(self.sidebar_header(t, width, cx));
        if self.prefs.sidebar_view == SidebarView::Performance {
            let panel = self.performance_panel(panel, t, width, w, cx);
            return self.job_footer(panel, t, w, cx);
        }
        if self.filter_open {
            panel = panel.child(
                row()
                    .px(px(12.))
                    .h(px(FILTER_HEIGHT))
                    .pb(px(10.))
                    .flex_shrink_0()
                    .gap(px(4.))
                    .child(self.field_box(&self.filter, w, cx).h(px(PATH_HEIGHT)))
                    .child(self.ib(cx, "收起搜索", "x", false, Self::toggle_filter)),
            )
        }
        if self.prefs.sidebar_view == SidebarView::Commands {
            return self.job_footer(panel.child(self.command_panel(cx)), t, w, cx);
        }
        let path = t.path.clone();
        let mut nav = row()
            .mx(px(PATH_MARGIN))
            .h(px(PATH_HEIGHT))
            .flex_shrink_0()
            .pr(px(4.))
            .when(!self.editing_path, |r| r.pl(px(PATH_LEADING)));
        if self.editing_path {
            nav = nav.child(self.field_box(&self.path_input, w, cx).h(px(PATH_HEIGHT)))
        } else {
            let parts = path
                .split('/')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            // Side margins, inner padding, terminal action and root button.
            let start = path_start(
                &parts,
                width - 2. * PATH_MARGIN - PATH_LEADING - 4. - 30. - ROOT_WIDTH,
                w,
            );
            let mut crumb = action(cx, "path", |a, w, c| a.edit_path(w, c))
                .flex_1()
                .h_full()
                .min_w_0()
                .overflow_hidden();
            let mut prefix = String::new();
            for (i, part) in std::iter::once("/")
                .chain(parts.iter().copied())
                .enumerate()
            {
                if i > 0 {
                    prefix.push('/');
                    prefix.push_str(part);
                    if i <= start {
                        if i == 1 {
                            crumb = crumb.child(self.popup_button(
                                cx,
                                "展开上级目录",
                                Popup::Ancestors(start),
                                |b| {
                                    b.w(px(ANCESTOR_BUTTON))
                                        .h(px(26.))
                                        .justify_center()
                                        .rounded(px(5.))
                                        .hover(move |s| s.bg(rgb(p.hover)))
                                        .child(ico("ellipsis", 15., p.dim))
                                },
                            ));
                        }
                        continue;
                    }
                    if i > 1 {
                        crumb = crumb.child(
                            label("/", 13., p.quiet)
                                .w(px(SEPARATOR_WIDTH))
                                .flex_shrink_0(),
                        );
                    }
                }
                let current = i == parts.len();
                let to = if i == 0 {
                    "/".to_owned()
                } else {
                    prefix.clone()
                };
                let hint = if current {
                    format!("{to} · 编辑路径与收藏 · Ctrl+L")
                } else {
                    to.clone()
                };
                crumb = crumb.child(
                    action(cx, ("crumb", i), move |a, w, c| {
                        if current {
                            a.edit_path(w, c)
                        } else {
                            a.browse(id, to.clone())
                        }
                    })
                    .h(px(26.))
                    .px(px(5.))
                    .min_w_0()
                    .rounded(px(5.))
                    .when(i == 0, |v| v.w(px(ROOT_WIDTH)).justify_center())
                    .when(!current || i == 0, |v| v.flex_shrink_0())
                    .text_size(px(13.))
                    .text_color(rgb(if current { p.text } else { p.dim }))
                    .when(current, |v| {
                        v.font_weight(FontWeight::SEMIBOLD).cursor_text()
                    })
                    .hover(move |v| v.bg(rgb(p.hover)).text_color(rgb(p.accent)))
                    .active(move |v| v.bg(rgb(p.soft)))
                    .tooltip(move |_, c| c.new(|_| Hint(hint.clone().into(), p)).into())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(part.replace(['\n', '\r'], " ")),
                    ),
                );
            }
            nav = nav.child(crumb)
        }
        nav = nav.child(
            self.ib(cx, "在终端打开", "terminal", false, move |a, w, c| {
                a.open_cwd(&path, w, c)
            }),
        );
        panel = panel.child(nav).child(
            div()
                .h(px(1.))
                .mt(px(4.))
                .mb(px(5.))
                .mx(px(SIDEBAR_INSET))
                .flex_shrink_0()
                .bg(Hsla::from(rgb(p.line)).opacity(0.55)),
        );
        let visible = self.visible_files(cx);
        let count = visible.len();
        let selected_count = t
            .selection
            .indices
            .iter()
            .filter(|i| visible.binary_search(i).is_ok())
            .count();
        let view = cx.entity();
        let list = uniform_list(("files", id), count + 1, move |range, w, c| {
            view.update(c, |a, c| {
                let Some(t) = a.get(id) else { return vec![] };
                range
                    .filter_map(|i| {
                        if i == 0 {
                            Some(a.file_row(None, id, None, w, c))
                        } else {
                            let k = *visible.get(i - 1)?;
                            let row = a.file_row(t.files.get(k), id, Some(k), w, c);
                            let selected = &t.selection.indices;
                            let joins =
                                |at: usize| visible.get(at).is_some_and(|j| selected.contains(j));
                            // Join adjacent visible selections, including in filtered lists.
                            Some(row.when(selected.contains(&k), |r| {
                                r.when(i > 1 && joins(i - 2), |r| r.rounded_t(px(0.)))
                                    .when(joins(i), |r| r.rounded_b(px(0.)))
                            }))
                        }
                    })
                    .collect::<Vec<_>>()
            })
        })
        .track_scroll(&t.scroll)
        .size_full();
        if matches!(self.modal, Some(Modal::Name(_, Some(_)))) && !self.form_error.is_empty() {
            panel = panel.child(label(self.form_error.clone(), 12., p.bad).px(px(10.)));
        }
        if let Some((target, err, direction)) = &t.fs_error {
            let direction = *direction;
            let retry = target.clone();
            panel = panel.child(
                row()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(6.))
                    .mx(px(8.))
                    .mb(px(6.))
                    .rounded(px(8.))
                    .bg(Hsla::from(rgb(p.bad)).opacity(0.08))
                    .flex_shrink_0()
                    .child(ico("circle-x", 15., p.bad))
                    .child(
                        label(format!("无法读取 {target} · {err}"), 12., p.bad)
                            .id("list-error")
                            .flex_1()
                            .min_w_0()
                            .max_h(px(76.))
                            .overflow_y_scroll(),
                    )
                    .child(self.btn(cx, "重试", ButtonKind::Secondary, move |a, _, _| {
                        a.navigate(id, retry.clone(), direction)
                    })),
            );
        }
        let mut activity = t.file_activity(self.prefs.follow).map(|text| {
            row()
                .h(px(30.))
                .flex_shrink_0()
                .bg(rgb(p.soft))
                .px(px(11.))
                .gap(px(8.))
                .child(busy_icon(p, cx))
                .child(label(text, 12., p.accent).flex_1().min_w_0().truncate())
        });
        let empty_text =
            if count == 0 && activity.is_none() && t.fs_error.is_none() && t.term.online {
                Some(if self.filter.read(cx).content.is_empty() {
                    if t.path.is_empty() {
                        "按 F5 加载远程目录"
                    } else {
                        "空文件夹"
                    }
                } else {
                    "没有匹配的文件"
                })
            } else {
                None
            };
        panel = panel.child(
            div()
                .id("file-drop")
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .on_drop(cx.listener(|a, paths: &ExternalPaths, w, c| {
                    a.upload(paths.paths().to_vec(), w, c)
                }))
                .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(rgb(p.soft)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|a, e: &MouseDownEvent, _, c| {
                        a.popup = Some((Popup::Files, MenuAnchor::Pointer(e.position)));
                        c.notify()
                    }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |a, _, w, c| {
                        if let Some(t) = a.tab(id) {
                            t.selection = Selection::default();
                        }
                        a.editing_path = false;
                        w.focus(&a.file_focus, c);
                        c.notify()
                    }),
                )
                .child(
                    div()
                        .size_full()
                        .px(px(8.))
                        .child(list.when(t.changing_directory(), |v| v.opacity(0.42))),
                )
                .when(t.changing_directory(), |v| {
                    v.child(
                        col()
                            .absolute()
                            .inset_0()
                            .occlude()
                            .cursor_default()
                            .children(activity.take()),
                    )
                })
                .when_some(empty_text, |v, text| {
                    v.child(
                        label(text, 12., p.dim)
                            .absolute()
                            .top(px(FILE_HEIGHT + 8.))
                            .left(px(20.)),
                    )
                }),
        );
        // Keep the parent row and file hit targets stationary during background reads.
        if let Some(status) = activity {
            panel = panel.child(status);
        }
        if !t.changing_directory() && selected_count > 1 {
            panel = panel.child(
                row()
                    .flex_shrink_0()
                    .h(px(35.))
                    .px(px(9.))
                    .gap(px(3.))
                    .bg(rgb(p.soft))
                    .child(
                        label(format!("已选 {selected_count} 项"), 12., p.accent)
                            .flex_1()
                            .truncate(),
                    )
                    .child(self.ib(cx, "下载选中项", "download", false, Self::download_selected))
                    .child(self.ib(
                        cx,
                        "复制选中路径 · Ctrl+C",
                        "copy",
                        false,
                        Self::copy_selected,
                    ))
                    .child(self.ib(
                        cx,
                        "删除选中项 · Delete",
                        "trash-2",
                        false,
                        Self::delete_selected,
                    ))
                    .child(self.ib(cx, "清除选择", "x", false, move |a, _, _| {
                        if let Some(t) = a.tab(id) {
                            t.selection = Selection::default();
                        }
                    })),
            );
        }
        if !t.edits.is_empty() {
            let mut local = col()
                .id("local-changes")
                .max_h(px(164.))
                .overflow_y_scroll()
                .mx(px(8.))
                .my(px(6.))
                .rounded(px(8.))
                .bg(rgb(p.field))
                .p(px(10.))
                .child(label(format!("本地更改  {}", t.edits.len()), 12., p.dim));
            for (i, e) in t.edits.iter().enumerate() {
                let path = e.remote_path.clone();
                let path2 = path.clone();
                let ready = e.state == crate::local_edits::LocalEditState::Ready;
                local = local.child(
                    row()
                        .id(("edit", i))
                        .gap(px(6.))
                        .child(ico("file-pen-line", 14., p.warn))
                        .child(label(e.name.clone(), 12., p.text).flex_1().truncate())
                        .child(label(if ready { "已修改" } else { "检查中" }, 11., p.warn))
                        .when(ready, |v| {
                            v.child(self.ib(cx, "上传更改", "upload", false, move |a, _, _| {
                                a.job(id, Job::Return(path.clone()));
                            }))
                        })
                        .child(self.ib(cx, "放弃更改", "x", false, move |a, w, c| {
                            a.show(
                                Modal::Confirm(
                                    id,
                                    Job::Discard(path2.clone()),
                                    format!("放弃 {path2} 的本地修改？"),
                                ),
                                w,
                                c,
                            )
                        })),
                )
            }
            panel = panel.child(local)
        }
        panel = self.job_footer(panel, t, w, cx);
        if self.editing_path {
            panel = panel.child(self.path_dropdown(t, cx));
        }
        panel
    }
    fn path_dropdown(&self, t: &Session, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let favorites = self.prefs.favorites.get(&t.host().to_lowercase());
        let path_row = |path: String, index: Option<usize>| {
            let item = if let Some(i) = index {
                let target = path.clone();
                action(cx, ("fav", i), move |a, w, c| {
                    a.editing_path = false;
                    w.focus(&a.file_focus, c);
                    a.browse(id, target.clone())
                })
                .when(self.fav_index == Some(i), |v| v.bg(rgb(p.soft)))
                .hover(move |s| s.bg(rgb(p.hover)))
            } else {
                row().id("current-directory")
            };
            let item = item
                .h(px(30.))
                .flex_shrink_0()
                .pl(px(6.))
                .gap(px(6.))
                .rounded(px(5.));
            if path.is_empty() {
                return item.child(label("尚未加载", 12., p.dim));
            }
            let saved = favorites.is_some_and(|v| v.contains(&path));
            let text: SharedString = path.clone().into();
            item.child(
                label(text.clone(), 12., p.text)
                    .id("path-label")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .tooltip(move |_, c| c.new(|_| Hint(text.clone(), p)).into()),
            )
            .child(
                action(
                    cx,
                    ("toggle-favorite", index.map_or(0, |i| i + 1)),
                    move |a, _, _| a.toggle_favorite(path.clone()),
                )
                .aria_label(if saved { "取消收藏" } else { "收藏" })
                .size(px(28.))
                .flex_shrink_0()
                .justify_center()
                .rounded(px(5.))
                .hover(move |s| s.bg(rgb(p.soft)))
                .child(if saved {
                    ico("star-filled", 14., p.warn)
                } else {
                    ico("star", 14., p.dim)
                }),
            )
        };
        let drop = floating_panel(p)
            .absolute()
            .top(px(SIDEBAR_HEADER
                + PATH_HEIGHT
                + 6.
                + if self.filter_open { FILTER_HEIGHT } else { 0. }))
            .left(px(12.))
            .right(px(44.))
            .p(px(5.))
            .child(path_row(t.path.clone(), None));
        let favs = self.other_favorites(cx);
        if favs.is_empty() {
            return drop;
        }
        let mut list = col()
            .id("favorites")
            .border_t_1()
            .border_color(rgb(p.line))
            .max_h(px(181.))
            .overflow_y_scroll();
        for (i, path) in favs.into_iter().enumerate() {
            list = list.child(path_row(path, Some(i)));
        }
        drop.child(list)
    }
    fn job_footer(&self, mut panel: Div, t: &Session, w: &Window, cx: &Context<Self>) -> Div {
        let id = t.id;
        let p = self.p;
        if let Some(job) = &t.job {
            let flag = job.cancel.clone();
            let cancelling = flag.load(Ordering::Acquire);
            let color = job.flow.map_or(p.accent, |f| f.color(p));
            let text = if cancelling {
                "正在取消…".into()
            } else {
                job.status.clone()
            };
            let activity = row()
                .flex_shrink_0()
                .h(px(46.))
                .ml(px(16.))
                .mr(px(10.))
                .gap(px(9.))
                .when(!cancelling, |r| match job.flow {
                    Some(flow) => r.child(motion::task_icon(flow, job.percent.is_none(), p)),
                    None => r.child(busy_icon(p, cx)),
                })
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(5.))
                        .child(
                            label(text.clone(), 12., p.text)
                                .id("task-status")
                                .truncate()
                                .tooltip(move |_, c| {
                                    c.new(|_| Hint(text.clone().into(), p)).into()
                                }),
                        )
                        .when_some(job.percent.filter(|_| !cancelling), |v, value| {
                            v.child(motion::transfer_progress(id, value, color))
                        }),
                )
                .when(job.cancellable && !cancelling, |v| {
                    v.child(self.ib(cx, "取消操作", "x", false, move |_, _, _| {
                        flag.store(true, Ordering::Release)
                    }))
                });
            panel = panel.child(activity);
        }
        if let Some(pending) = &t.pending {
            let now = Instant::now();
            let bar = pending.indicator(now, w, cx, p);
            let name = pending.name.rsplit('/').next().unwrap_or(&pending.name);
            panel = panel.child(
                row()
                    .flex_shrink_0()
                    .mx(px(8.))
                    .my(px(6.))
                    .rounded(px(8.))
                    .bg(Hsla::from(rgb(p.warn)).opacity(0.09))
                    .gap(px(9.))
                    .p(px(8.))
                    .child(ico("clock", 15., p.warn))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(5.))
                            .child(
                                label(format!("{} {name}", pending.caption(now)), 12., p.warn)
                                    .truncate(),
                            )
                            .child(bar),
                    )
                    .child(self.btn(cx, "撤销", ButtonKind::Secondary, move |a, _, _| {
                        if let Some(t) = a.tab(id) {
                            t.pending = None;
                            t.tasks_open = false;
                        }
                    })),
            )
        }
        self.task_panel(panel, t, cx)
    }
    fn file_row(
        &self,
        e: Option<&RemoteEntry>,
        id: Id,
        index: Option<usize>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.p;
        let mut r = row()
            .id(("row", index.map_or(0, |n| n + 1)))
            .w_full()
            .h(px(FILE_HEIGHT))
            .rounded(px(7.))
            .px(px(11.))
            .gap(px(9.))
            .cursor_pointer();
        let t = self.get(id).unwrap();
        let selected = index.is_some_and(|i| t.selection.indices.contains(&i));
        r = r.when_else(
            selected,
            |v| v.bg(rgb(p.selected)),
            |v| v.hover(move |s| s.bg(rgb(p.hover))),
        );
        let Some(e) = e else {
            let single = self.prefs.parent_single_click;
            let clicks = if single { 1 } else { 2 };
            let hint = if single {
                "单击返回上一级 · Backspace"
            } else {
                "双击返回上一级 · Backspace"
            };
            return r
                .aria_label(hint)
                .child(ico("folder-up", 16., p.folder))
                .child(label("..", 13., p.dim))
                .when(t.path == "/" || t.path.is_empty(), |v| {
                    v.opacity(0.5).cursor_default()
                })
                .when(t.path != "/" && !t.path.is_empty(), |v| {
                    v.on_click(cx.listener(move |a, e: &ClickEvent, _, c| {
                        if e.is_keyboard() || e.click_count() == clicks {
                            a.up();
                            c.notify();
                        }
                    }))
                });
        };
        let name = e.name.clone();
        let is_dir = e.kind == RemoteEntryKind::Directory;
        let glyph = if is_dir {
            "folder-filled"
        } else {
            match name
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "png" | "gif" | "jpg" | "jpeg" | "webp" => "file-image",
                "zip" | "gz" | "rar" | "7z" | "tar" => "file-archive",
                "txt" | "md" | "log" => "file-text",
                "ts" | "js" | "json" | "rs" | "py" | "sh" | "toml" | "yaml" | "html" => "file-code",
                _ => "file",
            }
        };
        let color = match glyph {
            "folder-filled" => p.folder,
            "file-archive" => p.warn,
            "file-code" => p.info,
            "file-image" => p.image,
            _ => p.dim,
        };
        if matches!(&self.modal, Some(Modal::Name(tab, Some(path))) if *tab == id && path == &e.path)
        {
            return r
                .bg(rgb(p.soft))
                .child(ico(glyph, 16., color))
                .child(self.field_box(&self.fields[0], w, cx).h(px(28.)))
                .child(self.ib(cx, "确认重命名", "check", true, |a, w, c| {
                    a.confirm(false, w, c)
                }))
                .child(self.ib(cx, "取消重命名", "x", false, Self::cancel_modal))
                .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
                .on_mouse_down_out(cx.listener(|a, _, w, c| {
                    if matches!(a.modal, Some(Modal::Name(_, Some(_)))) {
                        a.cancel_modal(w, c)
                    }
                }));
        }
        let date = super::remote_time(e.modified_at.as_deref(), "%m/%d");
        let a = e.clone();
        let b = e.clone();
        let d = e.clone();
        let index = index.unwrap();
        r = r
            .when(t.locked(&e.path), |v| v.opacity(0.5))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, c| {
                    c.stop_propagation();
                    s.editing_path = false;
                    w.focus(&s.file_focus, c);
                    let m = e.modifiers;
                    s.file_drag = (!m.control && !m.shift).then(|| (e.position, d.clone()));
                    let visible = if m.shift { s.visible_files(c) } else { vec![] };
                    if let Some(t) = s.tab(id) {
                        t.selection.select(index, &visible, m.control, m.shift);
                    }
                    c.notify();
                }),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, _, c| {
                if e.click_count() == 2 && !e.modifiers().control && !e.modifiers().shift {
                    s.open_entry(id, a.clone())
                }
                c.notify()
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, c| {
                    c.stop_propagation();
                    w.focus(&s.file_focus, c);
                    if let Some(t) = s.tab(id) {
                        if !t.selection.indices.contains(&index) {
                            t.selection.single(index);
                        }
                    }
                    let menu = if s.selected_files(c).len() > 1 {
                        Popup::Selection
                    } else {
                        Popup::Entry(b.clone())
                    };
                    s.popup = Some((menu, MenuAnchor::Pointer(e.position)));
                    c.notify()
                }),
            )
            .child(ico(glyph, 16., color))
            .child(
                label(name, 13., if selected { p.text } else { p.filename })
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .when(!is_dir, |r| {
                r.child(
                    label(
                        format_size(e.size),
                        12.,
                        if selected { p.text } else { p.quiet },
                    )
                    .font_family("Consolas")
                    .flex_shrink_0(),
                )
            })
            .child(
                label(date, 12., if selected { p.text } else { p.quiet })
                    .font_family("Consolas")
                    .w(px(43.))
                    .flex_shrink_0()
                    .text_right(),
            );
        r
    }
    fn command_panel(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let id = self.active;
        let query = self.filter.read(cx).content.trim().to_lowercase();
        let mut list = col()
            .id("command-panel")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(8.));
        let mut entries = self
            .commands()
            .iter()
            .filter(|e| query.is_empty() || e.command.to_lowercase().contains(&query))
            .collect::<Vec<_>>();
        entries.sort_by_key(|e| !e.favorite);
        if entries.is_empty() {
            let text = if query.is_empty() {
                "暂无命令记录"
            } else {
                "没有匹配的命令"
            };
            return list.child(label(text, 12., p.dim).p(px(12.)));
        }
        let mut section = None;
        for (i, entry) in entries.into_iter().enumerate() {
            if section != Some(entry.favorite) {
                let (icon, title) = if entry.favorite {
                    ("pin", "置顶")
                } else {
                    ("clock", "最近")
                };
                list = list.child(
                    row()
                        .px(px(9.))
                        .gap(px(6.))
                        .h(px(28.))
                        .flex_shrink_0()
                        .when(section.is_some(), |v| v.mt(px(12.)))
                        .child(ico(
                            icon,
                            13.,
                            if entry.favorite { p.accent } else { p.quiet },
                        ))
                        .child(label(title, 12., p.dim)),
                );
                section = Some(entry.favorite);
            }
            let cmd = SharedString::from(entry.command.clone());
            let preview = cmd.clone();
            let insert = cmd.clone();
            let send = cmd.clone();
            let menu = cmd.clone();
            let display = cmd.replace(['\r', '\n'], " ↵ ");
            let multiline = cmd.contains(['\r', '\n', '\t']);
            let tools = row()
                .id("command-tools")
                .flex_shrink_0()
                .w_0()
                .overflow_hidden()
                .group_hover("command-row", |s| {
                    s.w(px(if multiline { 26. } else { 52. }))
                })
                .when(!multiline, |v| {
                    v.child(
                        self.ib(
                            cx,
                            "发送到终端",
                            "corner-down-left",
                            false,
                            move |a, w, c| {
                                if a.active != id {
                                    return;
                                }
                                w.focus(&a.focus, c);
                                a.send(&format!("{send}\r"))
                            },
                        )
                        .size(px(26.)),
                    )
                })
                .child(self.menu_button(
                    cx,
                    "更多命令操作",
                    "ellipsis",
                    Popup::Command(menu.to_string()),
                ));
            list = list.child(
                row()
                    .id(("command", i))
                    .group("command-row")
                    .h(px(34.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .pr(px(3.))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |a, e: &MouseDownEvent, _, c| {
                            if a.active != id {
                                return;
                            }
                            a.popup = Some((
                                Popup::Command(cmd.to_string()),
                                MenuAnchor::Pointer(e.position),
                            ));
                            c.stop_propagation();
                            c.notify();
                        }),
                    )
                    .child(
                        action(cx, "insert-command", move |a, w, c| {
                            if a.active != id {
                                return;
                            }
                            w.focus(&a.focus, c);
                            a.paste(insert.to_string(), w, c)
                        })
                        .aria_label("插入到终端")
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .pl(px(10.))
                        .pr(px(4.))
                        .tooltip(move |_, c| c.new(|_| CommandPreview(preview.clone(), p)).into())
                        .child(
                            label(display, 13., p.text)
                                .font_family("Consolas")
                                .min_w_0()
                                .truncate(),
                        ),
                    )
                    .child(tools),
            );
        }
        list
    }
    fn visible_files(&self, cx: &App) -> Vec<usize> {
        let query = self.filter.read(cx).content.to_lowercase();
        self.current()
            .map(|t| {
                t.files
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| {
                        (query.is_empty() || e.name.to_lowercase().contains(&query)).then_some(i)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    fn selected_files(&self, cx: &App) -> Vec<RemoteEntry> {
        let Some(t) = self.current().filter(|t| !t.changing_directory()) else {
            return vec![];
        };
        self.visible_files(cx)
            .into_iter()
            .filter(|i| t.selection.indices.contains(i))
            .map(|i| t.files[i].clone())
            .collect()
    }
    pub(super) fn download_selected(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.download_entries(self.active, self.selected_files(cx));
    }
    pub(super) fn copy_selected(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self
            .selected_files(cx)
            .into_iter()
            .map(|e| e.path)
            .collect::<Vec<_>>();
        if !paths.is_empty() {
            self.copy(paths.join("\r\n"), cx);
        }
    }
    pub(super) fn delete_selected(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.inspect_entries(self.active, self.selected_files(cx), true);
    }
    pub(super) fn toggle_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.filter_open = !self.filter_open;
        self.filter.update(cx, |f, c| f.set("", c));
        self.editing_path = false;
        let f = if self.filter_open {
            self.filter.read(cx).focus_handle.clone()
        } else {
            self.file_focus.clone()
        };
        w.focus(&f, cx)
    }
    fn toggle_favorite(&mut self, path: String) {
        let Some(t) = self.current() else { return };
        let key = t.host().to_lowercase();
        if path.is_empty() {
            return;
        }
        let v = self.prefs.favorites.entry(key).or_default();
        if v.contains(&path) {
            v.retain(|s| *s != path)
        } else {
            v.insert(0, path);
            v.truncate(30);
        }
        self.fav_index = None;
        self.store()
    }
    fn other_favorites(&self, cx: &App) -> Vec<String> {
        let q = self.path_input.read(cx).content.to_lowercase();
        let Some(t) = self.current() else {
            return vec![];
        };
        let show_all = q == t.path.to_lowercase();
        self.prefs
            .favorites
            .get(&t.host().to_lowercase())
            .map(|v| {
                v.iter()
                    .filter(|s| **s != t.path && (show_all || s.to_lowercase().contains(&q)))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
    fn edit_path(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.current() {
            let path = t.path.clone();
            self.path_input.update(cx, |f, c| f.set(&path, c));
            self.editing_path = true;
            self.fav_index = None;
            w.focus(&self.path_input.read(cx).focus_handle.clone(), cx)
        }
    }
    pub(super) fn path_key(
        &mut self,
        keystroke: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.path_input.read(cx).composing() {
            return;
        }
        let Some(t) = self.current() else { return };
        let key = keystroke.key.as_str();
        let list = self.other_favorites(cx);
        let n = list.len();
        match key {
            "d" if keystroke.modifiers.control => self.toggle_favorite(t.path.clone()),
            "escape" => self.editing_path = false,
            "enter" => {
                let v = self
                    .fav_index
                    .and_then(|i| list.get(i).cloned())
                    .unwrap_or_else(|| self.path_input.read(cx).content.to_string());
                self.browse(t.id, prefs::resolve(&t.path, &v, &t.home));
                self.editing_path = false
            }
            "up" | "down" if n > 0 => {
                self.fav_index = Some(match self.fav_index {
                    Some(i) if key == "up" => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                    None if key == "up" => n - 1,
                    _ => 0,
                })
            }
            _ => {
                self.fav_index = None;
                return;
            }
        }
        if !self.editing_path {
            w.focus(&self.file_focus, cx)
        }
        cx.stop_propagation();
        cx.notify()
    }
    pub(super) fn file_key(
        &mut self,
        key: &str,
        modifiers: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.current() else { return };
        let id = t.id;
        let ctrl = modifiers.control;
        if self.prefs.sidebar_view == SidebarView::Performance {
            self.performance_key(key, modifiers, w, cx);
            return;
        }
        if self.prefs.sidebar_view == SidebarView::Commands {
            match key {
                "f" if ctrl => self.toggle_filter(w, cx),
                "escape" => w.focus(&self.focus, cx),
                _ => (),
            }
            return;
        }
        if modifiers.alt && matches!(key, "left" | "right") {
            self.history(
                id,
                if key == "left" {
                    Navigate::Back
                } else {
                    Navigate::Forward
                },
            );
            return;
        }
        if key == "escape" && t.listing.is_some() {
            self.cancel_listing(id);
            return;
        }
        if t.changing_directory() && !matches!(key, "l" | "f" | "escape") {
            return;
        }
        // The backing selection can survive a filter change. Never invoke a file
        // operation on an item that is no longer in the displayed list.
        let list = self.visible_files(cx);
        let mut selected = list.iter().filter(|i| t.selection.indices.contains(i));
        let single = selected
            .next()
            .filter(|_| selected.next().is_none())
            .map(|&i| t.files[i].clone());
        match key {
            "a" if ctrl => self.tab(id).unwrap().selection.all(&list),
            "c" if ctrl => self.copy_selected(w, cx),
            "up" | "down" | "home" | "end" => {
                let idx = list.iter().position(|i| Some(*i) == t.selection.cursor);
                let i = match key {
                    "home" => 0,
                    "end" => list.len().saturating_sub(1),
                    "up" => idx.unwrap_or(1).saturating_sub(1),
                    _ => idx.map_or(0, |i| (i + 1).min(list.len().saturating_sub(1))),
                };
                if !list.is_empty() {
                    t.scroll.scroll_to_item(i + 1, ScrollStrategy::Nearest);
                }
                if let Some(index) = list.get(i) {
                    self.tab(id)
                        .unwrap()
                        .selection
                        .select(*index, &list, false, modifiers.shift);
                }
            }
            "enter" => {
                if let Some(e) = single {
                    self.open_entry(id, e)
                }
            }
            "f2" => {
                if let Some(e) = single {
                    self.show(Modal::Name(id, Some(e.path)), w, cx)
                }
            }
            "f5" => self.refresh_files(id),
            "f7" => self.show(Modal::Name(id, None), w, cx),
            "delete" => self.delete_selected(w, cx),
            "backspace" => self.up(),
            "d" if ctrl => self.toggle_favorite(t.path.clone()),
            "l" if ctrl => self.edit_path(w, cx),
            "f" if ctrl => self.toggle_filter(w, cx),
            "v" if ctrl => match rusth_core::clipboard::file_paths() {
                Ok(paths) => self.upload(paths.into_iter().map(PathBuf::from).collect(), w, cx),
                Err(e) => self.error(e.to_string()),
            },
            "escape" if t.tasks_open => self.tab(id).unwrap().tasks_open = false,
            "escape" if t.selection.indices.len() > 1 => {
                self.tab(id).unwrap().selection = Selection::default()
            }
            "escape" => {
                if let Some(job) = &t.job {
                    if job.cancellable {
                        job.cancel.store(true, Ordering::Release)
                    }
                } else {
                    w.focus(&self.focus, cx)
                }
            }
            _ => (),
        }
    }
}
