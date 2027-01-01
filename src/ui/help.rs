use super::controls::*;
use super::*;
use std::collections::HashSet;

mod content;
use content::TOPICS;

type Tip = (&'static str, &'static str);
struct Shortcut(&'static str, &'static str, &'static str);
struct Group(&'static str, &'static [Shortcut]);

struct Topic {
    name: &'static str,
    icon: &'static str,
    groups: &'static [Group],
    tips: &'static [Tip],
}

pub(super) struct Help {
    pub(super) query: Field,
    topic: &'static Topic,
    expanded: HashSet<&'static str>,
    scroll: ScrollHandle,
    last_query: SharedString,
    results: Option<Vec<Matches>>,
}

struct Matches {
    topic: &'static Topic,
    shortcuts: Vec<(&'static str, &'static Shortcut)>,
    tips: Vec<Tip>,
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace(char::is_whitespace, "")
        .replace('＋', "+")
        .replace("control", "ctrl")
        .replace("回车", "enter")
        .replace("右箭头", "→")
        .replace("左箭头", "←")
        .replace("上箭头", "↑")
        .replace("下箭头", "↓")
}

fn search(text: &str) -> Option<Vec<Matches>> {
    let mut query = normalize(text);
    if query.is_empty() {
        return None;
    }
    if query.ends_with("+space") || query == "space" {
        query = query.replace("space", "空格");
    }
    // Exact key lookups show actions in each focus context, not incidental
    // mentions in longer explanations (or Ctrl+Shift+C for Ctrl+C).
    let exact = |keys: &str| {
        keys.split('/').any(|combo| {
            let key = normalize(combo);
            key == query
                || (!query.contains('+') && !key.ends_with('+') && key.replace('+', "") == query)
        })
    };
    let by_key = TOPICS
        .iter()
        .flat_map(|t| t.groups)
        .flat_map(|g| g.1)
        .any(|s| exact(s.0));
    let contains = |s: &str| normalize(s).contains(&query);
    let mut results = Vec::new();
    for topic in TOPICS {
        let mut shortcuts = Vec::new();
        let mut tips = Vec::new();
        let category = contains(topic.name);
        for &Group(name, entries) in topic.groups {
            let whole_group = category || contains(name);
            for entry in entries {
                let matches = if by_key {
                    exact(entry.0)
                } else {
                    whole_group || contains(entry.0) || contains(entry.1) || contains(entry.2)
                };
                if matches {
                    shortcuts.push((name, entry));
                }
            }
        }
        if !by_key {
            tips.extend(
                topic
                    .tips
                    .iter()
                    .copied()
                    .filter(|&(q, a)| category || contains(q) || contains(a)),
            );
        }
        if !shortcuts.is_empty() || !tips.is_empty() {
            results.push(Matches {
                topic,
                shortcuts,
                tips,
            });
        }
    }
    Some(results)
}

impl Help {
    // Read the same field snapshot as the search box, even when input and
    // rendering happen in one frame. Cursor movement must not reset scrolling.
    pub(super) fn refresh(&mut self, cx: &App) {
        let text = &self.query.read(cx).content;
        if *text == self.last_query {
            return;
        }
        self.last_query = text.clone();
        self.results = search(text);
        if self.results.is_none() {
            self.choose(self.topic);
        } else {
            self.scroll.set_offset(Point::default());
            self.expanded.clear();
        }
    }

    fn choose(&mut self, topic: &'static Topic) {
        self.topic = topic;
        self.expanded.clear();
        if let Some(&(question, _)) = topic.tips.first() {
            self.expanded.insert(question);
        }
        self.scroll.set_offset(Point::default());
    }
}

impl Rusth {
    pub(super) fn open_help(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut help = Help {
            query: Self::field(cx, "", "搜索操作、快捷键或问题", false),
            last_query: SharedString::default(),
            topic: &TOPICS[2],
            expanded: HashSet::new(),
            scroll: ScrollHandle::new(),
            results: None,
        };
        help.choose(help.topic);
        self.help = Some(help);
        w.focus(&self.focus, cx);
    }

    pub(super) fn help_page(&self, help: &Help, w: &Window, cx: &Context<Self>) -> Div {
        let p = self.p;
        let width = f32::from(w.viewport_size().width);
        let short = w.viewport_size().height <= px(813.);
        let layout = Layout::new(width, short, p);
        let top = row()
            .flex_shrink_0()
            .gap(px(12.))
            .pb(px(if short { 16. } else { 20. }))
            .mb(px(if short { 5. } else { 11. }))
            .border_b_1()
            .border_color(rgb(p.bg).blend(rgb(p.quiet).alpha(0.15)))
            .child(
                self.ib(cx, "返回连接库", "arrow-left", false, |a, w, c| {
                    a.select(0, w, c)
                })
                .ml(px(-6.)),
            )
            .child(
                label("帮助", 23., p.text)
                    .line_height(px(30.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(spacer())
            .child(self.library_search(w, cx));
        let mut rail = col()
            .id("help-nav")
            .w(px(layout.nav))
            .flex_shrink_0()
            .pt(px(13.))
            .overflow_y_scroll();
        for (index, topic) in TOPICS.iter().enumerate() {
            let active = help.results.is_none() && help.topic.name == topic.name;
            let tone = if active { p.accent } else { p.dim };
            rail = rail.child(
                action(cx, topic.name, move |a, w, c| {
                    if let Some(h) = &mut a.help {
                        h.choose(topic);
                        if !h.query.read(c).content.is_empty() {
                            h.query.update(c, |f, c| f.set("", c));
                        }
                    }
                    w.focus(&a.focus, c);
                })
                .aria_label(topic.name)
                .flex_shrink_0()
                .h(px(if layout.narrow { 34. } else { 38. }))
                .when(matches!(index, 2 | 5 | 8), |el| {
                    el.mt(px(if short { 12. } else { 16. }))
                })
                .mb(px(if short { 3. } else { 4. }))
                .rounded(px(8.))
                .px(px(if layout.narrow { 10. } else { 14. }))
                .gap(px(if layout.narrow { 8. } else { 12. }))
                .when_else(
                    active,
                    |el| {
                        el.bg(rgb(p.bg).blend(rgb(p.accent).alpha(0.13)))
                            .font_weight(FontWeight::SEMIBOLD)
                    },
                    |el| el.hover(move |s| s.bg(rgb(p.hover))),
                )
                .child(ico(topic.icon, 17., tone))
                .child(label(topic.name, layout.text, tone)),
            );
        }
        let content = if let Some(results) = &help.results {
            layout.results(help, results, cx)
        } else {
            layout.manual(help, cx)
        };
        let reader = col()
            .id("help-reader")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&help.scroll)
            .child(content.flex_shrink_0().w_full().pt(px(19.)).pb(px(31.)));
        col()
            .size_full()
            .items_center()
            .pt(px(if short { 24. } else { 41. }))
            .child(
                col()
                    .w(px(layout.width))
                    .flex_1()
                    .min_h_0()
                    .child(top)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .gap(px(layout.gap))
                            .child(rail)
                            .child(reader),
                    ),
            )
    }
}

struct Layout {
    p: Palette,
    short: bool,
    narrow: bool,
    width: f32,
    nav: f32,
    gap: f32,
    columns: f32,
    text: f32,
}

impl Layout {
    fn new(width: f32, short: bool, p: Palette) -> Self {
        let narrow = width <= 1010.;
        let (inset, nav, gap, columns) = if narrow {
            (52., 144., 21., 22.)
        } else if width <= 1160. {
            (76., 153., 25., 27.)
        } else {
            (
                88.,
                180.,
                (width * 0.036).min(52.),
                (width * 0.038).min(55.),
            )
        };
        Self {
            p,
            short,
            narrow,
            width: (width - inset).min(1140.),
            nav,
            gap,
            columns,
            text: if width <= 1170. { 13. } else { 14. },
        }
    }
    fn wash(&self) -> Rgba {
        rgb(self.p.bg).blend(rgb(self.p.surface).alpha(0.65))
    }
    fn title(&self, icon: &str, title: &'static str) -> Div {
        row()
            .h(px(26.))
            .gap(px(10.))
            .ml(px(12.))
            .mb(px(if self.short { 14. } else { 19. }))
            .child(ico(icon, 18., self.p.accent))
            .child(
                label(title, if self.narrow { 16. } else { 17. }, self.p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
    }
    fn heading(&self, name: &'static str) -> Div {
        row()
            .h(px(30.))
            .px(px(12.))
            .mb(px(6.))
            .rounded(px(4.))
            .bg(self.wash())
            .child(label(name, 13., self.p.accent).font_weight(FontWeight::SEMIBOLD))
    }
    fn shortcut(&self, entry: &Shortcut, scope: Option<&'static str>) -> Div {
        let &Shortcut(keys, title, note) = entry;
        let p = self.p;
        let mut caps = row().gap(px(4.)).flex_shrink_0();
        for (index, combo) in keys.split('/').enumerate() {
            if index != 0 {
                caps = caps.child(label("/", 11., p.quiet).mx(px(3.)))
            }
            for key in combo.split_terminator('+') {
                let key = if key.is_empty() { "+" } else { key };
                let arrow = matches!(key, "↑" | "↓" | "←" | "→");
                caps = caps.child(
                    row()
                        .justify_center()
                        .min_w(px(24.))
                        .h(px(23.))
                        .px(px(if arrow { 5. } else { 7. }))
                        .rounded(px(5.))
                        .bg(rgb(p.bg).blend(rgb(p.quiet).alpha(0.15)))
                        .child(label(key, if arrow { 15. } else { 12. }, p.text)),
                );
            }
        }
        let mut description = row()
            .flex_1()
            .min_w_0()
            .flex_wrap()
            .gap_x(px(9.))
            .child(label(title, self.text, p.text));
        if let Some(section) = scope {
            description = description.child(label(section, 12., p.quiet));
        }
        if !note.is_empty() {
            description = description.child(label(note, 12., p.quiet));
        }
        row()
            .px(px(12.))
            .py(px(5.))
            .gap(px(9.))
            .min_h(px(if self.short { 34. } else { 36. }))
            .child(description)
            .child(caps)
    }
    fn tip(&self, help: &Help, (question, answer): Tip, cx: &Context<Rusth>) -> Div {
        let p = self.p;
        let open = help.expanded.contains(question);
        let color = if open { p.accent } else { p.text };
        let button = action(cx, question, move |a, w, c| {
            if let Some(h) = &mut a.help {
                if !h.expanded.remove(question) {
                    h.expanded.insert(question);
                }
            }
            w.focus(&a.focus, c);
        })
        .aria_label(question)
        .rounded(px(9.))
        .px(px(12.))
        .gap(px(10.))
        .py(px(if open { 8. } else { 11. }))
        .min_h(px(if self.short { 41. } else { 44. }))
        .when(!open, |el| el.hover(move |s| s.bg(rgb(p.hover))))
        .child(
            label(question, self.text, color)
                .flex_1()
                .min_w_0()
                .line_height(px(21.)),
        )
        .child(ico(
            if open {
                "chevron-down"
            } else {
                "chevron-right"
            },
            14.,
            if open { p.accent } else { p.quiet },
        ));
        col().child(button).when(open, |el| {
            el.rounded(px(9.)).bg(self.wash()).mb(px(7.)).child(
                label(answer, 13., p.dim)
                    .line_height(px(24.))
                    .pl(px(12.))
                    .pr(px(17.))
                    .pb(px(14.)),
            )
        })
    }
    fn manual(&self, help: &Help, cx: &Context<Rusth>) -> Div {
        let topic = help.topic;
        let tips = col()
            .min_w_0()
            .flex_1()
            .child(self.title("book-open", "使用提示"))
            .children(topic.tips.iter().map(|&tip| self.tip(help, tip, cx)));
        if topic.groups.is_empty() {
            return tips.max_w(px(680.)).flex_none();
        }
        let width = (self.width - self.nav - self.gap - self.columns)
            * if self.narrow { 0.55 } else { 1.36 / 2.36 };
        let mut keys = col()
            .w(px(width))
            .flex_shrink_0()
            .child(self.title("keyboard", "快捷键与手势"));
        for (index, &Group(name, rows)) in topic.groups.iter().enumerate() {
            keys = keys
                .child(self.heading(name).when(index > 0, |el| {
                    el.mt(px(if self.short { 17. } else { 18. }))
                }))
                .children(rows.iter().map(|s| self.shortcut(s, None)));
        }
        div()
            .flex()
            .items_start()
            .gap(px(self.columns))
            .child(keys)
            .child(tips)
    }
    fn results(&self, help: &Help, results: &[Matches], cx: &Context<Rusth>) -> Div {
        let p = self.p;
        let count: usize = results
            .iter()
            .map(|m| m.shortcuts.len() + m.tips.len())
            .sum();
        if count == 0 {
            return col()
                .items_center()
                .gap(px(9.))
                .mt(px(45.))
                .text_color(rgb(p.quiet))
                .child("没有找到匹配的操作或问题")
                .child("试试「路径」「补全」或「Ctrl+C」")
                .child(
                    action(cx, "清空帮助关键词", Rusth::clear_query)
                        .aria_label("清空搜索")
                        .h(px(30.))
                        .text_color(rgb(p.accent))
                        .child("清空搜索"),
                );
        }
        let list = col();
        #[cfg(feature = "smoke")]
        let list = list.child(super::smoke::track_control(format!("help-results-{count}")));
        let mut list =
            list.max_w(px(690.))
                .child(label(format!("找到 {count} 条结果"), 12., p.quiet));
        for m in results {
            list = list
                .child(self.heading(m.topic.name).mt(px(20.)))
                .children(
                    m.shortcuts
                        .iter()
                        .map(|&(scope, entry)| self.shortcut(entry, Some(scope))),
                )
                .children(m.tips.iter().map(|&tip| self.tip(help, tip, cx)));
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::{search, HashSet, TOPICS};

    fn actions(query: &str) -> Vec<&'static str> {
        search(query)
            .unwrap()
            .into_iter()
            .flat_map(|m| {
                assert!(m.tips.is_empty());
                m.shortcuts.into_iter().map(|(_, entry)| entry.1)
            })
            .collect()
    }

    #[test]
    fn shortcuts_are_matched_across_focus_contexts() {
        assert_eq!(
            actions(" ctrl ＋ C "),
            ["复制选中文本", "中断当前程序", "复制远程路径", "复制文本"]
        );
        assert_eq!(actions("F2"), ["切换行内预测和列表", "重命名"]);
        assert_eq!(actions("F5"), ["刷新当前目录", "刷新性能数据"]);
        assert_eq!(actions("Space"), ["暂停或继续采样"]);
        assert_eq!(actions("ctrl f").len(), 3);
        assert_eq!(actions("Ctrl+Space"), ["查询远端候选"]);
        assert_eq!(actions("Ctrl++"), ["放大字号"]);
        assert_eq!(actions("shift+end"), ["选到首项或末项"]);
    }

    #[test]
    fn search_covers_answers_and_groups() {
        assert!(search("  ").is_none());
        assert!(search("nonexistent action").unwrap().is_empty());
        assert!(search("dpapi")
            .unwrap()
            .iter()
            .any(|m| m.topic.name == "设置与数据" && !m.tips.is_empty()));
        assert!(search("编辑路径")
            .unwrap()
            .iter()
            .any(|m| m.shortcuts.len() >= 4));
    }

    #[test]
    fn help_buttons_have_unique_names() {
        let mut names = HashSet::new();
        for topic in TOPICS {
            assert!(names.insert(topic.name));
            for &(question, answer) in topic.tips {
                assert!(names.insert(question));
                assert!(!answer.is_empty());
            }
        }
    }
}
