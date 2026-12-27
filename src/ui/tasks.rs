use super::controls::*;
use super::*;

impl Rusth {
    pub(super) fn task_panel(&self, mut panel: Div, t: &Session, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        let count = t.tasks.len() + usize::from(t.job.is_some());
        let footer = row()
            .h(px(35.))
            .mx(px(13.))
            .flex_shrink_0()
            .when(t.job.is_none() && t.pending.is_none(), |v| {
                v.border_t_1().border_color(rgb(p.line))
            })
            .justify_end()
            .child(
                action(cx, "task-center", move |a, w, c| {
                    if let Some(t) = a.tab(id) {
                        t.tasks_open = !t.tasks_open;
                    }
                    a.editing_path = false;
                    w.focus(&a.file_focus, c);
                })
                .aria_label("传输任务中心")
                .h(px(26.))
                .px(px(7.))
                .gap(px(5.))
                .rounded(px(5.))
                .when(t.tasks_open, |v| v.bg(rgb(p.soft)))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(ico(
                    "list",
                    15.,
                    if t.tasks_open { p.accent } else { p.dim },
                ))
                .child(label(
                    format!("任务  {count}"),
                    12.,
                    if t.tasks_open { p.accent } else { p.dim },
                )),
            );
        if t.tasks_open {
            let mut list = col()
                .id(("task-list", id))
                .max_h(px(174.))
                .overflow_y_scroll();
            if count == 0 {
                list = list.child(label("此会话暂无文件任务", 12., p.dim).p(px(10.)));
            }
            for (i, record) in t.tasks.iter().enumerate() {
                let (state, color, message) = match &record.result {
                    Ok(Completion::Finished(s)) => ("已完成", p.online, s),
                    Ok(Completion::Cancelled(s)) => ("已取消", p.dim, s),
                    Err(s) => ("失败", p.bad, s),
                };
                let time = record.started.format("%H:%M:%S").to_string();
                let tooltip = format!("{}  {}\n{}", time, record.title, message);
                let retry = record.retry.is_some()
                    && t.job.is_none()
                    && t.pending.is_none()
                    && t.term.online;
                list = list.child(
                    row()
                        .id(("task", i))
                        .px(px(10.))
                        .py(px(5.))
                        .gap(px(8.))
                        .flex_shrink_0()
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .child(label(record.title.clone(), 12., p.text).truncate())
                                .child(label(format!("{time}  {message}"), 11., p.dim).truncate()),
                        )
                        .child(label(state, 12., color).flex_shrink_0())
                        .when(retry, |v| {
                            v.child(self.ib(
                                cx,
                                "重试传输",
                                "rotate-cw",
                                false,
                                move |a, w, c| a.retry_transfer(id, i, w, c),
                            ))
                        })
                        .tooltip(move |_, c| c.new(|_| Hint(tooltip.clone().into(), p)).into()),
                );
            }
            let heading = row()
                .h(px(35.))
                .flex_shrink_0()
                .px(px(10.))
                .child(label("本次会话任务", 12., p.text).font_weight(FontWeight::SEMIBOLD))
                .child(spacer())
                .when(!t.tasks.is_empty(), |v| {
                    v.child(
                        action(cx, "clear-tasks", move |a, _, _| {
                            if let Some(t) = a.tab(id) {
                                t.tasks.clear();
                            }
                        })
                        .px(px(5.))
                        .h(px(24.))
                        .rounded(px(4.))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(label("清空记录", 12., p.dim)),
                    )
                });
            panel = panel.child(
                col()
                    .mx(px(8.))
                    .my(px(6.))
                    .rounded(px(9.))
                    .bg(rgb(p.field))
                    .child(heading)
                    .child(list),
            );
        }
        panel.child(footer)
    }
}
