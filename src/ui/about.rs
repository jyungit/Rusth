use super::controls::*;
use super::*;
use crate::update::{self, Package, Status};

const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
const WEBSITE: &str = env!("CARGO_PKG_HOMEPAGE");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const RELEASE: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/releases/tag/v",
    env!("CARGO_PKG_VERSION")
);
const LICENSE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/LICENSE");

impl Rusth {
    fn check_update(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.update_status, Status::Checking | Status::Current) {
            return;
        }
        self.update_status = Status::Checking;
        let task = self.state.runtime.spawn(update::check());
        cx.spawn(async move |weak, cx| {
            let result = task.await.unwrap_or(Status::Failed("检查更新失败"));
            let current = result == Status::Current;
            let _ = weak.update(cx, |app, cx| {
                app.update_status = result;
                if matches!(app.modal, Some(Modal::About { .. })) {
                    cx.notify();
                }
            });
            if current {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let _ = weak.update(cx, |app, cx| {
                    if app.update_status == Status::Current {
                        app.update_status = Status::Idle;
                        if matches!(app.modal, Some(Modal::About { .. })) {
                            cx.notify();
                        }
                    }
                });
            }
        })
        .detach();
    }

    fn version_control(&self, cx: &Context<Self>) -> AnyElement {
        let p = self.p;
        match self.update_status {
            Status::Checking => label("检查中…", 13., p.dim).into_any_element(),
            Status::Current => label("已是最新", 13., p.online).into_any_element(),
            Status::Idle | Status::Available(..) | Status::Failed(_) => {
                action(cx, "about-version", Self::check_update)
                    .aria_label(concat!("v", env!("CARGO_PKG_VERSION"), "，检查更新"))
                    .h(px(28.))
                    .px(px(6.))
                    .ml(px(-6.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.accent))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(VERSION)
                    .into_any_element()
            }
        }
    }

    fn about_link(
        &self,
        cx: &Context<Self>,
        name: &'static str,
        url: SharedString,
        icon: Option<&'static str>,
        color: u32,
    ) -> Stateful<Div> {
        let p = self.p;
        let hint = url.clone();
        let button = action(cx, name, move |_, _, c| c.open_url(&url))
            .aria_label(name)
            .role(Role::Link)
            .rounded(px(6.))
            .text_color(rgb(color))
            .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.accent)))
            .tooltip(move |_, c| c.new(|_| Hint(hint.clone(), p)).into());
        let arrow = ico("arrow-up-right", 12., p.accent);
        if let Some(icon) = icon {
            button
                .group("about-link")
                .h(px(34.))
                .px(px(10.))
                .child(
                    ico(icon, 15., color)
                        .mr(px(10.))
                        .group_hover("about-link", move |s| s.text_color(rgb(p.accent))),
                )
                .child(name)
                .child(spacer())
                .child(
                    arrow
                        .opacity(0.)
                        .group_hover("about-link", |s| s.opacity(1.)),
                )
        } else {
            button
                .h(px(28.))
                .gap(px(4.))
                .px(px(6.))
                .child(name)
                .child(arrow)
        }
    }

    fn update_notice(&self, cx: &Context<Self>) -> Option<Div> {
        let p = self.p;
        let link = |name, url| self.about_link(cx, name, url, None, p.accent);
        let notice = row()
            .flex_shrink_0()
            .flex_wrap()
            .justify_between()
            .text_size(px(12.))
            .mx(px(18.))
            .mb(px(18.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(9.))
            .bg(Hsla::from(rgb(p.accent)).opacity(0.08));
        match &self.update_status {
            Status::Available(version, package) => {
                let download = match package {
                    Package::Installer => "下载安装包",
                    Package::Portable => "下载免安装版",
                    Package::Unknown => "选择下载包",
                };
                Some(
                    notice
                        .child(
                            row().gap(px(5.)).child(ico("arrow-up", 15., p.text)).child(
                                label(format!("发现新版本 v{version}"), 13., p.text)
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                        )
                        .child(
                            row()
                                .mx(px(-6.))
                                .gap(px(12.))
                                .when(*package != Package::Unknown, |s| {
                                    s.child(link(
                                        "查看更新内容",
                                        update::release_url(version).into(),
                                    ))
                                })
                                .child(link(download, package.url(version).into())),
                        ),
                )
            }
            Status::Failed(reason) => Some(
                notice
                    .py(px(8.))
                    .child(label(*reason, 12., p.dim))
                    .child(link("查看发布页", update::LATEST.into()).mr(px(-6.))),
            ),
            _ => None,
        }
    }

    pub(super) fn about(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let date = env!("RUSTH_RELEASE_DATE");
        let notice = self.update_notice(cx);
        let identity = col()
            .flex_1()
            .min_w_0()
            .pt(px(30.))
            .pb(px(26.))
            .pl(px(28.))
            .pr(px(14.))
            .child(
                row()
                    .gap(px(1.))
                    .child(views::logo(28., rgb(p.text), rgb(p.logo_prompt)).mt(px(2.)))
                    .child(
                        label("usth", 36., p.text)
                            .line_height(px(41.))
                            .font_weight(FontWeight::BOLD),
                    ),
            )
            .child(
                label(
                    "适用于 Windows 的\n原生 SSH 终端与 SFTP 文件管理器",
                    13.,
                    p.dim,
                )
                .mt(px(10.))
                .line_height(px(21.)),
            )
            .child(
                row()
                    .mt(px(20.))
                    .gap(px(6.))
                    // Reserve the same space for the version and transient check results.
                    .child(
                        row()
                            .min_w(px(59.))
                            .h(px(28.))
                            .child(self.version_control(cx)),
                    )
                    .child(label(
                        if date.is_empty() {
                            "尚未发布"
                        } else {
                            date
                        },
                        12.5,
                        p.dim,
                    )),
            );
        let link = |name, url, icon, color| self.about_link(cx, name, url, Some(icon), color);
        let links = col()
            .w(px(166.))
            .flex_shrink_0()
            .justify_center()
            .pt(px(35.))
            .pb(px(23.))
            .px(px(15.))
            .gap(px(1.))
            .when(notice.is_none(), |v| {
                v.bg(rgb(p.surface)).rounded_r(px(14.))
            })
            .child(link(
                WEBSITE.trim_start_matches("https://"),
                WEBSITE.into(),
                "globe",
                p.accent,
            ))
            .when(!date.is_empty(), |s| {
                s.child(link("发布说明", RELEASE.into(), "file-text", p.dim))
            })
            .child(link("GitHub", REPOSITORY.into(), "code-xml", p.dim))
            .child(link(
                concat!(env!("CARGO_PKG_LICENSE"), " 许可证"),
                LICENSE.into(),
                "scale",
                p.dim,
            ));
        window_row()
            .top_0()
            .bottom_0()
            .occlude()
            .bg(rgba(p.overlay))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .id("about-backdrop")
                    .on_click(cx.listener(|a, _, w, c| a.dismiss(w, c))),
            )
            .child(
                col()
                    .relative()
                    .id("about")
                    .role(Role::Dialog)
                    .aria_label("关于 Rusth")
                    .occlude()
                    .w(px(416.).min(w.viewport_size().width - px(32.)))
                    .max_h(w.viewport_size().height - px(32.))
                    .rounded(px(14.))
                    .overflow_hidden()
                    .bg(rgb(p.popup))
                    .shadow_xl()
                    .child(
                        col()
                            .id("about-body")
                            .overflow_y_scroll()
                            .min_h_0()
                            .child(
                                row()
                                    .items_stretch()
                                    .flex_shrink_0()
                                    .child(identity)
                                    .child(links),
                            )
                            .children(notice),
                    )
                    .child(
                        self.ib(cx, "关闭弹窗", "x", false, Self::cancel_modal)
                            .size(px(26.))
                            .absolute()
                            .right(px(9.))
                            .top(px(8.)),
                    ),
            )
    }
}
