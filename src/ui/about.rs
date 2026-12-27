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
                    .mr(px(-6.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text))
                    .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.accent)))
                    .child(VERSION)
                    .into_any_element()
            }
        }
    }

    pub(super) fn about(&self, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let date = env!("RUSTH_RELEASE_DATE");
        let link = |name: &'static str, url: SharedString, color| {
            let hint = url.clone();
            action(cx, name, move |_, _, c| c.open_url(&url))
                .aria_label(name)
                .role(Role::Link)
                .h(px(28.))
                .gap(px(5.))
                .px(px(6.))
                .rounded(px(6.))
                .text_color(rgb(color))
                .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.accent)))
                .tooltip(move |_, c| c.new(|_| Hint(hint.clone(), p)).into())
                .child(name)
                .child(ico("external-link", 12., color))
        };
        let detail = |name| {
            row()
                .h(px(33.))
                .child(label(name, 13., p.dim))
                .child(spacer())
        };
        let mark = row()
            .size(px(66.))
            .rounded(px(15.))
            .justify_center()
            .bg(rgb(0x17191f))
            .child(views::logo(42., rgb(0xf2f6f9), rgb(0x40e8b1)));
        let identity = col()
            .items_center()
            .gap(px(4.))
            .child(mark)
            .child(
                label("Rusth", 25., p.text)
                    .mt(px(7.))
                    .line_height(px(32.))
                    .font_weight(FontWeight::BOLD),
            )
            .child(label("Windows 原生 SSH 终端与 SFTP 文件管理器", 13., p.dim));
        let details = col()
            .child(detail("版本").child(self.version_control(cx)))
            .child(detail("发布日期").child(label(
                if date.is_empty() {
                    "尚未发布"
                } else {
                    date
                },
                13.,
                p.text,
            )))
            .child(
                detail("官方网站").child(
                    link(
                        WEBSITE.trim_start_matches("https://"),
                        WEBSITE.into(),
                        p.accent,
                    )
                    .mr(px(-6.)),
                ),
            );
        let notice = match &self.update_status {
            Status::Available(version, package) => {
                let download = match package {
                    Package::Installer => "下载安装包",
                    Package::Portable => "下载免安装版",
                    Package::Unknown => "选择下载包",
                };
                Some(
                    col()
                        .bg(Hsla::from(rgb(p.accent)).opacity(0.08))
                        .rounded(px(9.))
                        .px(px(13.))
                        .py(px(9.))
                        .gap(px(4.))
                        .child(
                            row()
                                .h(px(23.))
                                .gap(px(6.))
                                .child(ico("arrow-up", 15., p.accent))
                                .child(
                                    label(format!("发现新版本 v{version}"), 13., p.text)
                                        .font_weight(FontWeight::SEMIBOLD),
                                ),
                        )
                        .child(
                            row()
                                .justify_between()
                                .mx(px(-6.))
                                .when(*package != Package::Unknown, |s| {
                                    s.child(link(
                                        "查看更新内容",
                                        update::release_url(version).into(),
                                        p.dim,
                                    ))
                                })
                                .child(link(download, package.url(version).into(), p.accent)),
                        ),
                )
            }
            Status::Failed(reason) => Some(
                row()
                    .justify_between()
                    .child(label(*reason, 12., p.dim))
                    .child(link("查看发布页", update::LATEST.into(), p.accent).mr(px(-6.))),
            ),
            _ => None,
        };
        let links = row()
            .justify_center()
            .gap(px(10.))
            .text_size(px(12.))
            .when(!date.is_empty(), |s| {
                s.child(link("发布说明", RELEASE.into(), p.dim))
            })
            .child(link("GitHub", REPOSITORY.into(), p.dim))
            .child(link(
                concat!(env!("CARGO_PKG_LICENSE"), " 许可证"),
                LICENSE.into(),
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
                    .w(px(374.).min(w.viewport_size().width - px(32.)))
                    .max_h(w.viewport_size().height - px(32.))
                    .rounded(px(14.))
                    .bg(rgb(p.popup))
                    .shadow_xl()
                    .child(
                        col()
                            .id("about-body")
                            .overflow_y_scroll()
                            .min_h_0()
                            .pt(px(30.))
                            .pb(px(18.))
                            .px(px(28.))
                            .gap(px(18.))
                            .child(identity)
                            .child(details)
                            .children(notice)
                            .child(links),
                    )
                    .child(
                        self.ib(cx, "关闭弹窗", "x", false, Self::cancel_modal)
                            .absolute()
                            .right(px(11.))
                            .top(px(11.)),
                    ),
            )
    }
}
