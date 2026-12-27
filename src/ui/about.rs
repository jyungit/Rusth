use super::controls::*;
use super::*;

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
    pub(super) fn about(&self, copied: bool, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let date = env!("RUSTH_RELEASE_DATE");
        let link = |name: &'static str, url: &'static str, color| {
            action(cx, name, move |_, _, c| c.open_url(url))
                .aria_label(name)
                .role(Role::Link)
                .h(px(28.))
                .gap(px(5.))
                .px(px(6.))
                .rounded(px(6.))
                .text_color(rgb(color))
                .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.accent)))
                .tooltip(move |_, c| c.new(|_| Hint(url.into(), p)).into())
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
            .child(views::logo(42., 0xf2f6f9, 0x40e8b1));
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
        let version = action(cx, "复制版本号", |a, _, c| {
            c.write_to_clipboard(ClipboardItem::new_string(VERSION.to_owned()));
            if let Some(Modal::About { copied, .. }) = &mut a.modal {
                *copied = true;
            }
        })
        .aria_label("复制版本号")
        .h(px(28.))
        .px(px(6.))
        .mr(px(-6.))
        .gap(px(7.))
        .rounded(px(6.))
        .hover(move |s| s.bg(rgb(p.hover)))
        .tooltip(move |_, c| {
            c.new(|_| {
                Hint(
                    if copied {
                        "已复制"
                    } else {
                        "复制版本号"
                    }
                    .into(),
                    p,
                )
            })
            .into()
        })
        .child(label(VERSION, 13., p.text).font_weight(FontWeight::SEMIBOLD))
        .child(if copied {
            ico("check", 14., p.online)
        } else {
            ico("copy", 14., p.quiet)
        });
        let details = col()
            .child(detail("版本").child(version))
            .child(detail("发布日期").child(label(
                if date.is_empty() {
                    "尚未发布"
                } else {
                    date
                },
                13.,
                p.text,
            )))
            .child(detail("官方网站").child(
                link(WEBSITE.trim_start_matches("https://"), WEBSITE, p.accent).mr(px(-6.)),
            ));
        let links = row()
            .justify_center()
            .gap(px(10.))
            .text_size(px(12.))
            .when(!date.is_empty(), |s| {
                s.child(link("发布说明", RELEASE, p.dim))
            })
            .child(link("GitHub", REPOSITORY, p.dim))
            .child(link(
                concat!(env!("CARGO_PKG_LICENSE"), " 许可证"),
                LICENSE,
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
