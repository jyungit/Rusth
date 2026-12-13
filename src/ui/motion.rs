//! Motion for the 3 px rail. Each session and each transfer has its own time origin.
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
    fn band(self, seconds: f32, reduced: bool) -> Band {
        let up = self == Self::Upload;
        let length = if self == Self::Delete { 0.30 } else { 0.24 };
        let phase = (seconds / 1.4).fract();
        let travel = phase * (1. + length);
        if reduced {
            return Band {
                top: 0.40,
                length: 0.20,
                peak: 0.5,
            };
        }
        // Reflect the complete profile. The short leading edge always precedes the tail.
        Band {
            top: if up { 1. - travel } else { travel - length },
            length,
            peak: if up { 0.16 } else { 0.84 },
        }
    }
}

struct Band {
    top: f32,
    length: f32,
    peak: f32,
}
impl Band {
    fn draw(self, color: u32) -> Div {
        let bright = Hsla::from(rgb(color));
        let clear = bright.opacity(0.);
        let segment = |start, end, from, to| {
            div()
                .absolute()
                .top(relative(start))
                .bottom(relative(1. - end))
                .w_full()
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(from, 0.),
                    linear_color_stop(to, 1.),
                ))
        };
        div()
            .absolute()
            .top(relative(self.top))
            .h(relative(self.length))
            .w_full()
            .child(segment(0., self.peak, clear, bright))
            .child(segment(self.peak, 1., bright, clear))
    }
}

pub(super) fn spine(t: &Session, p: Palette, w: &Window, cx: &App) -> Div {
    let mut rail = div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(px(3.))
        .overflow_hidden()
        .bg(rgb(p.term));
    if t.failed.is_some() {
        // The dashed offline state remains identifiable without relying on color.
        return rail.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| {
                    w.paint_quad(fill(bounds, Hsla::from(rgb(p.bad)).opacity(0.4)));
                    let mut y = bounds.top();
                    while y < bounds.bottom() {
                        let height = px(5.).min(bounds.bottom() - y);
                        let dash =
                            Bounds::new(point(bounds.left(), y), size(bounds.size.width, height));
                        w.paint_quad(fill(dash, Hsla::from(rgb(p.bad)).opacity(0.34)));
                        y += px(10.);
                    }
                },
            )
            .size_full(),
        );
    }
    let reduced = cx.reduce_motion();
    let elapsed = t.since.elapsed().as_secs_f32();
    let request = || {
        if !reduced && w.is_visible() {
            w.request_animation_frame();
        }
    };
    if !t.term.online {
        request();
        let color = if t.reconnecting { p.warn } else { p.info };
        let phase = (elapsed / 1.5).fract();
        let top = if reduced {
            0.37
        } else {
            0.37 - 0.63 * (phase * std::f32::consts::PI).cos()
        };
        rail = rail.child(
            Band {
                top,
                length: 0.26,
                peak: 0.5,
            }
            .draw(color),
        );
        for i in 0..4 {
            rail = rail.child(
                div()
                    .absolute()
                    .top(relative(0.16 + i as f32 * 0.22))
                    .h(px(2.))
                    .w_full()
                    .bg(rgb(color))
                    .opacity(if i < t.stage { 0.95 } else { 0.18 }),
            );
        }
    } else if let Some((flow, start)) = t.job.as_ref().and_then(|job| job.flow) {
        request();
        rail = rail.child(
            flow.band(start.elapsed().as_secs_f32(), reduced)
                .draw(flow.color(p)),
        );
    } else if elapsed < 1.6 && !reduced {
        request();
        let alpha = (elapsed / 0.3).min(1.).min((1.6 - elapsed) / 0.6);
        rail = rail
            .bg(rgb(p.accent))
            .opacity(alpha * alpha * (3. - 2. * alpha));
    }
    rail
}

#[cfg(test)]
mod tests {
    use super::{Flow, Job};
    #[test]
    fn upload_mirrors_the_entire_download_band() {
        let mut last = 2.;
        for i in 0..140 {
            let t = i as f32 * 0.01;
            let up = Flow::Upload.band(t, false);
            let down = Flow::Download.band(t, false);
            assert!(up.top < last);
            last = up.top;
            assert!(up.peak < 0.5 && down.peak > 0.5);
            assert!(
                (up.top + up.length * up.peak + down.top + down.length * down.peak - 1.).abs()
                    < 1e-5
            );
        }
    }
    #[test]
    fn transfer_starts_at_edge_and_reduced_motion_stays_still() {
        for flow in [Flow::Upload, Flow::Download, Flow::Delete] {
            let b = flow.band(0., false);
            assert!(b.top >= 1. || b.top + b.length <= 0.);
            assert_eq!(flow.band(0., true).top, flow.band(0.6, true).top);
        }
        assert_eq!(Flow::for_job(&Job::Return("x".into())), Some(Flow::Upload));
        assert_eq!(Flow::for_job(&Job::Rename("x".into(), "y".into())), None);
        assert_eq!(Flow::for_job(&Job::Chmod("x".into(), 0, 0)), None);
    }
}
