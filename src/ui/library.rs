use super::controls::*;
use super::*;
use std::{collections::BTreeMap, sync::OnceLock};

const ICON_COUNT: usize = 9;

// A connection keeps its landscape across edits, deletions of other hosts and
// restarts. Store only opaque connection IDs in appearance preferences.
fn assign_icons<'a>(
    previous: &BTreeMap<String, usize>,
    ids: impl Iterator<Item = &'a str> + Clone,
) -> BTreeMap<String, usize> {
    let mut uses = [0usize; ICON_COUNT];
    let mut next = BTreeMap::new();
    for id in ids.clone() {
        if let Some(&slot) = previous.get(id).filter(|&&i| i < ICON_COUNT) {
            uses[slot] += 1;
            next.insert(id.to_owned(), slot);
        }
    }
    for id in ids {
        if !next.contains_key(id) {
            let slot = (0..ICON_COUNT).min_by_key(|&i| uses[i]).unwrap();
            uses[slot] += 1;
            next.insert(id.to_owned(), slot);
        }
    }
    next
}

// These small, embedded images must be ready on the first frame. Cache each
// decoded landscape once, and fall back to the server glyph if decoding fails.
fn landscape(index: usize, cx: &App) -> Option<Arc<RenderImage>> {
    const ASSETS: [&[u8]; ICON_COUNT] = [
        include_bytes!("../../assets/hosts/0.png"),
        include_bytes!("../../assets/hosts/1.png"),
        include_bytes!("../../assets/hosts/2.png"),
        include_bytes!("../../assets/hosts/3.png"),
        include_bytes!("../../assets/hosts/4.png"),
        include_bytes!("../../assets/hosts/5.png"),
        include_bytes!("../../assets/hosts/6.png"),
        include_bytes!("../../assets/hosts/7.png"),
        include_bytes!("../../assets/hosts/8.png"),
    ];
    static CACHE: [OnceLock<Option<Arc<RenderImage>>>; ASSETS.len()] =
        [const { OnceLock::new() }; ASSETS.len()];
    let index = index % ASSETS.len();
    CACHE[index]
        .get_or_init(|| {
            Image::from_bytes(ImageFormat::Png, ASSETS[index].to_vec())
                .to_image_data(cx.svg_renderer())
                .ok()
        })
        .clone()
}

fn columns(width: f32) -> u16 {
    if width >= 980. {
        3
    } else if width >= 636. {
        2
    } else {
        1
    }
}

fn list_column(weight: f32) -> Div {
    div()
        .flex_grow(weight)
        .flex_basis(px(0.))
        .min_w_0()
        .pr(px(18.))
}

impl Rusth {
    pub(super) fn sync_host_icons(&mut self) -> bool {
        let next = assign_icons(
            &self.prefs.host_icons,
            self.connections.iter().map(|h| h.id.as_str()),
        );
        if self.prefs.host_icons == next {
            return false;
        }
        self.prefs.host_icons = next;
        true
    }

    fn host_icon(&self, index: usize, side: f32, cx: &App) -> Div {
        let p = self.p;
        let radius = px(side * 0.24);
        let frame = row()
            .justify_center()
            .size(px(side))
            .rounded(radius)
            .flex_shrink_0();
        #[cfg(feature = "smoke")]
        let frame = frame.child(super::smoke::track_control(format!("host-icon-{index}")));
        if !self.prefs.simple_icons {
            if let Some(image) = landscape(index, cx) {
                return frame.child(img(image).size_full().rounded(radius));
            }
        }
        frame
            .bg(rgb(p.soft))
            .child(ico("server", side * 0.49, p.accent))
    }

    fn new_connection(&self, cx: &Context<Self>, caption: &'static str) -> Stateful<Div> {
        let p = self.p;
        action(cx, "new-connection", |a, w, c| {
            a.show(Modal::Form(None), w, c)
        })
        .aria_label(caption)
        .rounded(px(8.))
        .h(px(36.))
        .px(px(15.))
        .gap(px(7.))
        .bg(rgb(p.accent))
        .hover(move |s| s.bg(rgb(p.accent_hover)))
        .child(ico("plus", 15., p.ink))
        .child(label(caption, 13., p.ink).font_weight(FontWeight::SEMIBOLD))
    }

