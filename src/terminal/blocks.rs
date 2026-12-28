use super::*;
use std::time::Duration;

const MAX_BLOCKS: usize = 500;

pub(super) enum ShellEvent {
    Prompt,
    Input,
    Output,
    End(Option<i32>),
    Clear,
    Screen,
}

#[derive(Clone, Copy)]
pub(super) struct Prompt {
    pub row: i32,
    input: Option<i32>,
}

// An OSC command can have a result even when its echo could not be matched
// to a local submission or its start has already scrolled out of history.
#[derive(Default)]
pub(super) struct Execution {
    started: Option<Instant>,
    result: Option<Outcome>,
}

#[derive(Clone, Copy)]
pub(super) struct Outcome {
    pub status: Option<i32>,
    pub duration: Option<Duration>,
}

pub(super) struct OutputDivider {
    pub row: i32,
    pub result: Outcome,
}

pub struct CommandBlock {
    pub command: String,
    pub row: i32,
    input: i32,
    output: Option<i32>,
    end: Option<i32>,
    pub duration: Option<Duration>,
    pub status: Option<i32>,
}

impl CommandBlock {
    fn map_rows(&mut self, map: impl Fn(i32) -> i32) {
        self.row = map(self.row);
        self.input = map(self.input);
        self.output = self.output.map(&map);
        self.end = self.end.map(map);
    }
}

// Reflow changes physical row counts. The number of hard breaks between
// a prompt and the cursor survives wrapping, even for identical prompts.
pub(super) struct Reflow {
    top: i32,
    lines: Vec<i32>,
    cursor: i32,
}

impl Reflow {
    fn capture(t: &Terminal) -> Self {
        let top = t.term.topmost_line().0;
        let mut lines = vec![top];
        let last = t.term.last_column();
        for row in top..t.term.bottommost_line().0 {
            if !t.term.grid()[Line(row)][last]
                .flags
                .contains(Flags::WRAPLINE)
            {
                lines.push(row + 1);
            }
        }
        let cursor = lines.partition_point(|&r| r <= t.term.grid().cursor.point.line.0) as i32 - 1;
        Self { top, lines, cursor }
    }
}

impl Terminal {
    fn tracks_rows(&self) -> bool {
        !self.markers.is_empty()
            || !self.output_dividers.is_empty()
            || self.pending.is_some()
            || self.reading.is_some()
    }

    pub(super) fn resize_grid(&mut self, size: GridSize) {
        if !self.alt() && self.tracks_rows() {
            self.reflow = Some(Reflow::capture(self));
        }
        self.term.resize(size);
        self.reanchor();
    }

    fn reanchor(&mut self) {
        if self.alt() {
            return;
        }
        let Some(before) = self.reflow.take() else {
            return;
        };
        let after = Reflow::capture(self);
        let map = |row| {
            let index = before.lines.partition_point(|&r| r <= row) as i32 - 1 - before.cursor
                + after.cursor;
            if index < 0 {
                after.top - 1
            } else {
                after
                    .lines
                    .get(index as usize)
                    .copied()
                    .unwrap_or(self.term.bottommost_line().0)
            }
        };
        for block in &mut self.markers {
            block.map_rows(map);
        }
        self.markers.retain(|b| b.row >= after.top);
        self.output_dividers.retain_mut(|d| {
            d.row = map(d.row);
            d.row > after.top
        });
        if let Some(p) = &mut self.pending {
            p.row = map(p.row);
            p.input = p.input.map(map);
        }
        self.reading = self.reading.map(map);
        self.jump = None;
        self.hover = None;
    }

