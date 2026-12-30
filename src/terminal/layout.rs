use super::*;

pub(super) const INSET: f32 = 6.;
const GAP: f32 = 2. * INSET + 1.;

impl blocks::Outcome {
    fn label(self) -> Option<String> {
        let symbol = if self.status? == 0 { "✓" } else { "✕" };
        Some(match self.duration {
            Some(duration) => format!("{symbol} {:.2}s", duration.as_secs_f64()),
            None => symbol.to_owned(),
        })
    }

    fn shape(self, colors: Palette, w: &Window) -> Option<ShapedLine> {
        let text = self.label()?;
        let icon = TextRun {
            len: text.chars().next()?.len_utf8(),
            font: font("Segoe UI Symbol"),
            color: rgb(colors.ansi[if self.status == Some(0) { 2 } else { 1 }]).into(),
            ..Default::default()
        };
        let time = TextRun {
            len: text.len() - icon.len,
            font: font(terminal_font(w)),
            color: Hsla::from(rgb(colors.fg)).opacity(0.8),
            ..Default::default()
        };
        let count = if time.len > 0 { 2 } else { 1 };
        Some(
            w.text_system()
                .shape_line(text.into(), px(11.), &[icon, time][..count], None),
        )
    }
}

// Rows are Alacritty grid coordinates (negative in scrollback). Only prompt
// boundaries take extra space. All other cells keep their original dimensions.
#[derive(Default)]
pub(super) struct TerminalLayout {
    pub dividers: Vec<i32>,
    top: i32,
    last: i32,
    height: f32,
    line: f32,
    offset: f32,
    limit: f32,
    pub first: i32,
    ys: Vec<f32>,
}

impl TerminalLayout {
    // Position before any inset on this row.
    fn start(&self, row: i32) -> f32 {
        (row - self.top) as f32 * self.line
            + self.dividers.partition_point(|&r| r < row) as f32 * GAP
    }

