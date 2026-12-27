use super::controls::*;
use super::*;

impl Session {
    // Only the latest result can surface inline. Dismissal leaves history intact.
    pub(super) fn transfer_failure(&self) -> Option<(&str, &str)> {
        if self.job.is_some() || self.pending.is_some() || !self.term.online || self.tasks_open {
            return None;
        }
        let task = self.tasks.front()?;
        if task.dismissed || task.retry.is_none() {
            return None;
        }
        Some((&task.title, task.result.as_ref().err()?))
    }

    // Only consume a retry once the transfer actually starts. Dismissing the
    // overwrite confirmation must leave the previous attempt retryable.
    pub(super) fn retire_retries(&mut self, next: &Job) {
        if !matches!(next, Job::Upload(_) | Job::Download(_)) {
            return;
        }
        for record in &mut self.tasks {
            if record
                .retry
                .as_ref()
                .is_some_and(|op| same_transfer(op, next))
            {
                record.retry = None;
            }
        }
    }
}

fn same_transfer(previous: &Job, next: &Job) -> bool {
    match (previous, next) {
        (Job::Upload(a), Job::Upload(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| x.local_path == y.local_path && x.remote_path == y.remote_path)
        }
        (Job::Download(a), Job::Download(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| x.local_path == y.local_path && x.remote_path == y.remote_path)
        }
        _ => false,
    }
}

impl Rusth {
    pub(super) fn task_panel(&self, panel: Div, t: &Session, cx: &Context<Self>) -> Div {
        let p = self.p;
        let id = t.id;
        if let Some((title, error)) = t.transfer_failure() {
            let tooltip = format!("{title}\n{error}");
            return panel.child(
                row()
                    .flex_shrink_0()
                    .mx(px(8.))
                    .my(px(6.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .py(px(7.))
                    .gap(px(5.))
                    .rounded(px(8.))
                    .bg(Hsla::from(rgb(p.bad)).opacity(0.08))
                    .child(ico("circle-x", 15., p.bad).mr(px(3.)))
                    .child(
                        col()
                            .id("transfer-failure")
                            .flex_1()
                            .min_w_0()
                            .child(label(title.to_owned(), 12., p.text).truncate())
                            .child(
                                label(
                                    format!(
                                        "传输失败 · {}",
                                        error.lines().next().unwrap_or_default()
                                    ),
                                    12.,
                                    p.bad,
                                )
                                .truncate(),
                            )
                            .tooltip(move |_, c| c.new(|_| Hint(tooltip.clone().into(), p)).into()),
                    )
                    .child(
                        action(cx, "重试传输", move |a, w, c| {
                            a.retry_transfer(id, 0, w, c)
                        })
                        .aria_label("重试传输")
                        .flex_shrink_0()
                        .px(px(9.))
                        .h(px(28.))
                        .rounded(px(6.))
                        .bg(rgb(p.raised))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(label("重试", 12., p.text)),
                    )
                    .child(self.ib(cx, "关闭传输提示", "x", false, move |a, _, _| {
                        if let Some(record) = a.tab(id).and_then(|t| t.tasks.front_mut()) {
                            record.dismissed = true;
                        }
                    })),
            );
        }
        if !t.tasks_open || t.tasks.is_empty() {
            return panel;
        }
        let mut list = col()
            .id(("task-list", id))
            .max_h(px(174.))
            .overflow_y_scroll();
        for (i, record) in t.tasks.iter().enumerate() {
            let (state, color, message) = match &record.result {
                Ok(Completion::Finished(s)) => ("已完成", p.online, s),
                Ok(Completion::Cancelled(s)) => ("已取消", p.dim, s),
                Err(s) => ("失败", p.bad, s),
            };
            let time = record.started.format("%H:%M:%S").to_string();
            let tooltip = format!("{}  {}\n{}", time, record.title, message);
            let retry =
                record.retry.is_some() && t.job.is_none() && t.pending.is_none() && t.term.online;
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
                        v.child(self.ib(cx, "重试传输", "rotate-cw", false, move |a, w, c| {
                            a.retry_transfer(id, i, w, c)
                        }))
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
            .child(
                action(cx, "clear-tasks", move |a, _, _| {
                    if let Some(t) = a.tab(id) {
                        t.tasks.clear();
                        t.tasks_open = false;
                    }
                })
                .px(px(5.))
                .h(px(24.))
                .rounded(px(4.))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(label("清空记录", 12., p.dim)),
            )
            .child(
                self.ib(cx, "关闭任务记录", "x", false, move |a, _, _| {
                    if let Some(t) = a.tab(id) {
                        t.tasks_open = false;
                    }
                })
                .size(px(24.)),
            );
        panel.child(
            col()
                .mx(px(8.))
                .my(px(6.))
                .rounded(px(9.))
                .bg(rgb(p.field))
                .child(heading)
                .child(list),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{same_transfer, DownloadItem, Job, UploadItem};

    #[test]
    fn retry_identity_uses_direction_and_every_path_but_not_overwrite_approval() {
        let upload = |local: &str, remote: &str, overwrite| UploadItem {
            local_path: local.into(),
            remote_path: remote.into(),
            overwrite,
        };
        let original = Job::Upload(vec![upload("a", "/a", false), upload("b", "/b", false)]);
        let next =
            |local, remote| Job::Upload(vec![upload("a", "/a", true), upload(local, remote, true)]);
        assert!(same_transfer(&original, &next("b", "/b")));
        assert!(!same_transfer(&original, &next("b", "/c")));
        assert!(!same_transfer(&original, &next("c", "/b")));
        let single = Job::Upload(vec![upload("a", "/a", false)]);
        assert!(!same_transfer(&original, &single));
        let download = Job::Download(vec![DownloadItem {
            local_path: "a".into(),
            remote_path: "/a".into(),
            overwrite: false,
        }]);
        assert!(same_transfer(&download, &download));
        assert!(!same_transfer(&single, &download));
    }
}
