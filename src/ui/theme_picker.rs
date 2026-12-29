use super::controls::*;
use super::theme::{DISPLAY_ORDER, THEMES};
use super::*;

fn preview(p: Palette, w: &Window) -> Div {
    let part = |text: &'static str, color| label(text, 13., color);
    let prompt = || {
        row()
            .child(part("dev", p.ansi[2]))
            .child(part(":", p.fg))
            .child(part("~", p.ansi[4]))
            .child(part("$", p.fg))
    };
    col()
        .w_full()
        .rounded(px(7.))
        .px(px(12.))
        .py(px(10.))
        .bg(rgb(p.term))
        .font_family(crate::terminal::terminal_font(w))
        .line_height(px(20.))
        .child(
            prompt()
                .child(part(" ls", p.ansi[6]))
                .child(part(" -F", p.ansi[3])),
        )
        .child(
            row()
                .child(part("src/", p.ansi[4]))
                .child(part("  run.sh*", p.ansi[2])),
        )
        .child(prompt().child(div().ml(px(8.)).w(px(7.)).h(px(14.)).bg(rgb(p.accent))))
}

impl Rusth {
    pub(super) fn theme_setting(&self, target: MenuAnchor, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let name = THEMES[theme::resolved_index(self.prefs.theme, w.appearance())].0;
        row()
            .p(px(6.))
            .flex_shrink_0()
            .justify_between()
            .child("主题")
            .child(
                action(cx, "选择主题", move |a, _, _| {
                    a.popup = Some((Popup::Themes, target));
                })
                .aria_label(format!("选择主题，当前{name}"))
                .w(px(146.))
                .h(px(35.))
                .px(px(10.))
                .gap(px(9.))
                .rounded(px(8.))
                .bg(rgb(p.settings_switch.track))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(div().size(px(20.)).rounded_full().bg(linear_gradient(
                    135.,
                    linear_color_stop(rgb(p.term), 0.48),
                    linear_color_stop(rgb(p.accent), 0.52),
                )))
                .child(name)
                .child(spacer())
                .child(ico("chevron-right", 16., p.dim)),
            )
    }

    pub(super) fn theme_picker(
        &self,
        menu: Div,
        target: MenuAnchor,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.p;
        let selected = theme::resolved_index(self.prefs.theme, w.appearance());
        let header = row()
            .h(px(36.))
            .flex_shrink_0()
            .gap(px(7.))
            .child(
                action(cx, "返回设置", move |a, _, _| {
                    a.popup = Some((Popup::Settings, target));
                })
                .aria_label("返回设置")
                .size(px(30.))
                .justify_center()
                .rounded(px(7.))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(
                    ico("chevron-right", 16., p.text)
                        .with_transformation(Transformation::rotate(radians(std::f32::consts::PI))),
                ),
            )
            .child(label("主题", 14., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(spacer())
            .child(label(format!("{} 款", THEMES.len()), 12., p.quiet).mr(px(7.)));
        let mut grid = col()
            .id("theme-grid")
            .min_h_0()
            .max_h(px(429.))
            .overflow_y_scroll()
            .gap(px(4.));
        for pair in DISPLAY_ORDER.chunks(2) {
            let mut line = row().flex_shrink_0().gap(px(5.));
            for &index in pair {
                let (name, palette) = THEMES[index];
                let active = index == selected;
                let caption = row()
                    .w_full()
                    .px(px(3.))
                    .mt(px(6.))
                    .child(name)
                    .when(active, |s| {
                        s.font_weight(FontWeight::SEMIBOLD)
                            .child(spacer())
                            .child(ico("check", 16., p.text))
                    });
                line = line.child(
                    action(cx, name, move |a, _, _| {
                        a.prefs.theme = index;
                        a.store();
                    })
                    .aria_label(name)
                    .aria_selected(active)
                    .flex_1()
                    .min_w_0()
                    .flex_col()
                    .p(px(6.))
                    .rounded(px(10.))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(preview(palette, w))
                    .child(caption),
                );
            }
            grid = grid.child(line.when(pair.len() == 1, |r| r.child(spacer().px(px(6.)))));
        }
        menu.px(px(10.))
            .pt(px(9.))
            .pb(px(12.))
            .gap(px(6.))
            .child(header)
            .child(grid)
    }
}
