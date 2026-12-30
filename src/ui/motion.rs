//! Hover transitions and file activity motion.
use super::*;
use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};

pub(super) fn sync_preference(cx: &mut App) {
    let mut enabled = 1i32;
    // SPI_GETCLIENTAREAANIMATION writes one Win32 BOOL. Keep GPUI's setting on failure.
    if unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::from_mut(&mut enabled).cast()),
            Default::default(),
        )
    }
    .is_ok()
    {
        cx.set_reduce_motion(enabled == 0);
    }
}

pub(super) type LogoHover = HoverFade<240, 140>;
pub(super) type CardHover = HoverFade<120, 120>;

#[derive(Default)]
pub(super) struct HoverFade<const IN_MS: u32, const OUT_MS: u32> {
    hovered: bool,
    start: Option<Instant>,
    from: f32,
}

impl<const IN_MS: u32, const OUT_MS: u32> HoverFade<IN_MS, OUT_MS> {
    pub(super) fn set(&mut self, hovered: bool, now: Instant, reduced: bool) {
        // Reverse at the current position even if the pointer leaves mid-transition.
        self.from = self.position(now);
        self.start = (!reduced).then_some(now);
        self.hovered = hovered;
    }

    fn position(&self, now: Instant) -> f32 {
        let Some(start) = self.start else {
            return f32::from(self.hovered);
        };
        let elapsed_ms = now.saturating_duration_since(start).as_secs_f32() * 1000.;
        if self.hovered {
            (self.from + elapsed_ms / IN_MS as f32).min(1.)
        } else {
            (self.from - elapsed_ms / OUT_MS as f32).max(0.)
        }
    }

    pub(super) fn mix(&self, w: &Window, cx: &App) -> f32 {
        let target = f32::from(self.hovered);
        if cx.reduce_motion() {
            return target;
        }
        let t = self.position(Instant::now());
        if t != target && w.is_visible() {
            w.request_animation_frame();
        }
        t * t * (3. - 2. * t)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Flow {
    Upload,
    Download,
    Delete,
}

impl Flow {
    pub(super) fn for_job(job: &Job) -> Option<Self> {
        match job {
            Job::Upload(_) | Job::Return(_) => Some(Self::Upload),
            Job::Download(_) | Job::Open(..) => Some(Self::Download),
            Job::Delete(..) => Some(Self::Delete),
            // A shell drag only starts transferring once the destination requests data.
            Job::Drag(..) | Job::Mkdir(_) | Job::Rename(..) | Job::Chmod(..) | Job::Discard(_) => {
                None
            }
        }
    }
    pub(super) fn color(self, p: Palette) -> u32 {
        if self == Self::Delete {
            p.warn
        } else {
            p.accent
        }
    }
    pub(super) fn icon(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
            Self::Delete => "trash-2",
        }
    }
}

// Repeating GPUI animations render phase zero (fully visible) with reduced motion.
fn breathe(phase: f32) -> f32 {
    0.7 + 0.3 * (std::f32::consts::TAU * phase).cos()
}

fn pulse() -> Animation {
    Animation::new(Duration::from_millis(1800))
        .repeat_synced()
        .with_max_fps(24.)
}

pub(super) fn status_dot(t: &Session, active: bool, p: Palette) -> AnyElement {
    let (color, connecting) = if t.failed.is_some() {
        (p.bad, false)
    } else if t
        .agent
        .as_ref()
        .is_some_and(|a| a.control == crate::agent::Control::Stopped)
    {
        (p.dim, false)
    } else if t.term.online {
        let running = t
            .agent
            .as_ref()
            .is_some_and(|a| a.locked() && a.output.running);
        (if running { p.info } else { p.accent }, false)
    } else {
        (if t.reconnecting { p.warn } else { p.info }, true)
    };
    let dot = controls::dot(color).size(px(6.));
    #[cfg(feature = "smoke")]
    let dot = dot.child(super::smoke::track_control(format!("tab-dot-{}", t.id)));
    if connecting {
        dot.with_animation(("connecting", t.id), pulse(), |dot, phase| {
            dot.opacity(breathe(phase))
        })
        .into_any_element()
    } else {
        dot.when(!active && t.term.online, |d| d.opacity(0.62))
            .into_any_element()
    }
}

pub(super) fn task_icon(flow: Flow, busy: bool, p: Palette) -> AnyElement {
    let icon = controls::ico(flow.icon(), 15., flow.color(p));
    if busy {
        icon.with_animation("task-busy", pulse(), |v, phase| v.opacity(breathe(phase)))
            .into_any_element()
    } else {
        icon.into_any_element()
    }
}

fn track(color: u32) -> Div {
    let bar = div()
        .relative()
        .w_full()
        .h(px(3.))
        .flex_shrink_0()
        .rounded_full()
        .bg(Hsla::from(rgb(color)).opacity(0.16));
    #[cfg(feature = "smoke")]
    let bar = bar.child(super::smoke::track_control("task-track".into()));
    bar
}

fn fill_bar(color: u32) -> Div {
    div().h_full().rounded_full().bg(rgb(color))
}

pub(super) fn transfer_progress(id: Id, percent: u64, color: u32) -> Div {
    let target = percent.min(100) as f32 / 100.;
    // Critical damping avoids overshoot. GPUI snaps straight to the target
    // when motion is reduced or a session's sidebar is first shown.
    track(color).child(fill_bar(color).with_spring(
        ("task-progress", id),
        SpringAnimation::new(SpringConfig::new(1600., 80., 1.)).to(target),
        move |bar, fraction| bar.w(relative(fraction.clamp(0., target))),
    ))
}

impl PendingDelete {
    // Keep the original undo window even if the user changes settings mid-task.
    fn countdown(&self, now: Instant, reduced: bool) -> (u64, f32) {
        let left = self.deadline.saturating_duration_since(now).as_secs_f32();
        let seconds = left.ceil();
        let remaining = if reduced { seconds } else { left };
        (
            seconds as u64,
            (remaining / self.delay.as_secs_f32()).min(1.),
        )
    }