    fn find(&self, y: f32) -> i32 {
        let mut lo = self.top;
        let mut hi = self.last;
        while lo < hi {
            let mid = lo + (hi - lo + 1) / 2;
            if self.start(mid) <= y {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }

    pub fn row_y(&self, row: i32) -> f32 {
        self.ys
            .get((row - self.first) as usize)
            .copied()
            .unwrap_or_else(|| self.start(row + 1) - self.line - self.offset)
    }
    pub fn divider_y(&self, row: i32) -> f32 {
        self.row_y(row) - INSET - 1.
    }
    pub fn row_at(&self, y: f32) -> i32 {
        // Split the gap at the rule for dragging selections across blocks.
        let y = y.clamp(0., (self.height - 0.01).max(0.));
        let row = self.find(y + self.offset);
        if row > self.first && y < self.divider_y(row) {
            row - 1
        } else {
            row
        }
    }
    pub fn visible(&self, row: i32) -> bool {
        self.row_y(row) < self.height && self.row_y(row) + self.line > 0.
    }
    fn position(&mut self, y: f32) {
        self.offset = y.clamp(0., self.limit);
        self.first = self.find(self.offset);
        self.ys.clear();
        let mut count = self.dividers.partition_point(|&r| r < self.first);
        for row in self.first..=self.last {
            if self.dividers.get(count) == Some(&row) {
                count += 1;
            }
            let y = (row - self.top) as f32 * self.line + count as f32 * GAP - self.offset;
            if y >= self.height {
                break;
            }
            self.ys.push(y);
        }
    }
}

impl Terminal {
    pub(super) fn outcome_at(&self, row: i32) -> Option<blocks::Outcome> {
        self.output_dividers
            .iter()
            .rev()
            .find(|d| d.row == row)
            .map(|d| d.result)
    }

    pub(super) fn paint_dividers(&self, p: &Prefs, colors: Palette, w: &mut Window, cx: &mut App) {
        for &row in &self.layout.dividers {
            let y = self.layout.divider_y(row);
            if y < 0. || y >= f32::from(self.rect.size.height) {
                continue;
            }
            let pos = point(self.rect.left(), self.rect.top() + px(y));
            let mut width = self.rect.size.width;
            if let Some(label) = self
                .outcome_at(row)
                .and_then(|result| result.shape(colors, w))
            {
                let space = label.width() + px(10.);
                if width >= space + px(12.) {
                    let at = point(self.rect.right() - label.width(), pos.y - px(INSET));
                    let _ = label.paint(at, px(GAP), TextAlign::Left, None, w, cx);
                    width -= space;
                }
            }
            // Spacing keeps the block rhythm and exit status, without the rule.
            if p.divider == 3 {
                continue;
            }
            let line = Bounds::new(pos, size(width, px(1.)));
            if p.divider == 1 {
                w.paint_quad(fill(
                    line,
                    linear_gradient(
                        90.,
                        linear_color_stop(rgb(colors.divider), 0.38),
                        linear_color_stop(transparent_black(), 1.),
                    ),
                ))
            } else {
                w.paint_quad(fill(line, rgb(colors.divider)))
            }
        }
    }

    pub(super) fn update_layout(&mut self, enabled: bool) {
        let alt = self.alt();
        let grid = self.term.grid();
        let cursor = grid.cursor.point.line.0;
        let last = self.term.bottommost_line().0;
        let top = self.term.topmost_line().0;
        let show = enabled && !alt;
        // The current prompt is temporary. When it directly follows output,
        // deduplication below gives both the same line and the same inset.
        let prompt = self.pending.map(|p| p.row).or_else(|| {
            (show && self.shell.ready.is_none() && self.ready()).then(|| self.logical().0)
        });
        let layout = &mut self.layout;
        layout.top = top;
        layout.last = last;
        layout.line = self.lh;
        let height = f32::from(self.rect.size.height);
        layout.height = if height > 0. {
            height.max(self.lh)
        } else {
            (last + 1) as f32 * self.lh
        };
        layout.dividers.clear();
        if show {
            layout
                .dividers
                .extend(self.output_dividers.iter().map(|d| d.row));
            layout.dividers.extend(self.markers.iter().map(|m| m.row));
            // A clear can leave scrollback above an otherwise empty screen.
            // Don't put a leading gap before the very first row after a clear.
            if prompt != Some(0) || !layout.dividers.is_empty() || self.execution.is_some() {
                layout.dividers.extend(prompt);
            }
            layout.dividers.retain(|&r| r > top && r <= last);
            layout.dividers.sort_unstable();
            layout.dividers.dedup();
        }
        // Only scroll beyond grid row 0 when the cursor or content actually
        // needs that space. Trailing blank rows can absorb insets.
        layout.limit = layout.start(0);
        if layout.dividers.last().is_some_and(|&r| r >= 0) {
            let tail = ((cursor + 1)..=last)
                .rev()
                .find(|&r| !grid[Line(r)].is_clear())
                .unwrap_or(cursor);
            let overflow = layout.start(tail + 1) - layout.height;
            // A program can address the whole live screen without switching to
            // the alternate buffer. If the cursor and tail no longer fit, keep
            // just the scrollback decorations so neither is cut off.
            let cursor_y = layout.start(cursor + 1) - self.lh;
            if overflow > cursor_y && self.term.mode().contains(TermMode::SHOW_CURSOR) {
                layout.dividers.retain(|&r| r < 0);
            } else {
                layout.limit = layout.limit.max(overflow);
            }
        }
        if alt {
            layout.position(0.);
        } else {
            let y = self.reading.map_or(layout.limit, |r| layout.start(r));
            self.position_view(y);
        }
    }

    fn position_view(&mut self, y: f32) {
        let layout = &mut self.layout;
        layout.position(y);
        self.reading = (layout.offset < layout.limit).then_some(layout.first);
        let offset = (-layout.first).max(0);
        let delta = offset - self.term.grid().display_offset() as i32;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    pub fn follow(&mut self) {
        self.reading = None;
        self.term.scroll_display(Scroll::Bottom);
        if !self.alt() {
            self.layout.position(self.layout.limit);
        }
    }

    pub fn scroll(&mut self, n: i32) {
        if self.alt() || n == 0 {
            return;
        }
        let layout = &self.layout;
        // A partially clipped first row is the first step back up.
        let partial = n > 0 && layout.start(layout.first) < layout.offset;
        let row = layout
            .first
            .saturating_sub(n)
            .saturating_add(i32::from(partial))
            .clamp(layout.top, layout.last);
        self.position_view(layout.start(row))
    }

    pub fn jump_to(&mut self, i: usize) {
        if let Some(mark) = self.markers.get(i) {
            self.position_view(self.layout.start(mark.row));
            self.jump = Some((i, Instant::now()))
        }
    }

    pub fn scroll_info(&self) -> (f32, f32) {
        let l = &self.layout;
        let max = f32::from(self.rect.size.height);
        let h = (max * l.height / (l.limit + l.height).max(1.))
            .max(22.)
            .min(max);
        ((max - h) * l.offset / l.limit.max(1.), h)
    }

    pub(super) fn seek(&mut self, ratio: f32) {
        let l = &self.layout;
        let target = ratio * l.limit;
        let row = l.find(target);
        let a = l.start(row);
        let b = l.start(row + 1).min(l.limit);
        self.position_view(if target - a < b - target { a } else { b });
    }
    pub fn scrollable(&self) -> bool {
        !self.alt() && self.layout.limit > 0.
    }
    pub fn scrolled(&self) -> bool {
        !self.alt() && self.reading.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::blocks::Outcome;
    use std::time::Duration;

    #[test]
    fn result_labels_only_show_reported_status_and_available_timing() {
        let label = |status, ms: Option<u64>| {
            Outcome {
                status,
                duration: ms.map(Duration::from_millis),
            }
            .label()
        };
        assert_eq!(label(Some(0), Some(3210)).as_deref(), Some("✓ 3.21s"));
        assert_eq!(label(Some(1), Some(20)).as_deref(), Some("✕ 0.02s"));
        assert_eq!(label(Some(130), None).as_deref(), Some("✕"));
        assert_eq!(label(None, Some(20)), None);
    }
}
