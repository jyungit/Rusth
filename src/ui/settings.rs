use super::controls::*;
use super::*;

// Display order differs from the IDs saved by older builds.
const GAPS: [(&str, usize); 4] = [("关闭", 0), ("留白", 3), ("渐淡", 1), ("实线", 2)];

impl Rusth {
    fn setting(
        &self,
        cx: &Context<Self>,
        title: &'static str,
        options: impl AsRef<[&'static str]>,
        selected: usize,
        set: fn(&mut Self, usize),
    ) -> Div {
        let p = self.p;
        let options = options.as_ref();
        let selected = if selected < options.len() {
            selected
        } else {
            0
        };
        let value = options[selected];
        let expanded = matches!(self.popup, Some((Popup::Settings(Some(key)), _)) if key == title);
        let toggle = action(cx, title, move |a, _, _| {
            if let Some((Popup::Settings(open), _)) = &mut a.popup {
                *open = (!expanded).then_some(title);
            }
        })
        .aria_label(format!("{title}，{value}"))
        .aria_expanded(expanded)
        .h(px(38.))
        .px(px(10.))
        .gap(px(9.))
        .rounded(px(8.))
        .when(!expanded, |r| r.hover(move |s| s.bg(rgb(p.hover))))
        .child(title)
        .child(spacer())
        .child(label(value, 13., if expanded { p.text } else { p.dim }))
        .child(ico("chevron-down", 14., p.quiet).when(expanded, |i| {
            i.with_transformation(Transformation::rotate(radians(std::f32::consts::PI)))
        }));
        col().flex_shrink_0().child(toggle).when(expanded, |group| {
            let mut choices = row().gap(px(4.)).px(px(6.));
            for (i, &name) in options.iter().enumerate() {
                let bg = (i == selected).then_some(p.settings_switch.selected);
                choices = choices.child(
                    self.option(cx, name, bg, move |a, _, _| {
                        set(a, i);
                        if let Some((Popup::Settings(open), _)) = &mut a.popup {
                            *open = None;
                        }
                        a.store();
                    })
                    .aria_label(name)
                    .aria_selected(i == selected)
                    .flex_1()
                    .h(px(30.)),
                );
            }
            group
                .bg(Hsla::from(rgb(p.text)).opacity(0.06))
                .rounded(px(8.))
                .pb(px(6.))
                .child(choices)
        })
    }

    pub(super) fn settings_menu(
        &self,
        menu: Div,
        target: MenuAnchor,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.p;
        let section = |name: &'static str| {
            label(name, 12., p.quiet)
                .flex_shrink_0()
                .line_height(px(18.))
                .mx(px(10.))
                .mb(px(5.))
        };
        let divider = || {
            div()
                .flex_shrink_0()
                .h(px(1.))
                .mx(px(10.))
                .mt(px(9.))
                .mb(px(12.))
                .bg(Hsla::from(rgb(p.quiet)).opacity(0.18))
        };
        menu.gap_0()
            .px(px(10.))
            .pt(px(14.))
            .pb(px(9.))
            .child(section("外观"))
            .child(self.theme_setting(target, w, cx))
            .child(self.setting(
                cx,
                "连接图标",
                ["像素风景", "简约"],
                usize::from(self.prefs.simple_icons),
                |a, i| a.prefs.simple_icons = i == 1,
            ))
            .child(divider())
            .child(section("终端"))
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
                "光标样式",
                ["方块", "竖线", "下划线"],
                self.prefs.cursor,
                |a, i| a.prefs.cursor = i,
            ))
            .child(self.setting(
                cx,
                "自动补全",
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
            ))
            .child(divider())
            .child(section("文件"))
            .child(self.setting(
                cx,
                "返回上一级",
                ["双击", "单击"],
                usize::from(self.prefs.parent_single_click),
                |a, i| a.prefs.parent_single_click = i == 1,
            ))
            .child(
                row()
                    .flex_shrink_0()
                    .h(px(38.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .child("删除撤销")
                    .child(spacer())
                    .child(self.ib(cx, "缩短撤销时间", "minus", false, |a, _, _| {
                        a.prefs.undo = a.prefs.undo.saturating_sub(1);
                        a.store()
                    }))
                    .child(
                        div()
                            .w(px(48.))
                            .text_center()
                            .child(if self.prefs.undo == 0 {
                                "不撤销".to_string()
                            } else {
                                format!("{} 秒", self.prefs.undo)
                            }),
                    )
                    .child(self.ib(cx, "延长撤销时间", "plus", false, |a, _, _| {
                        a.prefs.undo = (a.prefs.undo + 1).min(10);
                        a.store()
                    })),
            )
            .when(!self.tab_layout.logo, |menu| {
                menu.child(divider()).child(
                    action(cx, "关于 Rusth", Self::show_about)
                        .h(px(34.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child("关于 Rusth"),
                )
            })
    }
}