    pub(super) fn caption(&self, now: Instant) -> String {
        match self.countdown(now, true).0 {
            0 => "即将删除".into(),
            seconds => format!("{seconds} 秒后删除"),
        }
    }

    pub(super) fn indicator(&self, now: Instant, w: &Window, cx: &App, p: Palette) -> Div {
        let reduced = cx.reduce_motion();
        let (seconds, fraction) = self.countdown(now, reduced);
        if !reduced && seconds > 0 && w.is_visible() {
            w.request_animation_frame();
        }
        track(p.warn).child(fill_bar(p.warn).w(relative(fraction)))
    }
}

#[cfg(test)]
mod tests {
    use super::{breathe, Duration, Flow, Instant, Job, LogoHover, PendingDelete};

    #[test]
    fn logo_reverses_without_jumping_and_respects_reduced_motion() {
        let mut hover = LogoHover::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(hover.position(start), 0.);
        hover.set(true, start, false);
        assert_eq!(hover.position(at(120)), 0.5);
        hover.set(false, at(120), false);
        assert_eq!(hover.position(at(120)), 0.5);
        assert_eq!(hover.position(at(190)), 0.);
        hover.set(true, at(200), false);
        assert_eq!(hover.position(at(440)), 1.);
        hover.set(false, at(440), false);
        assert_eq!(hover.position(at(580)), 0.);
        hover.set(true, at(600), true);
        assert_eq!(hover.position(at(600)), 1.);
        hover.set(false, at(601), true);
        assert_eq!(hover.position(at(601)), 0.);
    }

    #[test]
    fn tab_pulse_is_visible_at_rest_and_continuous() {
        assert_eq!(breathe(0.), 1.);
        assert!((breathe(0.5) - 0.4).abs() < 0.001);
        assert_eq!(breathe(1.), breathe(0.));
    }

    #[test]
    fn undo_counts_down_from_its_original_deadline() {
        let start = Instant::now();
        let delay = Duration::from_secs(4);
        let pending = PendingDelete {
            job: Job::Delete(vec!["x".into()], 1),
            name: "x".into(),
            deadline: start + delay,
            delay,
        };
        let midway = start + Duration::from_millis(1500);
        assert_eq!(pending.countdown(start, false), (4, 1.));
        assert_eq!(pending.countdown(midway, false), (3, 0.625));
        assert_eq!(pending.countdown(midway, true), (3, 0.75));
        assert_eq!(pending.countdown(start + delay + delay, false), (0, 0.));
    }

    #[test]
    fn task_icons_distinguish_transfer_direction_and_deletion() {
        assert_eq!(Flow::for_job(&Job::Return("x".into())), Some(Flow::Upload));
        assert_eq!(
            Flow::for_job(&Job::Open("x".into(), false)),
            Some(Flow::Download)
        );
        assert_eq!(Flow::for_job(&Job::Delete(vec![], 1)), Some(Flow::Delete));
        assert_eq!(Flow::for_job(&Job::Rename("x".into(), "y".into())), None);
        assert_eq!(Flow::for_job(&Job::Chmod("x".into(), 0, 0)), None);
    }
}