    pub(super) fn library_search(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let (field, id, title, clear, width) = if let Some(help) = &self.help {
            (&help.query, "help-search", "搜索帮助", "清空帮助搜索", 330.)
        } else {
            let width = if w.viewport_size().width < px(1080.) {
                250.
            } else {
                280.
            };
            (
                &self.query,
                "vault-search",
                "搜索连接",
                "清空搜索内容",
                width,
            )
        };
        let filter = &field.read(cx).content;
        let focus = field.read(cx).focus_handle.clone();
        let focused = focus.is_focused(w);
        row()
            .id(id)
            .aria_label(title)
            .w(px(width))
            .h(px(36.))
            .pl(px(11.))
            .pr(px(6.))
            .gap(px(3.))
            .rounded(px(8.))
            .bg(rgb(p.surface))
            .border_1()
            .border_color(if focused {
                rgb(p.accent).into()
            } else {
                transparent_black()
            })
            .when(!focused, |v| v.hover(move |s| s.bg(rgb(p.hover))))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, w, c| {
                    w.focus(&focus, c);
                    c.notify();
                }),
            )
            .child(ico("search", 15., if focused { p.accent } else { p.quiet }))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(field.clone()),
            )
            .when(!filter.is_empty(), |v| {
                v.child(
                    self.ib(cx, clear, "x", false, Self::clear_query)
                        .size(px(25.)),
                )
            })
            .when(self.help.is_none() && filter.is_empty() && !focused, |v| {
                v.child(label("Ctrl+F", 12., p.quiet).flex_shrink_0().mr(px(4.)))
            })
    }

    fn library_toolbar(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let toolbar = row()
            .gap(px(15.))
            .child(
                action(cx, "帮助", Self::open_help)
                    .aria_label("帮助")
                    .h(px(36.))
                    .px(px(7.))
                    .mr(px(-7.))
                    .gap(px(7.))
                    .rounded(px(7.))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(ico("circle-help", 17., p.dim))
                    .child(label("帮助", 13., p.dim)),
            )
            .child(self.menu_button(cx, "MCP 服务器", "mcp", Popup::Mcp));
        if self.connections.is_empty() {
            return toolbar;
        }
        let mut modes = row()
            .bg(rgb(p.surface))
            .p(px(3.))
            .rounded(px(8.))
            .gap(px(2.));
        for (list, name, icon) in [
            (false, "网格视图", "layout-grid"),
            (true, "列表视图", "list"),
        ] {
            let selected = self.prefs.library_list == list;
            modes = modes.child(
                action(cx, name, move |a, w, c| {
                    a.prefs.library_list = list;
                    a.vault_scroll.set_offset(Point::default());
                    w.focus(&a.focus, c);
                    a.store()
                })
                .aria_label(name)
                .w(px(34.))
                .h(px(30.))
                .rounded(px(6.))
                .justify_center()
                .when_else(
                    selected,
                    |b| b.bg(rgb(p.settings_switch.selected)),
                    |b| b.hover(move |s| s.bg(rgb(p.hover))),
                )
                .child(ico(icon, 15., if selected { p.text } else { p.dim }))
                .tooltip(move |_, c| c.new(|_| Hint(name.into(), p)).into()),
            );
        }
        toolbar
            .child(self.library_search(w, cx))
            .child(modes)
            .child(self.new_connection(cx, "新建连接"))
    }

    pub(super) fn clear_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let field = if let Some(help) = &self.help {
            &help.query
        } else {
            self.vault_scroll.set_offset(Point::default());
            &self.query
        };
        field.update(cx, |f, c| f.set("", c));
        w.focus(&field.read(cx).focus_handle.clone(), cx);
    }

    fn host_entry(
        &self,
        index: usize,
        h: &ConnectionInfo,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.p;
        let list = self.prefs.library_list;
        let index = self.prefs.host_icons.get(&h.id).copied().unwrap_or(index);
        let host = h.clone();
        let target = h.clone();
        let connect_host = h.clone();
        let address = format!("{}@{}:{}", h.username, h.host, h.port);
        let hint = SharedString::from(format!("{}\n{address}", h.name));
        let host_row = row()
            .id(format!("host-{}", h.id))
            .aria_label(h.name.clone())
            .cursor_pointer()
            .w_full()
            .flex_shrink_0()
            .on_click(cx.listener(move |a, e: &ClickEvent, w, c| {
                if e.click_count() == 2 {
                    a.start(host.clone(), None, None, None, w, c)
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |a, e: &MouseDownEvent, _, c| {
                    a.popup = Some((Popup::Card(target.clone()), MenuAnchor::Pointer(e.position)));
                    c.notify()
                }),
            );
        let name = label(h.name.clone(), if list { 14. } else { 16. }, p.text)
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD);
        let address = label(address, 13., p.dim)
            .id("host-address")
            .min_w_0()
            .truncate()
            .text_ellipsis_middle()
            .font_family("Consolas")
            .tooltip(move |_, c| c.new(|_| Hint(hint.clone(), p)).into());
        let (glyph, method) = if h.auth_method == AuthMethod::PrivateKey {
            ("key-round", "OpenSSH 私钥")
        } else {
            ("lock-keyhole", "密码")
        };
        let meta = if list { p.dim } else { p.quiet };
        let auth = row()
            .gap(px(if list { 6. } else { 7. }))
            .child(ico(glyph, 14., p.quiet))
            .child(label(method, if list { 13. } else { 12. }, meta));
        let status = if h.has_saved_secret {
            "凭据已保存"
        } else {
            "凭据未保存"
        };
        let saved = label(
            match (list, h.has_saved_secret) {
                (_, true) => "已保存",
                (true, false) => "未保存",
                (false, false) => status,
            },
            if list { 13. } else { 12. },
            if h.has_saved_secret { meta } else { p.warn },
        );
        let more = self.menu_button(cx, "更多连接操作", "ellipsis", Popup::Card(h.clone()));
        let connect = action(cx, "连接", move |a, w, c| {
            a.start(connect_host.clone(), None, None, None, w, c)
        })
        .aria_label("连接")
        .gap(px(5.))
        .h(px(30.))
        .rounded(px(6.))
        .flex_shrink_0()
        .hover(move |v| v.bg(rgb(p.soft)));
        let caption = label("连接", 13., p.accent);
        if list {
            let connect =
                connect
                    .px(px(5.))
                    .child(caption)
                    .child(ico("arrow-right", 14., p.accent));
            host_row
                .hover(move |v| v.bg(rgb(p.hover)))
                .h(px(58.))
                .px(px(14.))
                .rounded(px(9.))
                .child(
                    list_column(27.).child(
                        row()
                            .gap(px(14.))
                            .child(self.host_icon(index, 34., cx))
                            .child(name),
                    ),
                )
                .child(list_column(32.).child(address))
                .child(list_column(17.).child(auth))
                .child(list_column(14.).child(saved))
                .child(
                    row()
                        .w(px(110.))
                        .justify_between()
                        .child(connect)
                        .child(more),
                )
        } else {
            let hover = w.use_keyed_state(format!("card-hover-{}", h.id), cx, |_, _| {
                motion::CardHover::default()
            });
            let t = match &self.popup {
                Some((Popup::Card(open), _)) if open.id == h.id => 1.,
                _ => hover.read(cx).mix(w, cx),
            };
            let details = row()
                .id("host-credentials")
                .gap(px(7.))
                .child(auth)
                .child(label("·", 12., p.quiet))
                .child(saved)
                .tooltip(move |_, c| {
                    c.new(|_| Hint(format!("{method} · {status}").into(), p))
                        .into()
                });
            // Reserve the caption's width so the arrow and its hit target never move.
            let connect = connect
                .px(px(6.))
                .mr(px(-6.))
                .child(caption.opacity(t))
                .child(ico("arrow-right", 17., p.accent));
            host_row
                .on_hover(move |over, _, cx| {
                    hover.update(cx, |fade, cx| {
                        fade.set(*over, Instant::now(), cx.reduce_motion());
                        cx.notify();
                    });
                })
                .relative()
                .flex_col()
                .items_stretch()
                .justify_between()
                .h(px(126.))
                .rounded(px(12.))
                .bg(rgb(p.surface).blend(rgb(p.popup).alpha(t)))
                .pt(px(20.))
                .px(px(20.))
                .pb(px(13.))
                .child(
                    row()
                        .gap(px(13.))
                        .child(self.host_icon(index, 42., cx))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.))
                                .child(name.line_height(px(22.)).pr(px(28.)))
                                .child(address),
                        ),
                )
                .child(more.absolute().top(px(15.)).right(px(14.)))
                .child(row().justify_between().child(details).child(connect))
        }
    }

    pub(super) fn vault(&self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.p;
        let width = (f32::from(w.viewport_size().width) - 96.).min(1140.);
        let filter = self.query.read(cx).content.trim().to_lowercase();
        // Use the original index before filtering so icons do not change while typing.
        let hosts = self
            .connections
            .iter()
            .enumerate()
            .filter(|(_, h)| {
                filter.is_empty()
                    || format!("{} {} {}", h.name, h.host, h.username)
                        .to_lowercase()
                        .contains(&filter)
            })
            .collect::<Vec<_>>();
        let empty = self.connections.is_empty();
        let summary = if filter.is_empty() {
            format!("{} 台主机   ·   双击即可连接", self.connections.len())
        } else {
            format!(
                "匹配 {} 台主机，共 {} 台",
                hosts.len(),
                self.connections.len()
            )
        };
        let heading = col()
            .gap(px(6.))
            .child(
                label("已保存的连接", 23., p.text)
                    .line_height(px(29.))
                    .font_weight(FontWeight::BOLD),
            )
            .when(!empty, |v| v.child(label(summary, 13., p.quiet)));
        let content = if empty {
            col()
                .items_center()
                .justify_center()
                .h((w.viewport_size().height - px(320.)).clamp(px(280.), px(448.)))
                .gap(px(10.))
                .child(self.host_icon(0, 78., cx).mb(px(14.)))
                .child(
                    label("还没有保存的主机", 18., p.text)
                        .line_height(px(24.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label(
                    "添加 SSH 连接后，就能打开终端和 SFTP 文件面板。",
                    13.,
                    p.dim,
                ))
                .child(self.new_connection(cx, "添加第一台主机").mt(px(12.)))
        } else if hosts.is_empty() {
            col()
                .items_center()
                .justify_center()
                .h(px(300.))
                .gap(px(14.))
                .child(ico("search", 26., p.quiet))
                .child(label("没有匹配的连接", 15., p.text))
                .child(self.btn(cx, "清空搜索", ButtonKind::Secondary, Self::clear_query))
        } else {
            let entries = hosts.into_iter().map(|(i, h)| self.host_entry(i, h, w, cx));
            if self.prefs.library_list {
                col()
                    .w_full()
                    .child(
                        row()
                            .px(px(14.))
                            .h(px(37.))
                            .mb(px(5.))
                            .border_b_1()
                            .border_color(rgb(p.line))
                            .child(list_column(27.).child(label("名称", 12., p.quiet)))
                            .child(list_column(32.).child(label("主机地址", 12., p.quiet)))
                            .child(list_column(17.).child(label("认证方式", 12., p.quiet)))
                            .child(list_column(14.).child(label("凭据", 12., p.quiet)))
                            .child(div().w(px(110.))),
                    )
                    .children(entries)
            } else {
                div()
                    .grid()
                    .grid_cols(columns(width))
                    .w_full()
                    .gap(px(16.))
                    .children(entries)
            }
        };
        let footer = row()
            .gap(px(7.))
            .mt(px(19.))
            .child(ico("shield-check", 14., p.quiet))
            .child(
                label("凭据由当前 Windows 用户加密保护", 12., p.quiet)
                    .id("vault-protection")
                    .tooltip(move |_, c| {
                        c.new(|_| {
                            Hint(
                                "凭据由 Windows DPAPI 加密。主机密钥在身份验证前核对并保存在本机。"
                                    .into(),
                                p,
                            )
                        })
                        .into()
                    }),
            )
            .child(spacer())
            .child(
                action(cx, "location", |a, _, c| {
                    c.reveal_path(&a.state.dir.join("connections.json"))
                })
                .aria_label("存储位置")
                .gap(px(5.))
                .h(px(28.))
                .px(px(5.))
                .mr(px(-5.))
                .rounded(px(6.))
                .hover(move |v| v.bg(rgb(p.hover)))
                .child(label("存储位置", 12., p.dim))
                .child(ico("external-link", 12., p.dim)),
            );
        col()
            .id("vault-scroll")
            .track_scroll(&self.vault_scroll)
            .size_full()
            .items_center()
            .overflow_y_scroll()
            .pt(px(if w.viewport_size().height < px(760.) {
                34.
            } else {
                56.
            }))
            .child(
                col()
                    .w(px(width))
                    .flex_shrink_0()
                    .pb(px(40.))
                    .child(
                        row()
                            .justify_between()
                            .mb(px(30.))
                            .child(heading)
                            .child(self.library_toolbar(w, cx)),
                    )
                    .child(content)
                    .child(footer),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{assign_icons, columns};

    #[test]
    fn only_new_hosts_take_freed_icons() {
        let icons = assign_icons(&Default::default(), ["a", "b", "c"].into_iter());
        assert_eq!((icons["a"], icons["b"], icons["c"]), (0, 1, 2));
        let updated = assign_icons(&icons, ["c", "d", "a"].into_iter());
        assert!(!updated.contains_key("b"));
        assert_eq!((updated["a"], updated["d"], updated["c"]), (0, 1, 2));
    }

    #[test]
    fn cards_have_space_for_auth_and_actions() {
        for width in 864..=1140 {
            let width = width as f32;
            let count = f32::from(columns(width));
            assert!((width - 16. * (count - 1.)) / count >= 316.);
        }
    }
}
