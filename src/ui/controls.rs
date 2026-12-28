use super::*;
use std::{cell::Cell, rc::Rc};

pub(super) struct Hint(pub(super) SharedString, pub(super) Palette);
impl Render for Hint {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.1;
        label(self.0.clone(), 12., p.text)
            .max_w(px(440.))
            .max_h(w.viewport_size().height * 0.5)
            .overflow_hidden()
            .px(px(11.))
            .py(px(6.))
            .rounded(px(7.))
            .bg(rgb(p.popup))
            .shadow_lg()
    }
}

pub(super) fn row() -> Div {
    div().flex().items_center()
}
// Anchor floating UI to the window, independently of the terminal and sidebar.
pub(super) fn window_row() -> Div {
    row().absolute().left_0().right_0().justify_center()
}
pub(super) fn col() -> Div {
    div().flex().flex_col()
}
pub(super) fn floating_panel(p: Palette) -> Div {
    col()
        .bg(rgb(p.popup))
        .rounded(px(12.))
        .shadow_lg()
        .occlude()
}
pub(super) fn label(s: impl Into<SharedString>, sz: f32, c: u32) -> Div {
    div().text_size(px(sz)).text_color(rgb(c)).child(s.into())
}
pub(super) fn ico(name: &str, n: f32, c: u32) -> Svg {
    svg()
        .data(icon(name))
        .size(px(n))
        .flex_shrink_0()
        .text_color(rgb(c))
}
pub(super) fn dot(c: u32) -> Div {
    div().size(px(7.)).rounded_full().bg(rgb(c)).flex_shrink_0()
}
pub(super) fn spacer() -> Div {
    div().flex_1().min_w_0()
}
pub(super) fn action(
    cx: &Context<Rusth>,
    id: impl Into<ElementId>,
    f: impl Fn(&mut Rusth, &mut Window, &mut Context<Rusth>) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let button = row();
    #[cfg(feature = "smoke")]
    let button = button.child(super::smoke::track_control(id.to_string()));
    button
        .id(id)
        .role(Role::Button)
        .cursor_pointer()
        .on_click(cx.listener(move |a, e: &ClickEvent, w, c| {
            c.stop_propagation();
            if e.click_count() == 1 {
                f(a, w, c);
                c.notify()
            }
        }))
}
#[derive(Clone, Copy)]
pub(super) enum ButtonKind {
    Primary,
    Secondary,
    Quiet,
    Danger,
}