    pub(super) fn advance(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let alt = self.alt();
            let before = self.term.history_size() as i32;
            // Keep enough headroom to measure scrolling when history is full.
            if !alt && self.tracks_rows() {
                let limit = 10_000 + self.term.screen_lines();
                self.term.grid_mut().update_history(limit);
            }
            // Stop at the exact byte of each event, even across SSH packet boundaries.
            let n = self
                .scanner
                .advance_until_terminated(&mut self.shell, bytes);
            let event = self.shell.event.take();
            // Finish the primary grid before switching buffers. The final CSI
            // byte performs the swap and would otherwise hide its scroll delta.
            let switching = !alt && matches!(event, Some(ShellEvent::Screen));
            let cut = if switching { n - 1 } else { n };
            self.parser.advance(&mut self.term, &bytes[..cut]);
            if switching {
                self.move_rows(before);
                if self.tracks_rows() {
                    self.reflow = Some(Reflow::capture(self));
                }
                self.parser.advance(&mut self.term, &bytes[cut..n]);
            }
            bytes = &bytes[n..];
            if self.alt() {
                self.prompt = None;
                self.submitted = None;
                continue;
            }
            if alt {
                self.reanchor();
            } else if !switching {
                self.move_rows(before);
            } else {
                self.reflow = None;
            }
            if let Some(event) = event {
                self.shell_event(event);
            }
        }
    }

    fn move_rows(&mut self, before: i32) {
        let delta = self.term.history_size() as i32 - before;
        self.term.grid_mut().update_history(5000);
        if delta > 0 {
            let top = self.term.topmost_line().0;
            let count = self.markers.len();
            self.markers.retain_mut(|m| {
                m.map_rows(|r| r - delta);
                m.row >= top
            });
            self.output_dividers.retain_mut(|d| {
                d.row -= delta;
                d.row > top
            });
            if count != self.markers.len() {
                self.jump = None;
                self.hover = None;
            }
            if let Some(p) = &mut self.pending {
                p.row -= delta;
                p.input = p.input.map(|r| r - delta);
                if p.row < top {
                    self.pending = None;
                }
            }
            self.reading = self.reading.map(|r| (r - delta).max(top));
        }
    }

    fn shell_event(&mut self, event: ShellEvent) {
        let row = self.term.grid().cursor.point.line.0;
        // Readline also repeats A/B on SIGWINCH (e.g. when the minimap
        // first appears). The existing edit still has to match its echo.
        if !matches!(event, ShellEvent::Prompt | ShellEvent::Input) {
            self.prediction.clear_line();
        }
        match event {
            ShellEvent::Clear => {
                self.markers.clear();
                self.output_dividers.clear();
                self.execution = None;
                self.prompt = None;
                self.submitted = None;
                self.pending = None;
                self.shell.ready = None;
                self.jump = None;
                self.hover = None;
                self.follow();
            }
            ShellEvent::Screen => {}
            ShellEvent::Prompt => {
                self.shell.ready = Some(false);
                self.start_prompt(row);
            }
            ShellEvent::Input => {
                self.shell.ready = Some(true);
                self.remember_prompt(row);
            }
            ShellEvent::Output => {
                if self.submitted.is_some() {
                    self.finish_command();
                }
                // Even when the echo doesn't match (for example a theme
                // redrew the prompt), C confirms a command before the next A.
                // Do not invent a history entry from remote-provided text.
                self.execution
                    .get_or_insert_default()
                    .started
                    .get_or_insert_with(Instant::now);
                self.pending = None;
                self.shell.ready = Some(false);
                if let Some(block) = self
                    .markers
                    .last_mut()
                    .filter(|b| b.end.is_none() && b.output.is_none())
                {
                    block.output = Some(row);
                }
            }
            ShellEvent::End(status) => {
                self.shell.ready = Some(false);
                self.close_block(row, status);
            }
        }
    }

    fn close_block(&mut self, row: i32, status: Option<i32>) {
        let Some(execution) = self.execution.as_mut().filter(|e| e.result.is_none()) else {
            return;
        };
        let result = Outcome {
            status,
            duration: execution.started.map(|t| t.elapsed()),
        };
        execution.result = Some(result);
        if let Some(block) = self.markers.last_mut().filter(|b| b.end.is_none()) {
            block.end = Some(row);
            block.status = status;
            block.duration = result.duration;
        }
    }

    fn start_prompt(&mut self, row: i32) -> &mut Prompt {
        self.close_block(row, None);
        // Only the first prompt after a command anchors its result. The active
        // prompt can then move independently through any number of empty lines.
        if let Some(result) = self.execution.take().and_then(|e| e.result) {
            self.output_dividers.push(OutputDivider { row, result });
            if self.output_dividers.len() > MAX_BLOCKS {
                self.output_dividers.remove(0);
            }
        }
        self.pending.insert(Prompt { row, input: None })
    }

    pub(super) fn remember_prompt(&mut self, row: i32) {
        let prompt = match &mut self.pending {
            Some(prompt) => prompt,
            None => self.start_prompt(row),
        };
        prompt.input.get_or_insert(row);
    }

    pub(super) fn finish_command(&mut self) {
        let Some(prompt) = self.submitted.take() else {
            return;
        };
        if self.alt() {
            return;
        }
        let pending = self.pending.take();
        let (first, anchor) = self.logical();
        let Some(command) = anchor
            .strip_prefix(&prompt)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        // History is derived only from edited server echo after local submission.
        // Never trust command text supplied by OSC (or store raw input).
        let row = pending.map_or(first, |p| p.row.min(first));
        let input = pending.and_then(|p| p.input).unwrap_or(first);
        self.completed = Some(command.to_owned());
        self.markers.push(CommandBlock {
            row,
            input,
            command: command.to_owned(),
            output: None,
            end: None,
            duration: None,
            status: None,
        });
        self.execution = Some(Execution::default());
        if self.markers.len() > MAX_BLOCKS {
            self.markers.remove(0);
            self.jump = None;
            self.hover = None;
        }
    }
}
