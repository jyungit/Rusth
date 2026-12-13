use super::controls::*;
use super::*;
struct CommandPreview(SharedString, Palette);
impl Render for CommandPreview {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.1;
        col()
            .max_w(px(480.).min(w.viewport_size().width - px(24.)))
            .max_h(w.viewport_size().height * 0.5)
            .overflow_hidden()
            .p(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.raised))
            .shadow_md()
            .gap(px(4.))
            .child(
                label(self.0.clone(), 13., p.text)
                    .font_family("Consolas")
                    .line_height(px(18.)),
            )
            .child(label("单击插入 · 右键更多操作", 11., p.dim))
    }
}
impl Rusth {
    pub(super) fn workspace(&self, t: &Session, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let width = f32::from(w.viewport_size().width);
        let sw = self.prefs.sidebar_width().min(width * 0.56);
        let narrow = width - sw < 412.;
        let side = self.prefs.sidebar;
        let view = cx.entity();
        let mut surface = div()
            .absolute()
            .left(px(14.))
            .right(px(40.))
            .top(px(10.))
            .bottom(px(12.))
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
                    a.popup = Some((Popup::Terminal, e.position));
                    c.notify()
                }),
            )
            .on_scroll(cx.listener(|a, e: &ScrollEvent, _, c| {
                if let Some(t) = a.terminal() {
                    let n = t.wheel_lines(e);
                    if n != 0 {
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
                        c.notify()
                    }
                }
            }));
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
                            t.term.paint(bounds, &a.prefs, a.p, focused, w, c)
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
            .overflow_hidden()
            .child(surface);
        if !t.term.online {
            let mut panel = col()
                .gap(px(11.))
                .absolute()
                .top(px(62.))
                .left(px(22.))
                .right(px(40.))
                .max_w(px(500.))
                .bg(rgb(p.surface))
                .border_1()
                .border_color(rgb(p.line))
                .rounded(px(10.))
                .p(px(16.))
                .shadow_md();
            let c = t.c.clone();
            let h = c.clone();
            if let Some(err) = &t.failed {
                panel = panel
                    .child(label("连接已断开", 15., p.bad).font_weight(FontWeight::SEMIBOLD))
                    .child(label(err.clone(), 13., p.dim))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(self.btn(cx, "重试", true, move |a, w, cx| {
                                a.start(c.clone(), None, Some(id), None, w, cx)
                            }))
                            .child(self.btn(cx, "修改凭据", false, move |a, w, cx| {
                                a.show(Modal::Password(h.clone(), Some(id)), w, cx)
                            })),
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
                                if t.stage > i { p.accent } else { p.dim },
                            ))
                            .child(label(
                                name,
                                13.,
                                if i <= t.stage { p.text } else { p.quiet },
                            )),
                    )
                }
                if let Some((h, changed)) = t.trust.clone() {
                    panel = panel.child(self.btn(cx, "核对主机指纹", true, move |a, w, c| {
                        a.show(Modal::Host(id, h.clone(), changed), w, c)
                    }))
                }
                panel =
                    panel.child(self.btn(cx, "取消连接", false, move |a, w, c| a.close(id, w, c)))
            }
            host = host.child(panel)
        }
        if t.term.scrollable() {
            let (top, h) = t.term.scroll_info();
            host = host.child(
                div()
                    .id("term-scroll")
                    .absolute()
                    .right(px(4.))
                    .top(px(10.))
                    .bottom(px(12.))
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
                        t.scroll(-10000)
                    }
                })
                .absolute()
                .bottom(px(18.))
                .right(px(55.))
                .bg(rgb(p.raised)),
            )
        }
        if t.term.markers.len() > 2 && !t.term.alt() {
            let cap = (((f32::from(w.viewport_size().height) - 105.) / 14.) as usize).clamp(6, 40);
            let start = t.term.markers.len().saturating_sub(cap);
            let mut ticks = col()
                .absolute()
                .top(px(14.))
                .bottom(px(18.))
                .right(px(14.))
                .w(px(26.))
                .justify_center();
            for (i, m) in t.term.markers.iter().enumerate().skip(start) {
                let dist = t.term.hover.map_or(10, |h| i.abs_diff(h));
                let width = match dist {
                    0 => 22.,
                    1 => 16.,
                    2 => 12.,
                    _ => 9.,
                };
                let color = if m.command.starts_with("rm ") || m.command.starts_with("sudo rm ") {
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
                        b.child(
                            label(m.command.clone(), 12., p.text)
                                .font_family("Consolas")
                                .absolute()
                                .right(px(36.))
                                .w(px(
                                    (m.command.chars().count() as f32 * 8.0 + 22.).clamp(64., 340.)
                                ))
                                .truncate()
                                .py(px(5.))
                                .px(px(8.))
                                .bg(rgb(p.raised))
                                .border_1()
                                .border_color(rgb(p.line))
                                .rounded(px(6.))
                                .shadow_md(),
                        )
                    }),
                )
            }
            host = host.child(ticks)
        }
        let spine = motion::spine(t, p, w, cx);
        let mut workspace = row().relative().size_full().child(host).child(spine);
        if side {
            workspace = workspace
                .child(
                    self.sidebar(t, w, cx)
                        .w(px(sw))
                        .when(narrow, |s| {
                            s.absolute().right_0().top_0().bottom_0().shadow_lg()
                        })
                        .with_animation(
                            ("sidebar-open", usize::from(self.prefs.commands)),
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
                        .hover(move |s| s.bg(Hsla::from(rgb(p.accent)).opacity(0.2)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|a, _, _, _| a.side_drag = true),
                        ),
                )
        }
        workspace
    }
    fn sidebar(&self, t: &Session, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let commands = self.prefs.commands;
        let mut header = row()
            .h(px(40.))
            .flex_shrink_0()
            .px(px(9.))
            .gap(px(3.))
            .border_b_1()
            .border_color(rgb(p.line));
        let mut switch = row().bg(rgb(p.bg)).rounded(px(7.)).p(px(2.));
        for (mode, name, icon) in [(false, "文件", "folder"), (true, "命令", "terminal")] {
            let active = mode == commands;
            switch = switch.child(
                action(cx, name, move |a, w, c| {
                    a.prefs.commands = mode;
                    a.store();
                    a.filter_open = false;
                    a.editing_path = false;
                    a.filter.update(c, |f, c| f.set("", c));
                    w.focus(&a.file_focus, c)
                })
                .h(px(25.))
                .px(px(10.))
                .gap(px(5.))
                .rounded(px(6.))
                .when(active, |v| v.bg(rgb(p.raised)).shadow_sm())
                .child(ico(icon, 14., if active { p.accent } else { p.dim }))
                .child(
                    label(name, 12., if active { p.accent } else { p.dim })
                        .font_weight(FontWeight::SEMIBOLD),
                ),
            )
        }
        header = header.child(switch).child(spacer()).child(self.ib(
            cx,
            "搜索",
            "search",
            self.filter_open,
            Self::toggle_filter,
        ));
        if !commands {
            header = header
                .child(
                    self.ib(cx, "刷新 · F5", "refresh-cw", false, move |a, _, _| {
                        a.refresh_files(id)
                    }),
                )
                .child(self.ib(
                    cx,
                    "更多远程文件操作",
                    "ellipsis",
                    false,
                    |a, w, _| a.popup = Some((Popup::Files, w.mouse_position())),
                ))
        } else {
            header = header.child(self.ib(cx, "添加常用命令", "plus", false, |a, w, c| {
                a.show(Modal::Snippet(None), w, c)
            }))
        }
        let mut panel = col()
            .relative()
            .track_focus(&self.file_focus)
            .h_full()
            .flex_shrink_0()
            .bg(rgb(p.surface))
            .border_l_1()
            .border_color(rgb(p.line))
            .child(header);
        if self.filter_open {
            panel = panel.child(
                row()
                    .px(px(9.))
                    .py(px(6.))
                    .gap(px(4.))
                    .child(self.field_box(&self.filter, w, cx))
                    .child(self.ib(cx, "收起搜索", "x", false, Self::toggle_filter)),
            )
        }
        if commands {
            return self.job_footer(panel.child(self.command_panel(cx)), t, cx);
        }
        let favorite = self
            .prefs
            .favorites
            .get(&t.host().to_lowercase())
            .is_some_and(|v| v.contains(&t.path));
        let path = t.path.clone();
        let mut nav = row()
            .px(px(8.))
            .h(px(37.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(p.line));
        if self.editing_path {
            nav = nav.child(self.field_box(&self.path_input, w, cx))
        } else {
            let parts = path
                .split('/')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            let mut crumb = action(cx, "path", |a, w, c| a.edit_path(w, c))
                .flex_1()
                .h_full()
                .min_w_0()
                .overflow_hidden()
                .gap(px(3.))
                .child(
                    action(cx, "root", move |a, _, _| a.browse(id, "/".into()))
                        .px(px(4.))
                        .child(label("/", 13., p.dim)),
                );
            let mut prefix = String::new();
            for (i, part) in parts.iter().enumerate() {
                prefix.push('/');
                prefix.push_str(part);
                let to = prefix.clone();
                if i + 3 < parts.len() {
                    continue;
                }
                crumb = crumb.child(ico("chevron-right", 12., p.quiet));
                if i + 1 == parts.len() {
                    crumb = crumb.child(
                        label(part.to_string(), 13., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                } else {
                    crumb = crumb.child(
                        action(cx, ("crumb", i), move |a, _, _| a.browse(id, to.clone()))
                            .max_w(px(68.))
                            .child(label(part.to_string(), 12., p.dim).truncate()),
                    )
                }
            }
            nav = nav.child(crumb)
        }
        nav = nav
            .child(
                self.ib(cx, "收藏目录 · Ctrl+D", "star", favorite, |a, _, _| {
                    a.favorite()
                }),
            )
            .child(self.ib(
                cx,
                "在终端打开",
                "arrow-right",
                false,
                move |a, w, c| a.open_cwd(&path, w, c),
            ));
        panel = panel.child(nav);
        let visible = self.visible_files(cx);
        let count = visible.len();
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
                            Some(a.file_row(t.files.get(k), id, Some(k), w, c))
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
        if let Some(err) = &t.fs_error {
            panel = panel.child(label(err.clone(), 12., p.bad).p(px(12.)))
        }
        let empty_text = if t.loading && t.path.is_empty() {
            Some("正在读取目录…")
        } else if count == 0 && !t.loading && t.fs_error.is_none() && t.term.online {
            Some(if self.filter.read(cx).content.is_empty() {
                "空文件夹"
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
                        a.popup = Some((Popup::Files, e.position));
                        c.notify()
                    }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|a, _, w, c| {
                        a.editing_path = false;
                        w.focus(&a.file_focus, c);
                        c.notify()
                    }),
                )
                .child(list)
                .when_some(empty_text, |v, text| {
                    v.child(
                        label(text, 12., p.dim)
                            .absolute()
                            .top(px(37.))
                            .left(px(12.)),
                    )
                })
                .when(t.loading && !t.path.is_empty(), |v| {
                    v.child(
                        label("正在刷新…", 12., p.dim)
                            .absolute()
                            .bottom(px(8.))
                            .right(px(10.))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(4.))
                            .bg(rgb(p.raised)),
                    )
                }),
        );
        if !t.edits.is_empty() {
            let mut local = col()
                .id("local-changes")
                .max_h(px(164.))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(rgb(p.line))
                .p(px(8.))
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
                                a.job(id, Job::Return(path.clone()))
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
        if self.editing_path {
            let favs = self.favorites(cx);
            if !favs.is_empty() {
                let mut drop = col()
                    .id("favorites")
                    .absolute()
                    .top(px(if self.filter_open { 122. } else { 76. }))
                    .left(px(8.))
                    .right(px(64.))
                    .max_h(px(230.))
                    .overflow_y_scroll()
                    .bg(rgb(p.raised))
                    .occlude()
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded(px(7.))
                    .shadow_lg()
                    .p(px(4.));
                for (i, s) in favs.into_iter().enumerate() {
                    let path = s.clone();
                    let remove = s.clone();
                    let host = t.host();
                    drop = drop.child(
                        action(cx, ("fav", i), move |a, w, c| {
                            a.editing_path = false;
                            w.focus(&a.file_focus, c);
                            a.browse(id, path.clone())
                        })
                        .h(px(30.))
                        .flex_shrink_0()
                        .px(px(6.))
                        .when(self.fav_index == Some(i), |v| v.bg(rgb(p.soft)))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(label(s, 12., p.text).flex_1().truncate())
                        .child(self.ib(
                            cx,
                            "取消收藏",
                            "x",
                            false,
                            move |a, _, _| {
                                if let Some(v) = a.prefs.favorites.get_mut(&host) {
                                    v.retain(|v| v != &remove)
                                }
                                a.store()
                            },
                        )),
                    )
                }
                panel = panel.child(drop)
            }
        }
        self.job_footer(panel, t, cx)
    }
    fn job_footer(&self, mut panel: Div, t: &Session, cx: &Context<Self>) -> Div {
        let id = t.id;
        let p = self.p;
        if let Some(job) = &t.job {
            let flag = job.cancel.clone();
            let cancelling = flag.load(Ordering::Acquire);
            let color = job.flow.map_or(p.accent, |(f, _)| f.color(p));
            let text = if cancelling {
                "正在取消…".into()
            } else {
                job.status.clone()
            };
            panel = panel.child(
                col()
                    .flex_shrink_0()
                    .child(div().h(px(2.)).bg(rgb(p.line)).when_some(
                        job.percent,
                        |track, value| {
                            track.child(
                                div()
                                    .h_full()
                                    .w(relative(value as f32 / 100.))
                                    .bg(rgb(color)),
                            )
                        },
                    ))
                    .child(
                        row()
                            .h(px(38.))
                            .px(px(10.))
                            .gap(px(5.))
                            .child(label(text, 12., p.text).flex_1().min_w_0().truncate())
                            .when(job.op.cancellable() && !cancelling, |v| {
                                v.child(self.ib(cx, "取消操作", "x", false, move |_, _, _| {
                                    flag.store(true, Ordering::Release)
                                }))
                            }),
                    ),
            );
        }
        if let Some((_, until, name)) = &t.pending {
            let n = until
                .saturating_duration_since(Instant::now())
                .as_secs_f32()
                .ceil()
                .max(1.);
            panel = panel.child(
                row()
                    .bg(rgb(p.raised))
                    .gap(px(6.))
                    .p(px(9.))
                    .child(
                        label(
                            format!("{n} 秒后删除 {}", name.rsplit('/').next().unwrap_or(name)),
                            12.,
                            p.warn,
                        )
                        .truncate()
                        .min_w_0()
                        .flex_1(),
                    )
                    .child(self.btn(cx, "撤销", false, move |a, _, _| {
                        if let Some(t) = a.tab(id) {
                            t.pending = None
                        }
                    })),
            )
        }
        panel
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
            .h(px(28.))
            .px(px(12.))
            .gap(px(8.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.raised)));
        let Some(e) = e else {
            return r
                .child(ico("arrow-up", 14., p.quiet))
                .child(label("..", 13., p.dim))
                .on_click(cx.listener(|a, _, _, c| {
                    a.up();
                    c.notify()
                }));
        };
        let t = self.get(id).unwrap();
        let name = e.name.clone();
        let is_dir = e.kind == RemoteEntryKind::Directory;
        let glyph = if is_dir {
            "folder"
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
            "folder" => p.accent,
            "file-archive" => p.warn,
            "file-code" => p.info,
            "file-image" => 0xbb8bdf,
            _ => p.dim,
        };
        if matches!(&self.modal, Some(Modal::Name(tab, Some(path))) if *tab == id && path == &e.path)
        {
            return r
                .bg(rgb(p.soft))
                .child(ico(glyph, 15., color))
                .child(self.field_box(&self.fields[0], w, cx).h(px(25.)))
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
        r = r
            .when(t.selected == index, |v| v.bg(rgb(p.soft)))
            .when(t.locked(&e.path), |v| v.opacity(0.5))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, _| {
                    s.file_drag = Some((e.position, d.clone()));
                    if let Some(t) = s.tab(id) {
                        t.selected = index
                    }
                }),
            )
            .on_click(cx.listener(move |s, e: &ClickEvent, _, c| {
                if e.click_count() == 2 {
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
                        t.selected = index
                    }
                    s.popup = Some((Popup::Entry(b.clone()), e.position));
                    c.notify()
                }),
            )
            .child(ico(glyph, 15., color))
            .child(label(name, 13., p.text).flex_1().truncate())
            .child(
                label(
                    if is_dir {
                        "文件夹".into()
                    } else {
                        format_size(e.size)
                    },
                    11.,
                    p.quiet,
                )
                .font_family("Consolas"),
            )
            .child(
                label(date, 11., p.quiet)
                    .font_family("Consolas")
                    .w(px(42.))
                    .text_right(),
            );
        r
    }
    fn command_panel(&self, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let query = self.filter.read(cx).content.trim().to_lowercase();
        let mut list = col()
            .id("command-panel")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(6.));
        let mut entries = self
            .prefs
            .history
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
                        .when(section.is_some(), |v| {
                            v.mt(px(6.)).border_t_1().border_color(rgb(p.line))
                        })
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
                                w.focus(&a.focus, c);
                                a.send(&format!("{send}\r"))
                            },
                        )
                        .size(px(26.)),
                    )
                })
                .child(
                    self.ib(
                        cx,
                        "更多命令操作",
                        "ellipsis",
                        false,
                        move |a, w, _| {
                            a.popup = Some((Popup::Command(menu.to_string()), w.mouse_position()));
                        },
                    )
                    .size(px(26.)),
                );
            list = list.child(
                row()
                    .id(("command", i))
                    .group("command-row")
                    .h(px(34.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .pr(px(3.))
                    .hover(move |s| s.bg(rgb(p.raised)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |a, e: &MouseDownEvent, _, c| {
                            a.popup = Some((Popup::Command(cmd.to_string()), e.position));
                            c.stop_propagation();
                            c.notify();
                        }),
                    )
                    .child(
                        action(cx, "insert-command", move |a, w, c| {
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
    fn favorite(&mut self) {
        let Some(t) = self.current() else { return };
        let key = t.host().to_lowercase();
        let path = t.path.clone();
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
        self.store()
    }
    fn favorites(&self, cx: &App) -> Vec<String> {
        let q = self.path_input.read(cx).content.to_lowercase();
        let Some(t) = self.current() else {
            return vec![];
        };
        self.prefs
            .favorites
            .get(&t.host().to_lowercase())
            .map(|v| {
                v.iter()
                    .filter(|s| q == t.path.to_lowercase() || s.to_lowercase().contains(&q))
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
    pub(super) fn path_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.path_input.read(cx).composing() {
            return;
        }
        let list = self.favorites(cx);
        let n = list.len();
        match key {
            "escape" => self.editing_path = false,
            "enter" => {
                let v = self
                    .fav_index
                    .and_then(|i| list.get(i).cloned())
                    .unwrap_or_else(|| self.path_input.read(cx).content.to_string());
                if let Some(t) = self.current() {
                    self.browse(t.id, prefs::resolve(&t.path, &v, &t.home))
                }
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
        ctrl: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.current() else { return };
        let id = t.id;
        if self.prefs.commands {
            match key {
                "f" if ctrl => self.toggle_filter(w, cx),
                "escape" => w.focus(&self.focus, cx),
                _ => (),
            }
            return;
        }
        // The backing selection can survive a filter change. Never invoke a file
        // operation on an item that is no longer in the displayed list.
        let list = self.visible_files(cx);
        let selected = t
            .selected
            .filter(|i| list.contains(i))
            .and_then(|i| t.files.get(i).cloned());
        match key {
            "up" | "down" | "home" | "end" => {
                let idx = list.iter().position(|i| Some(*i) == t.selected);
                let i = match key {
                    "home" => 0,
                    "end" => list.len().saturating_sub(1),
                    "up" => idx.unwrap_or(1).saturating_sub(1),
                    _ => idx.map_or(0, |i| (i + 1).min(list.len().saturating_sub(1))),
                };
                if !list.is_empty() {
                    t.scroll.scroll_to_item(i + 1, ScrollStrategy::Nearest);
                }
                self.tab(id).unwrap().selected = list.get(i).copied()
            }
            "enter" => {
                if let Some(e) = selected {
                    self.open_entry(id, e)
                }
            }
            "f2" => {
                if let Some(e) = selected {
                    self.show(Modal::Name(id, Some(e.path)), w, cx)
                }
            }
            "f5" => self.refresh_files(id),
            "f7" => self.show(Modal::Name(id, None), w, cx),
            "delete" => {
                if let Some(e) = selected {
                    self.inspect(id, e, true)
                }
            }
            "backspace" => self.up(),
            "d" if ctrl => self.favorite(),
            "l" if ctrl => self.edit_path(w, cx),
            "f" if ctrl => self.toggle_filter(w, cx),
            "v" if ctrl => match rusth_core::clipboard::file_paths() {
                Ok(paths) => self.upload(paths.into_iter().map(PathBuf::from).collect(), w, cx),
                Err(e) => self.error(e.to_string()),
            },
            "escape" => {
                if let Some(job) = &t.job {
                    if job.op.cancellable() {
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
fn format_size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut x = n as f64;
    let mut u = "KB";
    for unit in ["KB", "MB", "GB", "TB"] {
        x /= 1024.;
        u = unit;
        if x < 1024. {
            break;
        }
    }
    format!("{x:.1} {u}")
}