impl Rusth {
    pub(super) fn btn(
        &self,
        cx: &Context<Self>,
        title: &'static str,
        kind: ButtonKind,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = self.p;
        let (background, text) = match kind {
            ButtonKind::Primary => (rgb(p.accent).into(), p.ink),
            ButtonKind::Secondary => (rgb(p.raised).into(), p.text),
            ButtonKind::Quiet => (transparent_black(), p.dim),
            ButtonKind::Danger => (rgb(p.bad).into(), p.danger_ink),
        };
        action(cx, title, f)
            .aria_label(title)
            .h(px(34.))
            .px(px(14.))
            .gap(px(6.))
            .rounded(px(8.))
            .flex_shrink_0()
            .bg(background)
            .text_color(rgb(text))
            .when(
                matches!(kind, ButtonKind::Primary | ButtonKind::Danger),
                |b| b.font_weight(FontWeight::SEMIBOLD),
            )
            .text_size(px(13.))
            .justify_center()
            .hover(move |s| match kind {
                ButtonKind::Primary => s.bg(rgb(p.accent_hover)),
                ButtonKind::Danger => s.opacity(0.9),
                ButtonKind::Quiet | ButtonKind::Secondary => s.bg(rgb(p.hover)),
            })
            .active(|s| s.opacity(0.86))
            .child(title)
    }
    pub(super) fn ib(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        svg: &'static str,
        active: bool,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = self.p;
        action(cx, id, f)
            .aria_label(id)
            .size(px(30.))
            .rounded(px(7.))
            .justify_center()
            .flex_shrink_0()
            .when(active, |b| b.bg(rgb(p.soft)))
            .when(id == "关闭窗口", |b| b.group("close-window"))
            .hover(move |s| match id {
                "关闭窗口" => s.bg(rgb(p.bad)),
                "关闭标签页" => s.bg(Hsla::from(rgb(p.bar_text)).opacity(0.13)),
                _ => s.bg(rgb(p.hover)),
            })
            .child(
                ico(
                    svg,
                    if id == "关闭标签页" { 13. } else { 16. },
                    if active { p.accent } else { p.dim },
                )
                .when(id == "关闭窗口", |icon| {
                    icon.group_hover("close-window", move |s| s.text_color(rgb(p.danger_ink)))
                }),
            )
            .tooltip(move |_, c| c.new(|_| Hint(id.into(), p)).into())
    }
    // Capture the painted button, so a menu follows the actual control size at any scale.
    pub(super) fn popup_button(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        kind: Popup,
        style: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    ) -> Div {
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let target = bounds.clone();
        div()
            .flex_shrink_0()
            .on_children_prepainted(move |children, _, _| bounds.set(children[0]))
            .child(style(
                action(cx, id, move |a, _, _| {
                    a.popup = Some((kind.clone(), MenuAnchor::Button(target.get())));
                })
                .aria_label(id),
            ))
    }
    pub(super) fn menu_button(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        icon: &'static str,
        kind: Popup,
    ) -> Div {
        let p = self.p;
        let mcp = matches!(kind, Popup::Mcp);
        let active = (mcp && self.prefs.mcp_enabled)
            || match &self.popup {
                Some((open, MenuAnchor::Button(_))) => match (open, &kind) {
                    (Popup::Command(a), Popup::Command(b)) => a == b,
                    (Popup::Card(a), Popup::Card(b)) => a.id == b.id,
                    _ => std::mem::discriminant(open) == std::mem::discriminant(&kind),
                },
                _ => false,
            };
        let side = if matches!(kind, Popup::Command(_)) {
            26.
        } else {
            30.
        };
        self.popup_button(cx, id, kind, |b| {
            b.size_full()
                .justify_center()
                .rounded(px(7.))
                .when(active, |b| b.bg(rgb(p.soft)).text_color(rgb(p.accent)))
                .hover(move |b| b.bg(rgb(p.hover)))
                .child(ico(icon, 16., if active { p.accent } else { p.dim }))
                .when(mcp, |b| {
                    b.gap(px(7.))
                        .child("MCP")
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .tooltip(move |_, c| c.new(|_| Hint(id.into(), p)).into())
        })
        .size(px(side))
        .when(mcp, |b| b.w(px(67.)).h(px(36.)).text_color(rgb(p.dim)))
    }
    pub(super) fn field_box(&self, f: &Field, w: &Window, cx: &App) -> Div {
        let p = self.p;
        let focus = f.read(cx).focus_handle.is_focused(w);
        row()
            .min_w_0()
            .flex_1()
            .h(px(36.))
            .rounded(px(7.))
            .bg(rgb(p.field))
            .border_1()
            .border_color(if focus {
                rgb(p.accent).into()
            } else {
                transparent_black()
            })
            .when(!focus, |v| v.hover(move |s| s.border_color(rgb(p.edge))))
            .px(px(6.))
            .text_color(rgb(p.text))
            .overflow_hidden()
            .child(f.clone())
    }
    fn form_field(&self, i: usize, title: &'static str, w: &Window, cx: &App) -> Div {
        col()
            .flex_1()
            .min_w_0()
            .gap(px(if w.viewport_size().height < px(720.) {
                4.
            } else {
                6.
            }))
            .child(label(title, 13., self.p.text))
            .child(row().child(self.field_box(&self.fields[i], w, cx)))
    }
    pub(super) fn option(
        &self,
        cx: &Context<Self>,
        text: &'static str,
        selected_bg: Option<u32>,
        func: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = self.p;
        action(cx, text, func)
            .h(px(29.))
            .justify_center()
            .px(px(10.))
            .rounded(px(6.))
            .text_size(px(13.))
            .text_color(rgb(if selected_bg.is_some() { p.text } else { p.dim }))
            .when_some(selected_bg, |v, bg| {
                v.bg(rgb(bg)).font_weight(FontWeight::SEMIBOLD)
            })
            .when(selected_bg.is_none(), |v| {
                v.hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.text)))
            })
            .child(text)
    }
    fn setting(
        &self,
        cx: &Context<Self>,
        title: impl IntoElement,
        options: impl IntoIterator<Item = &'static str>,
        selected: usize,
        set: fn(&mut Self, usize),
    ) -> Div {
        let colors = self.p.settings_switch;
        let mut opts = row().bg(rgb(colors.track)).p(px(3.)).rounded(px(8.));
        for (i, name) in options.into_iter().enumerate() {
            let selected_bg = (i == selected).then_some(colors.selected);
            opts = opts.child(self.option(cx, name, selected_bg, move |a, _, _| {
                set(a, i);
                a.store()
            }));
        }
        row()
            .p(px(6.))
            .flex_shrink_0()
            .justify_between()
            .child(title)
            .child(opts)
    }
    fn credential_visibility(&self, saved: Option<String>, cx: &Context<Self>) -> Stateful<Div> {
        let icon = if self.fields[4].read(cx).masked {
            "eye"
        } else {
            "eye-off"
        };
        self.ib(cx, "显示或隐藏凭据", icon, false, move |a, _, c| {
            if let Some(id) = saved
                .clone()
                .filter(|_| !a.revealed && a.text(4, c).is_empty())
            {
                let form = a.form_no;
                let key = a.key;
                let st = a.state.clone();
                let tx = a.tx.clone();
                a.state.run(async move {
                    let result = st.reveal(&id).await;
                    let _ = tx.try_send(Msg::Reveal(id, form, key, result));
                });
                return;
            }
            a.fields[4].update(c, |f, c| {
                f.masked = !f.masked;
                c.notify()
            })
        })
    }
    pub(super) fn overlay(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let m = self.modal.as_ref().unwrap();
        let compact = w.viewport_size().height < px(720.);
        let mut body = col()
            .gap(px(if compact { 9. } else { 14. }))
            .text_color(rgb(p.dim));
        let mut ok = "确认";
        let mut danger = false;
        let mut awaiting_target = false;
        let mut form = false;
        let title = match m {
            Modal::About { .. } => return self.about(w, cx),
            Modal::Form(id) => {
                form = true;
                ok = "保存";
                body = body.child(self.form_field(0, "名称", w, cx)).child(
                    row()
                        .gap(px(12.))
                        .child(self.form_field(1, "主机", w, cx))
                        .child(div().w(px(84.)).child(self.form_field(2, "端口", w, cx))),
                );
                let mut auth = row()
                    .p(px(3.))
                    .rounded(px(8.))
                    .bg(rgb(p.settings_switch.track));
                for (key, title, hint, ic) in [
                    (false, "密码", "使用登录密码", "lock-keyhole"),
                    (true, "OpenSSH 私钥", "从本地读取私钥文件", "key-round"),
                ] {
                    let active = self.key == key;
                    auth = auth.child(
                        action(cx, title, move |a, w, c| {
                            if a.key != key {
                                a.key = key;
                                a.revealed = false;
                                a.checked = false;
                                a.form_error.clear();
                                a.fields[4].update(c, |f, c| {
                                    f.masked = true;
                                    f.set("", c)
                                });
                                a.update_secret_hint(c);
                                if !key && a.fields[5].read(c).focus_handle.is_focused(w) {
                                    w.focus(&a.fields[3].read(c).focus_handle.clone(), c);
                                }
                            }
                        })
                        .flex_1()
                        .gap(px(7.))
                        .h(px(30.))
                        .justify_center()
                        .rounded(px(6.))
                        .when(active, |v| v.bg(rgb(p.settings_switch.selected)))
                        .when(!active, |v| v.hover(move |s| s.bg(rgb(p.hover))))
                        .child(ico(ic, 15., if active { p.text } else { p.dim }))
                        .child(label(title, 13., if active { p.text } else { p.dim }))
                        .tooltip(move |_, c| c.new(|_| Hint(hint.into(), p)).into()),
                    )
                }
                body = body.child(
                    col()
                        .gap(px(if compact { 4. } else { 6. }))
                        .child(label("认证方式", 13., p.text))
                        .child(auth),
                );
                if self.key {
                    body = body.child(
                        row()
                            .items_end()
                            .gap(px(6.))
                            .child(self.form_field(5, "私钥文件", w, cx))
                            .child(
                                self.ib(cx, "选择私钥", "folder-open", false, |a, _, _| {
                                    let tx = a.tx.clone();
                                    let n = a.form_no;
                                    a.state.run(async move {
                                        if let Some(h) =
                                            rfd::AsyncFileDialog::new().pick_file().await
                                        {
                                            let _ = tx.try_send(Msg::PickKey(
                                                n,
                                                h.path().to_string_lossy().into_owned(),
                                            ));
                                        }
                                    })
                                })
                                .mb(px(3.)),
                            ),
                    )
                }
                let saved = self.matching_login().map(|h| h.id.clone());
                body = body
                    .child(
                        row()
                            .gap(px(12.))
                            .items_end()
                            .child(self.form_field(3, "用户名", w, cx))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(if compact { 4. } else { 6. }))
                                    .child(label(
                                        if self.key { "私钥口令" } else { "密码" },
                                        13.,
                                        p.text,
                                    ))
                                    .child(
                                        row().child(
                                            self.field_box(&self.fields[4], w, cx)
                                                .pr(px(3.))
                                                .child(self.credential_visibility(saved, cx)),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        action(cx, "save-secret", |a, _, c| {
                            a.save = !a.save;
                            a.checked = false;
                            a.form_error.clear();
                            a.update_secret_hint(c);
                        })
                        .aria_label("保存凭据")
                        .gap(px(8.))
                        .child(self.check(self.save))
                        .child(label("保存凭据", 13., p.text))
                        .child(
                            label(
                                if self.key {
                                    "由当前 Windows 用户加密，私钥文件不会被复制。"
                                } else {
                                    "由当前 Windows 用户加密保护。"
                                },
                                12.,
                                p.quiet,
                            )
                            .min_w_0(),
                        ),
                    );
                let mut choices = row()
                    .bg(rgb(p.settings_switch.track))
                    .p(px(3.))
                    .rounded(px(8.));
                for (mode, title) in [
                    (ShellIntegration::Off, "关闭"),
                    (ShellIntegration::Detect, "仅检测"),
                    (ShellIntegration::Auto, "自动"),
                ] {
                    choices = choices.child(self.option(
                        cx,
                        title,
                        (self.shell_integration == mode).then_some(p.settings_switch.selected),
                        move |a, _, _| a.shell_integration = mode,
                    ));
                }
                let hint = match self.shell_integration {
                    ShellIntegration::Off => "根据常见提示符识别命令，忽略命令块标记。",
                    ShellIntegration::Detect => "识别已有的命令标记，不执行启动脚本。",
                    ShellIntegration::Auto => "每次连接时在远端运行临时脚本，支持 Bash 和 Zsh。",
                };
                body = body.child(
                    col()
                        .gap(px(if compact { 4. } else { 8. }))
                        .child(
                            row()
                                .justify_between()
                                .child(label("Shell 集成", 13., p.text))
                                .child(choices),
                        )
                        .child(label(
                            hint,
                            12.,
                            if self.shell_integration == ShellIntegration::Auto {
                                p.warn
                            } else {
                                p.dim
                            },
                        )),
                );
                if id.is_some() {
                    "编辑连接"
                } else {
                    "新建连接"
                }
            }
            Modal::McpSettings(settings) => {
                ok = "保存";
                body = self.mcp_settings_body(settings, cx);
                "MCP 权限设置"
            }
            Modal::FileAccess(approval) => {
                ok = "允许传输";
                body = self.file_consent(approval, cx);
                "Agent 请求文件传输"
            }
            Modal::Access(access) => {
                ok = "允许操作";
                awaiting_target = access.host().is_none();
                body = self.access_body(access, cx);
                "Agent 请求操作远程主机"
            }
            Modal::EnableMcp(..) => {
                ok = "启用并继续";
                body = body.child("启用后，所有本机 MCP 客户端可直接操作授权列表中勾选的主机。连接其他主机时需要你确认。");
                "启用 MCP 服务器？"
            }
            Modal::AgentGuide { bridge, copied } => {
                ok = "知道了";
                body = self.agent_guide(bridge.as_deref(), *copied, cx);
                "Rusth MCP 配置指南"
            }
            Modal::Password(c, _) => {
                ok = "连接";
                body = body
                    .child(
                        label(format!("{}@{}:{}", c.username, c.host, c.port), 13., p.dim)
                            .font_family("Consolas"),
                    )
                    .child(self.form_field(
                        0,
                        if c.auth_method == AuthMethod::Password {
                            "密码"
                        } else {
                            "私钥口令"
                        },
                        w,
                        cx,
                    ));
                "输入本次连接的凭据"
            }
            Modal::Host(_, h, changed) => {
                ok = "信任并连接";
                body = body.child(format!("{}:{}   ·   {}", h.host, h.port, h.algorithm));
                if let Some(old) = &h.old_fingerprint {
                    body = body.child(label(format!("原指纹  {old}"), 12., p.bad))
                }
                let fp = h.fingerprint.clone();
                body = body
                    .child(
                        action(cx, "fp", move |_, _, c| {
                            c.write_to_clipboard(ClipboardItem::new_string(fp.clone()))
                        })
                        .p(px(10.))
                        .bg(rgb(p.field))
                        .rounded(px(8.))
                        .gap(px(8.))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(
                            label(h.fingerprint.clone(), 13., p.text)
                                .min_w_0()
                                .flex_1()
                                .font_family("Consolas"),
                        )
                        .child(ico("copy", 14., p.dim)),
                    )
                    .child("请通过可信渠道与服务器管理员核对指纹。确认后将保存到本机。");
                if *changed {
                    body = body.child(self.form_field(0, "完整的新指纹", w, cx)).child(
                        action(cx, "verify", |a, _, _| a.checked = !a.checked)
                            .gap(px(8.))
                            .child(self.check(self.checked))
                            .child("我已核对并确认主机密钥变更"),
                    );
                    "主机密钥发生变化"
                } else {
                    "首次连接，请核对主机指纹"
                }
            }
            Modal::Remove(c) => {
                danger = true;
                ok = "删除";
                body = body.child(format!("将从连接库移除「{}」及其已保存的凭据。", c.name));
                "删除连接"
            }
            Modal::Close(_) => {
                danger = true;
                body = body.child("SSH 会话将断开，未完成的传输可能中止，待删除操作将取消。");
                ok = "断开并关闭";
                "关闭标签页"
            }
            Modal::Quit => {
                danger = true;
                body = body.child(format!(
                    "退出后将断开 {} 个会话并取消未提交的操作。",
                    self.sessions.len()
                ));
                ok = "退出";
                "退出 Rusth"
            }
            Modal::Name(_, old) => {
                body = body.child(self.form_field(0, "名称", w, cx));
                if old.is_some() {
                    "重命名"
                } else {
                    "新建文件夹"
                }
            }
            Modal::Confirm(_, op, msg) => {
                body = body.child(msg.clone());
                danger = true;
                match op {
                    Job::Delete(..) => {
                        ok = "删除";
                        "删除远程项目"
                    }
                    Job::Discard(..) => {
                        ok = "放弃";
                        "放弃本地更改"
                    }
                    _ => {
                        ok = "覆盖";
                        "确认覆盖"
                    }
                }
            }
            Modal::Properties(_, _, desc, mode) => {
                body = body.child(desc.clone());
                if mode.is_some() {
                    body = body.child(self.form_field(0, "权限（八进制）", w, cx));
                    ok = "保存"
                }
                "属性"
            }
            Modal::Paste(id) => {
                body = body
                    .child("终端未开启括号粘贴。以下内容可能逐行执行，请先检查。")
                    .child(
                        label(
                            self.get(*id)
                                .and_then(|s| s.term.pasted.as_deref())
                                .unwrap_or("")
                                .chars()
                                .take(1200)
                                .collect::<String>(),
                            12.,
                            p.text,
                        )
                        .font_family("Consolas")
                        .id("paste-preview")
                        .bg(rgb(p.field))
                        .rounded(px(8.))
                        .p(px(10.))
                        .max_h(px(220.))
                        .overflow_y_scroll(),
                    );
                ok = "继续粘贴";
                "确认多行粘贴"
            }
            Modal::Snippet(..) => {
                body = body.child(self.form_field(0, "命令", w, cx));
                ok = "保存";
                "常用命令"
            }
        };
        let mut footer = row().flex_shrink_0().justify_end().gap(px(8.));
        if !matches!(m, Modal::AgentGuide { .. }) {
            footer = footer.child(self.btn(
                cx,
                if matches!(m, Modal::Access(_) | Modal::FileAccess(_)) {
                    "拒绝"
                } else {
                    "取消"
                },
                ButtonKind::Quiet,
                Self::cancel_modal,
            ));
        }
        if form {
            footer = footer.child(self.btn(
                cx,
                "保存并连接",
                ButtonKind::Secondary,
                |a, w, c| a.confirm(true, w, c),
            ))
        }
        footer = footer.child(
            self.btn(
                cx,
                if self.saving { "保存中…" } else { ok },
                if danger {
                    ButtonKind::Danger
                } else {
                    ButtonKind::Primary
                },
                |a, w, c| a.confirm(false, w, c),
            )
            .when(awaiting_target || self.saving, |b| {
                b.opacity(0.5).cursor_default()
            }),
        );
        window_row()
            .top_0()
            .bottom_0()
            .occlude()
            .bg(rgba(p.overlay))
            .child(
                col()
                    .w(px(
                        if matches!(
                            m,
                            Modal::McpSettings(_) | Modal::Access(_) | Modal::FileAccess(_)
                        ) {
                            568.
                        } else {
                            490.
                        },
                    ))
                    .max_h(w.viewport_size().height - px(32.))
                    .px(px(24.))
                    .py(px(if compact { 16. } else { 24. }))
                    .gap(px(if compact { 12. } else { 18. }))
                    .bg(rgb(p.popup))
                    .rounded(px(14.))
                    .shadow_xl()
                    .child(
                        row()
                            .flex_shrink_0()
                            .gap(px(9.))
                            .when(
                                matches!(
                                    m,
                                    Modal::Remove(_) | Modal::Confirm(_, Job::Delete(..), _)
                                ),
                                |v| v.child(ico("trash-2", 18., p.bad)),
                            )
                            .child(
                                label(title, 18., p.text)
                                    .line_height(px(24.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(spacer())
                            .child(
                                self.ib(cx, "关闭弹窗", "x", false, Self::cancel_modal)
                                    .mr(px(-5.)),
                            ),
                    )
                    .child(
                        body.id(("modal-body", self.form_no))
                            .overflow_y_scroll()
                            .min_h_0(),
                    )
                    .when(!self.form_error.is_empty(), |b| {
                        b.child(
                            row()
                                .flex_shrink_0()
                                .items_start()
                                .gap(px(8.))
                                .rounded(px(8.))
                                .px(px(10.))
                                .py(px(if compact { 6. } else { 10. }))
                                .bg(Hsla::from(rgb(p.bad)).opacity(0.09))
                                .child(ico("circle-x", 15., p.bad).mt(px(2.)))
                                .child(
                                    label(self.form_error.clone(), 13., p.bad)
                                        .id("form-error")
                                        .min_w_0()
                                        .flex_1()
                                        .max_h(px(84.))
                                        .overflow_y_scroll(),
                                ),
                        )
                    })
                    .child(footer),
            )
    }
    pub(super) fn check(&self, yes: bool) -> Div {
        let p = self.p;
        row()
            .size(px(15.))
            .flex_shrink_0()
            .rounded(px(4.))
            .justify_center()
            .border_1()
            .border_color(rgb(if yes { p.accent } else { p.edge }))
            .when(yes, |d| d.bg(rgb(p.accent)).child(ico("check", 13., p.ink)))
    }
    pub(super) fn menu(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let (kind, target) = self.popup.as_ref().unwrap();
        let placement = match target {
            MenuAnchor::Pointer(pos) => anchored()
                .attach(Bounds::new(*pos, Size::default()), Anchor::BottomRight)
                .offset(point(px(2.), px(2.))),
            MenuAnchor::Button(bounds) if matches!(kind, Popup::Ancestors(_)) => {
                let left =
                    w.viewport_size().width - px(self.sidebar_width(w) - panels::PATH_MARGIN);
                anchored()
                    .anchor(Anchor::TopLeft)
                    .attach(*bounds, Anchor::BottomLeft)
                    .offset(point(left - bounds.left(), px(6.)))
            }
            MenuAnchor::Button(bounds) => {
                let left = matches!(kind, Popup::Add);
                anchored()
                    .anchor(if left {
                        Anchor::TopLeft
                    } else {
                        Anchor::TopRight
                    })
                    .attach(
                        *bounds,
                        if left {
                            Anchor::BottomLeft
                        } else {
                            Anchor::BottomRight
                        },
                    )
                    .offset(point(px(0.), px(6.)))
            }
        };
        let width = match kind {
            Popup::Connection => 300.,
            Popup::Settings => 368.,
            Popup::Add => 304.,
            Popup::Ancestors(_) => (self.sidebar_width(w) - 2. * panels::PATH_MARGIN).min(360.),
            Popup::Mcp => 344.,
            Popup::Command(_) => 164.,
            _ => 218.,
        };
        let mut menu = floating_panel(p).p(px(7.)).gap(px(2.)).w(px(width));
        let id = self.active;
        let ancestors = matches!(kind, Popup::Ancestors(_));
        macro_rules! item {
            ($name:expr,$icon:expr,$f:expr) => {{
                let name = $name;
                let f: Box<dyn Fn(&mut Rusth, &mut Window, &mut Context<Rusth>)> = Box::new($f);
                menu = menu.child(
                    action(cx, name.clone(), move |a, w, c| {
                        a.popup = None;
                        f(a, w, c)
                    })
                    .h(px(33.))
                    .flex_shrink_0()
                    .px(px(10.))
                    .rounded(px(7.))
                    .gap(px(9.))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(ico(
                        $icon,
                        15.,
                        if $icon == "trash-2" { p.bad } else { p.dim },
                    ))
                    .child(
                        label(name, 13., if $icon == "trash-2" { p.bad } else { p.text })
                            .min_w_0()
                            .truncate()
                            .when(ancestors, |v| v.text_ellipsis_start()),
                    ),
                );
            }};
        }
        match kind.clone() {
            Popup::Connection => {
                if let Some(t) = self.current() {
                    let (state, color, latency) = self.connection_state(t);
                    let value = |name: &'static str, text: String, copy: Option<&'static str>| {
                        let content = label(text.clone(), 13., p.text)
                            .id(name)
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_right()
                            .font_family("Consolas")
                            .when_some(copy, |v, caption| {
                                let hint = SharedString::from(format!("{caption}\n{text}"));
                                v.role(Role::Button)
                                    .aria_label(caption)
                                    .cursor_pointer()
                                    .hover(move |v| v.text_color(rgb(p.accent)))
                                    .tooltip(move |_, c| c.new(|_| Hint(hint.clone(), p)).into())
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.copy(text.clone(), c);
                                        c.stop_propagation();
                                        c.notify()
                                    }))
                            });
                        row()
                            .gap(px(16.))
                            .child(label(name, 12., p.quiet).flex_shrink_0())
                            .child(content)
                    };
                    menu = menu
                        .p(px(16.))
                        .gap(px(10.))
                        .child(
                            row()
                                .gap(px(7.))
                                .child(dot(color).size(px(6.)))
                                .child(label(state, 14., p.text).font_weight(FontWeight::SEMIBOLD))
                                .child(spacer())
                                .child(
                                    self.ib(cx, "关闭连接详情", "x", false, |a, _, _| {
                                        a.popup = None
                                    })
                                    .size(px(22.)),
                                ),
                        )
                        .child(value("主机", t.host(), Some("点击复制主机地址")))
                        .when(!t.cwd.is_empty(), |m| {
                            m.child(value("工作目录", t.cwd.clone(), Some("点击复制工作目录")))
                        })
                        .child(value(
                            "往返延迟",
                            latency.unwrap_or_else(|| "-- ms".into()),
                            None,
                        ))
                        .child(value(
                            "协议",
                            if t.agent.is_some() {
                                "SSH / PTY"
                            } else {
                                "SSH / PTY + SFTP"
                            }
                            .into(),
                            None,
                        ))
                        .child(value("编码", "UTF-8".into(), None));
                }
            }
            Popup::Mcp => {
                menu = menu
                    .p(px(14.))
                    .gap(px(12.))
                    .child(
                        row().gap(px(8.)).child(ico("mcp", 16., p.text)).child(
                            label("MCP 服务器", 14., p.text).font_weight(FontWeight::SEMIBOLD),
                        ),
                    )
                    .child(label(
                        "本机 AI 客户端可通过 Rusth 执行命令和传输文件。勾选的主机拥有全部 MCP 权限。",
                        13.,
                        p.dim,
                    ))
                    .child(
                        row()
                            .items_start()
                            .gap(px(7.))
                            .child(ico("shield-check", 15., p.accent).mt(px(2.)))
                            .child(
                                label(
                                    "Rusth 负责 SSH 认证，连接时不会向 AI 提供你的密码、私钥或私钥口令。",
                                    13.,
                                    p.text,
                                )
                                .min_w_0()
                                .flex_1(),
                            ),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(
                                action(cx, "启用 MCP 服务器", |a, _, c| {
                                    a.toggle_mcp(c);
                                })
                                .gap(px(7.))
                                .child(self.check(self.prefs.mcp_enabled))
                                .child(label(
                                    "启用 MCP 服务器",
                                    13.,
                                    p.text,
                                )),
                            )
                            .child(self.btn(cx, "配置指南", ButtonKind::Secondary, Self::show_agent_guide)),
                    )
                    .child(
                        row().justify_between()
                        .child(label(format!("全权限主机 · {} 台", self.prefs.mcp.full_access_hosts.len()), 13., p.dim))
                        .child(self.btn(cx, "权限设置", ButtonKind::Secondary, Self::show_mcp_settings)),
                    );
            }
            Popup::Settings => {
                menu = menu.child(
                    row()
                        .px(px(8.))
                        .py(px(5.))
                        .child(label("外观", 12., p.quiet))
                        .child(spacer()),
                );
                // Keep persisted divider IDs compatible with older profiles.
                const GAPS: [(&str, usize); 4] =
                    [("关闭", 0), ("留白", 3), ("渐淡", 1), ("实线", 2)];
                menu = menu
                    .child(self.setting(
                        cx,
                        "主题",
                        theme::THEMES.iter().map(|&(name, _)| name),
                        self.prefs.theme,
                        |a, i| a.prefs.theme = i,
                    ))
                    .child(
                        self.setting(
                            cx,
                            "命令间隔",
                            GAPS.map(|(name, _)| name),
                            GAPS.iter()
                                .position(|&(_, id)| id == self.prefs.divider)
                                .unwrap_or(2),
                            |a, i| a.prefs.divider = GAPS[i].1,
                        ),
                    )
                    .child(self.setting(
                        cx,
                        "连接图标",
                        ["像素风景", "简约"],
                        usize::from(self.prefs.simple_icons),
                        |a, i| a.prefs.simple_icons = i == 1,
                    ))
                    .child(self.setting(
                        cx,
                        "光标样式",
                        ["方块", "竖线", "下划线"],
                        self.prefs.cursor,
                        |a, i| a.prefs.cursor = i,
                    ));
                menu = menu
                    .child(label("终端", 12., p.quiet).px(px(8.)).py(px(5.)).mt(px(9.)))
                    .child(self.setting(
                        cx,
                        col().gap(px(2.)).child("自动补全").child(label(
                            "→ 接受 · F2 列表 · Ctrl+空格 查询远端",
                            12.,
                            p.dim,
                        )),
                        ["停用", "启用"],
                        usize::from(self.prefs.autocomplete),
                        |a, i| {
                            a.prefs.autocomplete = i == 1;
                            if !a.prefs.autocomplete {
                                for session in &mut a.sessions {
                                    session.term.prediction.enable(false);
                                }
                            }
                        },
                    ));
                menu = menu
                    .child(label("文件", 12., p.quiet).px(px(8.)).py(px(5.)).mt(px(9.)))
                    .child(self.setting(
                        cx,
                        "返回上一级",
                        ["双击", "单击"],
                        usize::from(self.prefs.parent_single_click),
                        |a, i| a.prefs.parent_single_click = i == 1,
                    ));
                menu = menu.child(
                    row()
                        .p(px(6.))
                        .gap(px(7.))
                        .child("删除撤销")
                        .child(spacer())
                        .child(self.ib(cx, "缩短撤销时间", "minus", false, |a, _, _| {
                            a.prefs.undo = a.prefs.undo.saturating_sub(1);
                            a.store()
                        }))
                        .child(if self.prefs.undo == 0 {
                            "不撤销".to_string()
                        } else {
                            format!("{} 秒", self.prefs.undo)
                        })
                        .child(self.ib(cx, "延长撤销时间", "plus", false, |a, _, _| {
                            a.prefs.undo = (a.prefs.undo + 1).min(10);
                            a.store()
                        })),
                );
                if self.current().is_some() {
                    menu = menu.child(div().h(px(1.)).mx(px(7.)).my(px(5.)).bg(rgb(p.line)));
                    item!("断开当前会话", "plug", move |a, w, c| a
                        .request_close(id, w, c))
                }
            }
            Popup::Add => {
                item!("新建连接", "plus", |a, w, c| a.show(
                    Modal::Form(None),
                    w,
                    c
                ));
                item!("打开连接库", "layout-grid", |a, w, c| a
                    .select(0, w, c));
                for host in &self.connections {
                    let h = host.clone();
                    item!(
                        format!("{} · {}", h.name, h.host),
                        "server",
                        move |a, w, c| a.start(h.clone(), None, None, None, w, c)
                    )
                }
            }
            Popup::Card(h) => {
                let host = h.clone();
                item!("连接", "terminal", move |a, w, c| a.start(
                    host.clone(),
                    None,
                    None,
                    None,
                    w,
                    c
                ));
                let host = h.clone();
                item!("Agent 控制", "zap", move |a, w, c| a.open_host_agent(
                    host.clone(),
                    w,
                    c
                ));
                let key = h.id.clone();
                item!("编辑…", "pencil", move |a, w, c| a.show(
                    Modal::Form(Some(key.clone())),
                    w,
                    c
                ));
                let cmd = ssh_command(&h);
                item!("复制 SSH 命令", "copy", move |a, _, c| a
                    .copy(cmd.clone(), c));
                let addr = format!("{}@{}:{}", h.username, h.host, h.port);
                item!("复制主机地址", "server", move |a, _, c| a
                    .copy(addr.clone(), c));
                item!("删除连接", "trash-2", move |a, w, c| a.show(
                    Modal::Remove(h.clone()),
                    w,
                    c
                ))
            }
            Popup::Tab(n) => {
                if let Some(t) = self.get(n) {
                    let h = t.c.clone();
                    if t.term.online && t.agent.is_none() {
                        item!("打开 Agent 终端", "terminal", move |a, w, c| a
                            .open_agent(n, w, c));
                    }
                    item!("再开一个终端", "plus", move |a, w, c| a.start(
                        h.clone(),
                        None,
                        None,
                        None,
                        w,
                        c
                    ));
                    item!("关闭标签页", "x", move |a, w, c| a
                        .request_close(n, w, c));
                }
            }
            Popup::Terminal => {
                item!("复制选区    Ctrl+Shift+C", "copy", |a, _, c| a
                    .copy_selection(c));
                let locked = self.current().is_some_and(|t| t.term.read_only);
                if !locked {
                    item!("粘贴    Ctrl+Shift+V", "clipboard", |a, w, c| a
                        .clip(w, c));
                }
                item!("全选", "files", |a, _, _| if let Some(t) = a.terminal() {
                    t.select_all()
                });
                if self.prefs.autocomplete
                    && self.current().is_some_and(|s| {
                        let cwd = if s.pending_cwd.is_none() { &s.cwd } else { "" };
                        s.term.prediction_lookup(cwd, &s.home).is_some()
                    })
                {
                    item!("查询远端候选    Ctrl+空格", "search", |a, _, _| {
                        a.query_prediction();
                    });
                }
                if !locked {
                    item!("中断    Ctrl+C", "plug", |a, _, _| a.send("\x03"));
                    item!("清屏", "trash-2", |a, _, _| a.clear())
                }
            }
            Popup::Command(command) => {
                // Another session can move a history entry while its menu is open.
                let pinned = self
                    .commands()
                    .iter()
                    .any(|e| e.command == command && e.favorite);
                let target = command.clone();
                item!(
                    if pinned { "取消置顶" } else { "置顶" },
                    "pin",
                    move |a, _, _| {
                        if let Some(entry) = a
                            .commands_mut()
                            .and_then(|h| h.iter_mut().find(|e| e.command == target))
                        {
                            entry.favorite = !entry.favorite;
                            a.store();
                        }
                    }
                );
                let copy = command.clone();
                item!("复制命令", "copy", move |a, _, c| a
                    .copy(copy.clone(), c));
                let edit = command.clone();
                item!("编辑命令…", "pencil", move |a, w, c| a.show(
                    Modal::Snippet(id, Some(edit.clone())),
                    w,
                    c
                ));
                item!("从历史中移除", "trash-2", move |a, _, _| {
                    if let Some(history) = a.commands_mut() {
                        history.retain(|entry| entry.command != command);
                        a.store();
                    }
                });
            }
            Popup::Ancestors(hidden) => {
                if let Some(t) = self.current() {
                    for (i, _) in t
                        .path
                        .match_indices('/')
                        .filter(|(i, _)| *i > 0)
                        .take(hidden)
                    {
                        let path = t.path[..i].to_owned();
                        item!(path.clone(), "folder", move |a, _, _| a
                            .browse(id, path.clone()));
                    }
                }
            }
            Popup::Files => {
                if self
                    .current()
                    .is_some_and(|t| !t.changing_directory() && !t.path.is_empty())
                {
                    item!("上传文件…", "upload", |a, w, c| a.pick(false, w, c));
                    item!("上传文件夹…", "folder-open", |a, w, c| a
                        .pick(true, w, c));
                    item!("新建文件夹    F7", "folder-plus", move |a, w, c| a
                        .show(Modal::Name(id, None), w, c));
                    item!("打开上一级", "arrow-up", |a, _, _| a.up());
                    item!(
                        "复制当前路径",
                        "copy",
                        |a, _, c| if let Some(t) = a.current() {
                            a.copy(t.path.clone(), c)
                        }
                    );
                }
                if self.current().is_some_and(|t| !t.tasks.is_empty()) {
                    item!("任务记录", "list", move |a, w, c| {
                        if let Some(t) = a.tab(id) {
                            t.tasks_open = true;
                        }
                        a.editing_path = false;
                        w.focus(&a.file_focus, c);
                    });
                }
                let synced =
                    self.prefs.follow && self.current().is_some_and(Session::at_terminal_directory);
                item!(
                    if synced {
                        "取消跟随终端目录"
                    } else {
                        "跟随终端目录"
                    },
                    if synced { "check" } else { "terminal" },
                    |a, _, _| a.follow_terminal()
                )
            }
            Popup::Selection => {
                item!("下载选中项…", "download", Self::download_selected);
                item!("复制选中路径    Ctrl+C", "copy", Self::copy_selected);
                item!("删除选中项    Delete", "trash-2", Self::delete_selected);
            }
            Popup::Entry(e) => {
                let f = e.clone();
                item!("打开", "folder-open", move |a, _, _| a
                    .open_entry(id, f.clone()));
                if e.kind != RemoteEntryKind::Directory {
                    let path = e.path.clone();
                    item!("打开方式…", "external-link", move |a, _, _| {
                        a.job(id, Job::Open(path.clone(), true));
                    })
                } else {
                    let path = e.path.clone();
                    item!("在终端打开", "terminal", move |a, w, c| a
                        .open_cwd(&path, w, c))
                }
                let f = e.clone();
                item!("下载…", "download", move |a, _, _| a
                    .download(id, f.clone()));
                let path = e.path.clone();
                item!("复制路径", "copy", move |a, _, c| a
                    .copy(path.clone(), c));
                let path = e.path.clone();
                item!("重命名    F2", "pencil", move |a, w, c| a.show(
                    Modal::Name(id, Some(path.clone())),
                    w,
                    c
                ));
                let f = e.clone();
                item!("属性", "settings-2", move |a, _, _| a.inspect(
                    id,
                    f.clone(),
                    false
                ));
                item!("删除    Delete", "trash-2", move |a, _, _| a.inspect(
                    id,
                    e.clone(),
                    true
                ))
            }
        }
        div()
            .absolute()
            .inset_0()
            // The menu occludes its own bounds. Outside, let only a right press
            // reach the underlying target so it can open its menu in the same event.
            .capture_any_mouse_down(cx.listener(|a, e: &MouseDownEvent, _, c| {
                if e.button != MouseButton::Right {
                    c.stop_propagation();
                }
                if matches!(e.button, MouseButton::Left | MouseButton::Right) {
                    a.popup = None;
                    c.notify();
                }
            }))
            .on_scroll(|_, _, c| c.stop_propagation())
            .child(
                placement.snap_to_window_with_margin(px(10.)).child(
                    menu.max_h(
                        w.viewport_size().height
                            - px(if matches!(kind, Popup::Add) { 54. } else { 20. }),
                    )
                    .id("menu")
                    .overflow_y_scroll()
                    .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation()),
                ),
            )
    }
}
pub(super) fn ssh_command(c: &ConnectionInfo) -> String {
    let quote = |v: &str| {
        if v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.@:/".contains(c))
        {
            v.to_owned()
        } else {
            format!("'{}'", v.replace('\'', "'\\''"))
        }
    };
    let mut s = "ssh".to_owned();
    if c.port != 22 {
        s += &format!(" -p {}", c.port)
    }
    if let Some(path) = &c.key_path {
        s += &format!(" -i {}", quote(path))
    }
    format!("{s} -- {}", quote(&format!("{}@{}", c.username, c.host)))
}
