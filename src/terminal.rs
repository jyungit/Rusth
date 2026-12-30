use crate::{prefs::Prefs, service::Input, ui::Palette};
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as CellPos, Side},
    selection::{Selection, SelectionRange, SelectionType},
    term::{cell::Flags, Config, TermMode},
    vte::{
        self,
        ansi::{Color, NamedColor, Processor, Rgb},
    },
    Term,
};
use gpui::*;
use std::{cell::RefCell, rc::Rc, time::Instant};
use tokio::sync::mpsc::UnboundedSender;
mod blocks;
pub(crate) mod completion;
mod layout;
use blocks::{CommandBlock, Prompt, ShellEvent};
use layout::TerminalLayout;
#[derive(Clone, Default)]
struct Listener(Rc<RefCell<Vec<Event>>>);
impl EventListener for Listener {
    fn send_event(&self, e: Event) {
        self.0.borrow_mut().push(e)
    }
}
#[derive(Default)]
struct Shell {
    cwd: Option<String>,
    modifiers: bool,
    ready: Option<bool>,
    event: Option<ShellEvent>,
    ignore_markers: bool,
}
impl vte::Perform for Shell {
    fn osc_dispatch(&mut self, p: &[&[u8]], _: bool) {
        if p.len() < 2 {
            return;
        }
        match p[0] {
            b"7" => {
                if let Some(uri) = std::str::from_utf8(p[1])
                    .ok()
                    .and_then(|s| s.strip_prefix("file://"))
                {
                    if let Some(i) = uri.find('/') {
                        let mut bytes = Vec::new();
                        let mut rest = &uri.as_bytes()[i..];
                        while let Some((&ch, tail)) = rest.split_first() {
                            if ch == b'%' && tail.len() >= 2 {
                                if let Some(v) = std::str::from_utf8(&tail[..2])
                                    .ok()
                                    .and_then(|s| u8::from_str_radix(s, 16).ok())
                                {
                                    bytes.push(v);
                                    rest = &tail[2..];
                                    continue;
                                }
                            }
                            bytes.push(ch);
                            rest = tail
                        }
                        self.cwd = String::from_utf8(bytes)
                            .ok()
                            .filter(|s| !s.chars().any(char::is_control));
                    }
                }
            }
            b"133" | b"633" if !self.ignore_markers => {
                self.event = match p[1] {
                    b"A" if !p.contains(&b"k=s".as_slice()) => Some(ShellEvent::Prompt),
                    b"B" => Some(ShellEvent::Input),
                    b"C" => Some(ShellEvent::Output),
                    b"D" => Some(ShellEvent::End(
                        p.get(2)
                            .and_then(|s| std::str::from_utf8(s).ok()?.parse().ok()),
                    )),
                    _ => None,
                };
            }
            _ => (),
        }
    }
    fn csi_dispatch(&mut self, p: &vte::Params, inter: &[u8], _: bool, c: char) {
        let mut it = p.iter().map(|x| x[0]);
        match (inter, c, it.next()) {
            (b">", 'm', Some(4)) => self.modifiers = it.next().unwrap_or(0) != 0,
            (b"", 'J', Some(2 | 3)) => self.event = Some(ShellEvent::Clear),
            (b"?", 'h' | 'l', _) if p.iter().any(|m| matches!(m[0], 47 | 1047 | 1049)) => {
                self.event = Some(ShellEvent::Screen)
            }
            _ => (),
        }
    }
    fn terminated(&self) -> bool {
        self.event.is_some()
    }
}
#[derive(Clone, Copy)]
struct GridSize(usize, usize);
impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.1
    }
    fn screen_lines(&self) -> usize {
        self.1
    }
    fn columns(&self) -> usize {
        self.0
    }
}
pub struct Terminal {
    term: Term<Listener>,
    listener: Listener,
    parser: Processor,
    scanner: vte::Parser,
    shell: Shell,
    pub(crate) prediction: completion::Prediction,
    pub writer: Option<UnboundedSender<Input>>,
    pub read_only: bool,
    pub markers: Vec<CommandBlock>,
    pending: Option<Prompt>,
    output_dividers: Vec<blocks::OutputDivider>,
    execution: Option<blocks::Execution>,
    layout: TerminalLayout,
    reading: Option<i32>,
    reflow: Option<blocks::Reflow>,
    pub hover: Option<usize>,
    pub jump: Option<(usize, Instant)>,
    pub rect: Bounds<Pixels>,
    pub caret: Bounds<Pixels>,
    pub cw: f32,
    pub lh: f32,
    pub dragging: bool,
    pub scroll_drag: Option<f32>,
    wheel_remainder: f32,
    prompt: Option<String>,
    submitted: Option<String>,
    pub completed: Option<String>,
    pub composition: String,
    pub pasted: Option<String>,
    pub online: bool,
}
impl Terminal {
    pub fn new() -> Self {
        let listener = Listener::default();
        let term = Term::new(
            Config {
                scrolling_history: 5000,
                kitty_keyboard: true,
                ..Default::default()
            },
            &GridSize(100, 30),
            listener.clone(),
        );
        Self {
            term,
            listener,
            parser: Processor::new(),
            scanner: vte::Parser::new(),
            shell: Shell::default(),
            prediction: Default::default(),
            writer: None,
            read_only: false,
            markers: vec![],
            pending: None,
            output_dividers: vec![],
            execution: None,
            layout: TerminalLayout::default(),
            reading: None,
            reflow: None,
            hover: None,
            jump: None,
            rect: Bounds::default(),
            caret: Bounds::default(),
            cw: 7.,
            lh: 18.,
            dragging: false,
            scroll_drag: None,
            wheel_remainder: 0.,
            prompt: None,
            submitted: None,
            completed: None,
            composition: String::new(),
            pasted: None,
            online: false,
        }
    }
    pub fn alt(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }
    /// The connection badge is an overlay, never a reason to reflow the PTY.
    /// Covering ordinary output is acceptable; it only yields while the cells it
    /// could cover are part of an active interaction: the cursor, IME text, a
    /// prediction, a selection, a result divider, or a full-screen program.
    /// The badge floats 6 px above this viewport and reaches 18 px into it.
    pub fn badge_clear(&self) -> bool {
        const BOTTOM: f32 = 18.;
        if self.alt() || self.rect.size.width < px(120.) {
            return false;
        }
        let content = self.term.renderable_content();
        let grid = self.term.grid();
        let columns = grid.columns();
        let start = columns.saturating_sub((94. / self.cw).ceil() as usize + 1);
        for row in self.layout.first.max(grid.topmost_line().0)..=grid.bottommost_line().0 {
            let dy = self.layout.divider_y(row);
            // The result label starts above the rule. As in paint_dividers,
            // skip a divider entirely when its rule is above the viewport.
            if dy - layout::INSET >= BOTTOM {
                break;
            }
            if dy >= 0.
                && self.layout.dividers.binary_search(&row).is_ok()
                && (dy < BOTTOM || self.outcome_at(row).is_some_and(|r| r.status.is_some()))
            {
                return false;
            }
            let y = self.layout.row_y(row);
            if y >= BOTTOM || y + self.lh <= 0. {
                continue;
            }
            let line = Line(row);
            if content.cursor.point.line == line
                && (content.cursor.point.column.0 >= start
                    || !self.composition.is_empty()
                    || self.prediction.suffix().is_some())
            {
                return false;
            }
            if (start..columns).any(|col| {
                content
                    .selection
                    .is_some_and(|s| s.contains(CellPos::new(line, Column(col))))
            }) {
                return false;
            }
        }
        true
    }

    pub fn set_integration(&mut self, mode: rusth_core::ShellIntegration) {
        self.shell.ignore_markers = mode == rusth_core::ShellIntegration::Off;
    }
    pub fn size(&self) -> (u32, u32) {
        (self.term.columns() as _, self.term.screen_lines() as _)
    }
    pub fn send(&self, e: Input) {
        if let Some(tx) = &self.writer {
            let _ = tx.send(e);
        }
    }
    pub fn raw(&self, s: impl Into<Vec<u8>>) {
        if !self.read_only {
            self.send(Input::Bytes(s.into()))
        }
    }
    pub fn agent_input(&mut self, text: &str) -> bool {
        if !self.read_only || !self.online {
            return false;
        }
        let Some(writer) = &self.writer else {
            return false;
        };
        if writer.send(Input::Bytes(text.as_bytes().to_vec())).is_err() {
            return false;
        }
        // MCP can take over an existing user tab, even in the background.
        self.prediction = Default::default();
        if text.ends_with('\r') && !self.alt() {
            let (row, prompt) = self.logical();
            self.remember_prompt(row);
            self.submitted = Some(prompt);
        }
        true
    }
    pub fn resized(&self) {
        let (x, y) = self.size();
        self.send(Input::Size(x, y))
    }
    pub fn write(
        &mut self,
        bytes: &[u8],
        p: &Prefs,
        colors: Palette,
    ) -> (Option<String>, Option<String>) {
        // Read the server's final, edited line, never the raw keys. Enter may
        // reach us long before the PTY echoes the last few characters.
        if self.submitted.is_some() {
            if let Some(i) = bytes.iter().position(|b| *b == b'\n') {
                self.advance(&bytes[..i]);
                self.finish_command();
                self.advance(&bytes[i..]);
            } else {
                self.advance(bytes);
            }
        } else {
            self.advance(bytes);
        }
        let mut clip = None;
        for e in self.listener.0.take() {
            match e {
                Event::PtyWrite(s) => self.raw(s),
                Event::ClipboardStore(_, s) => clip = Some(s),
                Event::ColorRequest(i, f) => {
                    let v = palette(i, colors);
                    self.raw(f(Rgb {
                        r: (v >> 16) as u8,
                        g: (v >> 8) as u8,
                        b: v as u8,
                    }))
                }
                Event::TextAreaSizeRequest(f) => {
                    let (x, y) = self.size();
                    self.raw(f(alacritty_terminal::event::WindowSize {
                        num_cols: x as _,
                        num_lines: y as _,
                        cell_width: self.cw as _,
                        cell_height: self.lh as _,
                    }))
                }
                _ => (),
            }
        }
        self.update_layout(p.divider != 0);
        (self.shell.cwd.take(), clip)
    }
    #[cfg(feature = "smoke")]
    pub fn screen(&self) -> String {
        (0..self.term.screen_lines() as i32)
            .map(|i| self.row(i))
            .collect::<Vec<_>>()
            .join("\n")
    }
    #[cfg(feature = "smoke")]
    pub fn scrollback_len(&self) -> usize {
        self.term.history_size()
    }
    #[cfg(feature = "smoke")]
    pub fn dividers(&self) -> &[i32] {
        &self.layout.dividers
    }
    #[cfg(any(test, feature = "smoke"))]
    fn row(&self, i: i32) -> String {
        self.term
            .bounds_to_string(
                CellPos::new(Line(i), Column(0)),
                CellPos::new(Line(i), self.term.last_column()),
            )
            .trim_end_matches(['\r', '\n'])
            .to_owned()
    }
    fn logical(&self) -> (i32, String) {
        let g = self.term.grid();
        let mut first = g.cursor.point.line.0;
        while first > self.term.topmost_line().0
            && g[Line(first - 1)][self.term.last_column()]
                .flags
                .contains(Flags::WRAPLINE)
        {
            first -= 1
        }
        let text = self.term.bounds_to_string(
            CellPos::new(Line(first), Column(0)),
            CellPos::new(g.cursor.point.line, self.term.last_column()),
        );
        (first, text.trim_end_matches(['\n', '\r']).to_owned())
    }
    pub fn ready(&self) -> bool {
        if self.alt() || !self.online || self.prompt.is_some() || self.submitted.is_some() {
            return false;
        }
        self.shell.ready.unwrap_or_else(|| {
            self.logical()
                .1
                .trim_end()
                .ends_with(['$', '#', '%', '>', '❯', '➜', 'λ'])
        })
    }
    pub fn input(&mut self, text: &str) {
        if !self.online || self.read_only {
            return;
        }
        self.track_edit(text);
        if !self.alt() {
            if matches!(text, "\x03" | "\x15") {
                self.prompt = None;
                self.submitted = None;
                if text == "\x03" {
                    self.pending = None;
                    self.shell.ready = None;
                }
            } else {
                if self.ready() {
                    let (row, prompt) = self.logical();
                    self.remember_prompt(row);
                    self.prompt = Some(prompt);
                }
                if text.ends_with('\r') && !text.starts_with('\x1b') {
                    // A second Enter can arrive before the first remote echo.
                    if let Some(prompt) = self.prompt.take() {
                        self.submitted = Some(prompt);
                    }
                    self.shell.ready = None;
                }
            }
        }
        self.term.selection = None;
        self.follow();
        self.raw(text.as_bytes().to_vec());
    }
    pub fn paste(&mut self, s: &str) -> bool {
        if self.read_only {
            return true;
        }
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            self.input(&format!(
                "\x1b[200~{}\x1b[201~",
                s.replace(['\x1b', '\x03'], "")
            ));
        } else if s.contains(['\n', '\t']) {
            self.pasted = Some(s);
            return false;
        } else {
            self.input(&s);
        }
        true
    }
    pub fn key(&self, k: &Keystroke) -> Option<String> {
        let m = k.modifiers;
        let mods = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
        let mode = *self.term.mode();
        let extended = mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL) || self.shell.modifiers;
        let key = k.key.as_str();
        Some(match key {
            "enter" if extended && mods > 1 => format!("\x1b[13;{mods}u"),
            "enter" => if m.alt { "\x1b\r" } else { "\r" }.into(),
            "escape" => "\x1b".into(),
            "backspace" => if m.alt {
                "\x1b\x7f"
            } else if m.control {
                "\x08"
            } else {
                "\x7f"
            }
            .into(),
            "tab" => if m.shift { "\x1b[Z" } else { "\t" }.into(),
            "up" | "down" | "left" | "right" | "home" | "end" | "f1" | "f2" | "f3" | "f4" => {
                let ch = match key {
                    "up" => 'A',
                    "down" => 'B',
                    "right" => 'C',
                    "left" => 'D',
                    "home" => 'H',
                    "end" => 'F',
                    "f1" => 'P',
                    "f2" => 'Q',
                    "f3" => 'R',
                    _ => 'S',
                };
                let pre = if mods > 1 {
                    format!("[1;{mods}")
                } else if mode.contains(TermMode::APP_CURSOR) || key.starts_with('f') {
                    "O".into()
                } else {
                    "[".into()
                };
                format!("\x1b{pre}{ch}")
            }
            "insert" | "delete" | "pageup" | "pagedown" | "f5" | "f6" | "f7" | "f8" | "f9"
            | "f10" | "f11" | "f12" => {
                let n = match key {
                    "insert" => 2,
                    "delete" => 3,
                    "pageup" => 5,
                    "pagedown" => 6,
                    "f5" => 15,
                    "f6" => 17,
                    "f7" => 18,
                    "f8" => 19,
                    "f9" => 20,
                    "f10" => 21,
                    "f11" => 23,
                    _ => 24,
                };
                if mods == 1 {
                    format!("\x1b[{n}~")
                } else {
                    format!("\x1b[{n};{mods}~")
                }
            }
            "space" if m.control => "\0".into(),
            _ if key.len() == 1 && m.control => {
                let ch = key.as_bytes()[0].to_ascii_uppercase();
                if !(64..=95).contains(&ch) {
                    return None;
                }
                format!("{}{}", if m.alt { "\x1b" } else { "" }, (ch & 31) as char)
            }
            _ if m.alt && key.len() == 1 => format!("\x1b{key}"),
            _ => return None,
        })
    }
    pub fn selection(&self) -> Option<String> {
        self.term.selection_to_string().filter(|s| !s.is_empty())
    }
    pub fn select_all(&mut self) {
        let mut s = Selection::new(
            SelectionType::Lines,
            CellPos::new(self.term.topmost_line(), Column(0)),
            Side::Left,
        );
        s.update(
            CellPos::new(self.term.bottommost_line(), self.term.last_column()),
            Side::Right,
        );
        self.term.selection = Some(s)
    }
    /// Trackpads and high-resolution wheels often send less than a line per event.
    pub fn wheel_lines(&mut self, e: &ScrollEvent) -> i32 {
        let delta = match e.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / self.lh,
        };
        if matches!(e.touch_phase, TouchPhase::Started | TouchPhase::Cancelled)
            || delta * self.wheel_remainder < 0.
        {
            self.wheel_remainder = 0.;
        }
        if e.touch_phase == TouchPhase::Cancelled {
            return 0;
        }
        let sum = self.wheel_remainder + delta;
        self.wheel_remainder = if e.touch_phase == TouchPhase::Ended {
            0.
        } else {
            sum.fract()
        };
        sum.trunc() as i32
    }
    pub fn grab_scrollbar(&mut self, y: Pixels) {
        let (top, h) = self.scroll_info();
        let grab = f32::from(y - self.rect.top()) - top;
        // Preserve the grab point inside the thumb. Track clicks seek to the pointer.
        self.scroll_drag = Some(if (0. ..=h).contains(&grab) {
            grab
        } else {
            h / 2.
        });
        self.scroll_to(y);
    }
    fn scroll_to(&mut self, y: Pixels) {
        let (_, h) = self.scroll_info();
        let ratio = ((f32::from(y - self.rect.top()) - self.scroll_drag.unwrap_or(h / 2.))
            / (f32::from(self.rect.size.height) - h).max(1.))
        .clamp(0., 1.);
        self.seek(ratio);
    }
    fn pos(&self, at: Point<Pixels>) -> (CellPos, Side) {
        let x = f32::from(at.x - self.rect.left()) / self.cw;
        let y = f32::from(at.y - self.rect.top());
        let pt = CellPos::new(
            Line(self.layout.row_at(y)),
            Column((x as usize).min(self.term.columns() - 1)),
        );
        (
            pt,
            if x.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            },
        )
    }
    pub fn mouse(&self, at: Point<Pixels>, code: u8, release: bool, shift: bool) -> bool {
        let m = *self.term.mode();
        if shift || !m.intersects(TermMode::MOUSE_MODE) {
            return false;
        }
        let (p, _) = self.pos(at);
        let x = p.column.0 + 1;
        let y = (p.line.0 + 1).max(1) as usize;
        if m.contains(TermMode::SGR_MOUSE) {
            self.raw(format!(
                "\x1b[<{code};{x};{y}{}",
                if release { 'm' } else { 'M' }
            ))
        } else if x < 224 && y < 224 {
            self.raw(vec![
                27,
                91,
                77,
                32 + if release { 3 } else { code },
                32 + x as u8,
                32 + y as u8,
            ])
        }
        true
    }
    pub fn start_select(&mut self, e: &MouseDownEvent) {
        self.dragging = true;
        if self.mouse(e.position, 0, false, e.modifiers.shift) {
            return;
        }
        let (p, side) = self.pos(e.position);
        self.term.selection = Some(Selection::new(
            match e.click_count {
                1 => SelectionType::Simple,
                2 => SelectionType::Semantic,
                _ => SelectionType::Lines,
            },
            p,
            side,
        ))
    }
    pub fn drag(&mut self, e: &MouseMoveEvent) {
        if self.scroll_drag.is_some() {
            self.scroll_to(e.position.y);
            return;
        }
        if !self.dragging {
            return;
        }
        if self
            .term
            .mode()
            .intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
            && self.mouse(e.position, 32, false, e.modifiers.shift)
        {
            return;
        }
        let (p, side) = self.pos(e.position);
        if let Some(s) = &mut self.term.selection {
            s.update(p, side)
        }
    }
    pub fn paint(
        &mut self,
        rect: Bounds<Pixels>,
        p: &Prefs,
        colors: Palette,
        focused: bool,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.rect = rect;
        let fs = p.font as f32;
        let face = font(terminal_font(w));
        let fid = w.text_system().resolve_font(&face);
        self.cw = f32::from(
            w.text_system()
                .advance(fid, px(fs), 'M')
                .map(|a| a.width)
                .unwrap_or(px(fs * 0.6)),
        )
        .max(2.);
        self.lh = (fs * 1.45).ceil();
        let cols = (f32::from(rect.size.width) / self.cw).floor().max(2.) as usize;
        let rows = (f32::from(rect.size.height) / self.lh).floor().max(1.) as usize;
        if self.size() != (cols as u32, rows as u32) {
            self.resize_grid(GridSize(cols, rows));
            self.resized()
        }
        self.update_layout(p.divider != 0);
        let content = self.term.renderable_content();
        let cursor = content.cursor.point;
        let origin = |c: CellPos| {
            point(
                rect.left() + px(c.column.0 as f32 * self.cw),
                rect.top() + px(self.layout.row_y(c.line.0)),
            )
        };
        self.caret = Bounds::new(origin(cursor), size(px(self.cw), px(self.lh)));
        if !self.alt() {
            if let Some((i, started)) = self.jump {
                if let Some(m) = self.markers.get(i).filter(|m| self.layout.visible(m.row)) {
                    let elapsed = started.elapsed().as_secs_f32();
                    let fade = if cx.reduce_motion() {
                        1.
                    } else {
                        ((1.4 - elapsed) / 0.40).clamp(0., 1.)
                    };
                    if elapsed < 1.4 {
                        let pos = origin(CellPos::new(Line(m.row), Column(0)));
                        w.paint_quad(fill(
                            Bounds::new(pos, size(rect.size.width, px(self.lh))),
                            Hsla::from(rgb(colors.accent)).opacity(0.18 * fade),
                        ));
                        if fade < 1. && w.is_visible() {
                            w.request_animation_frame();
                        }
                    }
                }
            }
            self.paint_dividers(p, colors, w, cx);
        }
        // Shape adjacent ASCII together. Wide, combining and fallback glyphs
        // stay pinned to the exact column reported by the terminal grid.
        let mut batch: Option<GlyphRun> = None;
        let dimensions = (fs, self.lh);
        for cell in content.display_iter {
            if cell.point.column.0 == 0
                && self.layout.row_y(cell.point.line.0) >= f32::from(rect.size.height)
            {
                break;
            }
            let c = cell.cell;
            let flags = c.flags;
            let Some((columns, selected)) = cell_span(cell.point, flags, content.selection) else {
                continue;
            };
            let focused_cursor = focused
                && self.online
                && cell.point == cursor
                && content.mode.contains(TermMode::SHOW_CURSOR);
            if c.c == ' '
                && !selected
                && !focused_cursor
                && c.bg == Color::Named(NamedColor::Background)
                && !flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES)
            {
                continue;
            }
            let (mut fg, opacity) = foreground(c.fg, flags, colors);
            let mut bg = ansi(c.bg, colors);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg)
            }
            let pos = origin(cell.point);
            let width = px(self.cw * columns as f32);
            let cell_bounds = Bounds::new(pos, size(width, px(self.lh)));
            if bg != colors.term {
                w.paint_quad(fill(cell_bounds, rgb(bg)))
            }
            let hidden = flags.intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER);
            let block = if !hidden && c.zerowidth().is_none() {
                block_bounds(c.c, cell_bounds)
            } else {
                None
            };
            if let Some(bounds) = block {
                w.paint_quad(fill(bounds, Hsla::from(rgb(fg)).opacity(opacity)));
            }
            if selected {
                w.paint_quad(fill(
                    cell_bounds,
                    Hsla::from(rgb(colors.accent)).opacity(colors.selection_opacity),
                ))
            }
            if focused_cursor {
                let b = match p.cursor {
                    1 => Bounds::new(pos, size(px(2.), px(self.lh))),
                    2 => Bounds::new(point(pos.x, pos.y + px(self.lh - 2.)), size(width, px(2.))),
                    _ => {
                        fg = colors.term;
                        cell_bounds
                    }
                };
                w.paint_quad(fill(b, rgb(colors.accent)));
                // Keep the cursor visible even over a solid full block.
                if let Some(bounds) = block.filter(|b| p.cursor == 0 && *b != cell_bounds) {
                    w.paint_quad(fill(bounds, rgb(fg)));
                }
            }
            if flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
                let dy = if flags.contains(Flags::STRIKEOUT) {
                    self.lh / 2.
                } else {
                    self.lh - 2.
                };
                w.paint_quad(fill(
                    Bounds::new(point(pos.x, pos.y + px(dy)), size(width, px(1.))),
                    rgb(fg),
                ))
            }
            if hidden || block.is_some() || c.c == ' ' {
                continue;
            }
            let color = Hsla::from(rgb(fg)).opacity(opacity);
            let style = flags & (Flags::BOLD | Flags::ITALIC);
            let ascii = c.c.is_ascii_graphic() && c.zerowidth().is_none();
            if let Some(run) = &mut batch {
                if ascii
                    && run.at.y == pos.y
                    && cell.point.column.0 == run.end
                    && run.color == color
                    && run.style == style
                {
                    run.text.push(c.c);
                    run.end += 1;
                    continue;
                }
            }
            if let Some(previous) = batch.take() {
                previous.paint(&face, dimensions, w, cx);
            }
            let mut text = c.c.to_string();
            if let Some(t) = c.zerowidth() {
                text.extend(t);
            }
            let run = GlyphRun {
                text,
                color,
                at: pos,
                style,
                end: cell.point.column.0 + 1,
            };
            if ascii {
                batch = Some(run);
            } else {
                run.paint(&face, dimensions, w, cx);
            }
        }
        if let Some(run) = batch {
            run.paint(&face, dimensions, w, cx);
        }
        if !self.composition.is_empty() {
            GlyphRun {
                text: self.composition.clone(),
                color: rgb(colors.accent).into(),
                at: self.caret.origin,
                style: Flags::empty(),
                end: 0,
            }
            .paint(&face, dimensions, w, cx);
        } else if focused && p.autocomplete {
            self.paint_prediction(p, colors, &face, w, cx);
        }
    }
}
// A font's block glyphs match its em square, not the terminal line height.
// Paint rectangular Unicode blocks on the same boundaries as ANSI backgrounds.
// GPUI snaps the edges to device pixels, even for fractional column advances.
fn block_bounds(ch: char, mut cell: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    match ch {
        '▀' => cell.size.height *= 0.5,
        '▁'..='█' => {
            let height = cell.size.height * ((ch as u32 - '▀' as u32) as f32 / 8.);
            cell.origin.y += cell.size.height - height;
            cell.size.height = height;
        }
        '▉'..='▏' => cell.size.width *= ('▐' as u32 - ch as u32) as f32 / 8.,
        '▐' | '▕' => {
            let width = cell.size.width * if ch == '▐' { 0.5 } else { 0.125 };
            cell.origin.x += cell.size.width - width;
            cell.size.width = width;
        }
        '▔' => cell.size.height *= 0.125,
        _ => return None,
    }
    Some(cell)
}

fn cell_span(
    point: CellPos,
    flags: Flags,
    selection: Option<SelectionRange>,
) -> Option<(usize, bool)> {
    // The wide glyph paints both columns once, even when only its trailing half is selected.
    if flags.contains(Flags::WIDE_CHAR_SPACER) {
        return None;
    }
    let wide = flags.contains(Flags::WIDE_CHAR);
    let selected = selection.is_some_and(|s| {
        s.contains(point) || (wide && s.contains(CellPos::new(point.line, point.column + 1)))
    });
    Some((if wide { 2 } else { 1 }, selected))
}
pub(crate) fn terminal_font(w: &Window) -> &'static str {
    static FAMILY: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    FAMILY.get_or_init(|| {
        let fonts = w.text_system().all_font_names();
        ["Cascadia Mono", "Cascadia Code", "Consolas"]
            .into_iter()
            .find(|f| fonts.iter().any(|name| name == f))
            .unwrap_or("Courier New")
    })
}
struct GlyphRun {
    text: String,
    color: Hsla,
    at: Point<Pixels>,
    style: Flags,
    end: usize,
}
impl GlyphRun {
    fn paint(self, face: &Font, (fs, h): (f32, f32), w: &mut Window, cx: &mut App) {
        let mut font = face.clone();
        if self.style.contains(Flags::BOLD) {
            font.weight = FontWeight::BOLD;
        }
        if self.style.contains(Flags::ITALIC) {
            font.style = FontStyle::Italic;
        }
        let run = TextRun {
            len: self.text.len(),
            font,
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = w
            .text_system()
            .shape_line(self.text.into(), px(fs), &[run], None);
        let _ = line.paint(self.at, px(h), TextAlign::Left, None, w, cx);
    }
}
fn foreground(c: Color, flags: Flags, p: Palette) -> (u32, f32) {
    if flags.contains(Flags::DIM) {
        if let Some(dim) = &p.dim_ansi {
            match c {
                Color::Named(n) => return (palette(n.to_dim() as usize, p), 1.),
                Color::Indexed(i @ 0..=7) => return (dim[i as usize], 1.),
                Color::Indexed(i @ 8..=15) => return (p.ansi[i as usize - 8], 1.),
                _ => (),
            }
        }
        return (ansi(c, p), 0.6);
    }
    (ansi(c, p), 1.)
}
fn ansi(c: Color, p: Palette) -> u32 {
    match c {
        Color::Named(n) => palette(n as usize, p),
        Color::Indexed(i) => palette(i as usize, p),
        Color::Spec(c) => (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32,
    }
}
fn palette(i: usize, p: Palette) -> u32 {
    match i {
        0..=15 => p.ansi[i],
        16..=231 => {
            let n = i - 16;
            let v = |x: usize| [0, 95, 135, 175, 215, 255][x % 6];
            v(n / 36) * 65536 + v(n / 6) * 256 + v(n)
        }
        232..=255 => (8 + 10 * (i as u32 - 232)) * 0x010101,
        257 => p.term,
        258 => p.accent,
        259..=266 => p
            .dim_ansi
            .as_ref()
            .map_or(p.ansi[i - 259], |dim| dim[i - 259]),
        267 => p.bright_fg,
        268 => p.dim_fg,
        _ => p.fg,
    }
}
impl Terminal {
    pub fn reset(&mut self, p: &Prefs, colors: Palette) {
        self.prediction = Default::default();
        self.writer = None;
        self.online = false;
        self.shell = Shell {
            ignore_markers: self.shell.ignore_markers,
            ..Default::default()
        };
        self.pending = None;
        self.execution = None;
        self.reading = None;
        self.scanner = vte::Parser::new();
        self.parser = Processor::new();
        self.prompt = None;
        self.submitted = None;
        self.completed = None;
        self.pasted = None;
        self.term.selection = None;
        self.hover = None;
        self.jump = None;
        self.scroll_drag = None;
        self.wheel_remainder = 0.;
        self.dragging = false;
        self.composition.clear();
        self.write(
            b"\x1b[0m\x1b[?1049l\x1b[?1;9;66;1000;1002;1003;1004;1006;2004;2026l\x1b[?25h\x1b[=0u\r\n",
            p,
            colors,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        foreground, palette, Color, Column, Dimensions, Flags, GridSize, Input, Keystroke, Line,
        NamedColor, Prefs, Rgb, TermMode, Terminal,
    };
    use crate::ui::theme::{DARK, GRUVBOX_DARK, LIGHT, MIDNIGHT};
    fn session() -> Terminal {
        let mut t = Terminal::new();
        t.online = true;
        t
    }
    fn feed(t: &mut Terminal, s: &str) -> (Option<String>, Option<String>) {
        t.write(s.as_bytes(), &Prefs::default(), DARK)
    }
    const PROMPT: &str = "\x1b]133;A\x07host\r\nλ \x1b]133;B\x07";

    #[test]
    fn rectangular_blocks_fill_the_grid_without_changing_selection_text() {
        use gpui::{point, px, size, Bounds};
        let cell = Bounds::new(point(px(20.25), px(3.)), size(px(8.75), px(23.)));
        let rect = |ch| super::block_bounds(ch, cell).unwrap();
        assert_eq!(rect('█'), cell);
        assert_eq!(rect('▀').bottom(), rect('▄').top());
        assert_eq!(rect('▌').right(), rect('▐').left());
        assert_eq!(rect('▉').right(), rect('▕').left());
        assert_eq!(rect('▔').bottom(), rect('▇').top());
        assert_eq!(rect('▁').bottom(), cell.bottom());
        assert_eq!(rect('▏').size.width * 8., cell.size.width);
        assert!(super::block_bounds('░', cell).is_none());
        let mut t = session();
        feed(&mut t, "▀▌██▐▄");
        t.select_all();
        assert_eq!(t.selection().unwrap().trim(), "▀▌██▐▄");
    }

    #[test]
    fn badge_yields_to_interaction_but_not_to_covered_text() {
        let mut t = session();
        t.rect.size = gpui::size(gpui::px(700.), gpui::px(540.));
        feed(&mut t, "short line");
        assert!(t.badge_clear());
        feed(&mut t, "\x1b[1;96H");
        assert!(!t.badge_clear(), "cursor");
        feed(&mut t, "中\x1b[H");
        assert!(t.badge_clear(), "wide text under the badge stays covered");
        feed(&mut t, "\x1b[2J\x1b[2;94H\x1b[44m    \x1b[0m\x1b[H");
        assert!(t.badge_clear(), "painted background on row two");
        feed(&mut t, "\x1b[2J\x1b[3;95Htext\x1b[H");
        assert!(t.badge_clear());
        t.select_all();
        assert!(!t.badge_clear(), "selection");
        t.term.selection = None;
        for i in 0..40 {
            feed(&mut t, &format!("line {i}\r\n"));
        }
        t.scroll(5);
        assert!(t.scrolled() && t.badge_clear(), "scrolled history");
        feed(&mut t, "\x1b[?1049h");
        assert!(t.alt() && !t.badge_clear());
        feed(&mut t, "\x1b[?1049l");
        assert!(t.badge_clear());
    }

    #[test]
    fn badge_avoids_result_text_above_the_divider() {
        let mut t = session();
        t.lh = 22.;
        t.rect.size = gpui::size(gpui::px(700.), gpui::px(663.));
        // Fill the last row to push the result up to the bottom of the badge.
        feed(&mut t, "\x1b]133;A\x07$ \x1b]133;B\x07true\r\n\x1b]133;C\x07\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07\x1b[30;1H");
        assert_eq!(t.outcome_at(1).unwrap().status, Some(0));
        for (height, dy, clear) in [(663., 18., false), (668., 23., false), (669., 24., true)] {
            t.rect.size.height = gpui::px(height);
            t.update_layout(true);
            assert_eq!(t.layout.divider_y(1), dy);
            assert_eq!(t.badge_clear(), clear, "divider at {dy}");
        }
    }

    #[test]
    fn empty_enter_keeps_the_divider_below_output() {
        let mut t = session();
        feed(&mut t, "$ ");
        t.input("ls\r");
        feed(&mut t, "ls\r\none\r\n$ ");
        assert_eq!(t.completed.take().as_deref(), Some("ls"));
        assert_eq!(t.layout.dividers, [2]);
        for (input, row) in [("", 3), ("", 4), ("   ", 5)] {
            t.input(&format!("{input}\r"));
            feed(&mut t, &format!("{input}\r\n$ "));
            assert_eq!(t.layout.dividers, [2, row]);
            assert!(t.outcome_at(2).unwrap().status.is_none());
            assert!(t.outcome_at(row).is_none());
            assert!(t.completed.is_none());
            assert_eq!(t.markers.len(), 1);
        }
        t.input("pwd\r");
        feed(&mut t, "pwd\r\n/home\r\n$ ");
        assert_eq!(t.markers[1].row, 5);
        assert_eq!(t.completed.as_deref(), Some("pwd"));
        assert_eq!(t.layout.dividers, [2, 5, 7]);
    }

    #[test]
    fn rapid_empty_enters_keep_the_next_command_on_its_own_row() {
        let mut t = session();
        feed(&mut t, "$ ");
        t.input("ls\r");
        feed(&mut t, "ls\r\none\r\n$ ");
        t.input("\r");
        t.input("\r");
        feed(&mut t, "\r\n$ \r\n$ ");
        assert_eq!(t.layout.dividers, [2, 4]);
        t.input("pwd\r");
        feed(&mut t, "pwd\r\n/home\r\n$ ");
        assert_eq!(t.markers[1].row, 4);
        assert_eq!(t.layout.dividers, [2, 4, 6]);
    }

    #[test]
    fn empty_prompt_divider_follows_output_through_reflow_and_scrollback() {
        let mut t = session();
        feed(&mut t, "$ ");
        t.input("ls\r");
        feed(&mut t, "ls\r\nabcdefghijk\r\n$ ");
        t.input("\r");
        feed(&mut t, "\r\n$ ");
        t.resize_grid(GridSize(8, 4));
        t.update_layout(true);
        assert_eq!(t.layout.dividers.len(), 2);
        let row = t.layout.dividers[0];
        assert_eq!(t.row(row - 1), "ijk");
        t.update_layout(false);
        assert!(t.layout.dividers.is_empty());
        feed(&mut t, "\x1b[?1049h\x1b[2J");
        assert!(t.layout.dividers.is_empty());
        t.resize_grid(GridSize(20, 4));
        feed(&mut t, "\x1b[?1049l");
        feed(&mut t, &"\r\n".repeat(8));
        let row = t.layout.dividers[0];
        assert!(row < 0);
        assert_eq!(t.row(row - 1), "abcdefghijk");
        feed(&mut t, &"\r\n".repeat(5100));
        assert!(t.output_dividers.is_empty());
    }

    #[test]
    fn empty_enter_keeps_multiline_prompt_divider_across_packets() {
        for protocol in ["133", "633"] {
            let mut t = session();
            let prompt = PROMPT.replace("133", protocol);
            let end = format!("\x1b]{protocol};D;0\x07");
            feed(&mut t, &prompt);
            t.input("ls\r");
            feed(
                &mut t,
                &format!("ls\r\n\x1b]{protocol};C\x07one\r\n{end}{prompt}"),
            );
            assert_eq!(t.layout.dividers, [3]);
            t.input("\r");
            for &byte in format!("\r\n{end}{prompt}").as_bytes() {
                t.write(&[byte], &Prefs::default(), DARK);
                assert_eq!(t.layout.dividers.first(), Some(&3));
                assert_eq!(t.outcome_at(3).unwrap().status, Some(0));
            }
            assert!(t.ready());
            assert_eq!(t.layout.dividers, [3, 5]);
            assert!(t.outcome_at(5).is_none());
            assert_eq!(t.markers.len(), 1);
        }
    }

    #[test]
    fn multiline_prompt_and_command_events_across_every_packet_boundary() {
        let response = format!("false\r\n\x1b]133;C\x07message\r\n\x1b]133;D;1\x1b\\{PROMPT}");
        for split in 0..=response.len() {
            let mut t = session();
            feed(&mut t, PROMPT);
            assert!(t.ready());
            assert!(t.layout.dividers.is_empty());
            t.input("false\r");
            t.write(&response.as_bytes()[..split], &Prefs::default(), DARK);
            t.write(&response.as_bytes()[split..], &Prefs::default(), DARK);
            assert_eq!(t.completed.as_deref(), Some("false"));
            assert_eq!(t.markers[0].status, Some(1));
            assert!(t.markers[0].duration.is_some());
            let result = t.outcome_at(3).unwrap();
            assert_eq!(result.status, Some(1));
            assert_eq!(result.duration, t.markers[0].duration);
            assert!(t.ready());
            assert_eq!(t.layout.dividers, [3]);
            assert_eq!(t.layout.row_y(3), 3. * t.lh + 13.);
            assert_eq!(t.layout.row_y(4), t.layout.row_y(3) + t.lh);
            t.input("pwd\r");
            feed(&mut t, "pwd\r\n");
            assert_eq!(t.markers[1].row, 3);
            assert_eq!(t.layout.dividers, [3]);
        }
    }
    #[test]
    fn prompt_after_an_unmatched_echo_does_not_require_a_saved_command() {
        let mut t = session();
        feed(&mut t, "\x1b]633;A\x07custom:\x1b]633;B\x07\r\n\x1b]633;C\x07out\r\n\x1b]633;D;0\x07\x1b]633;A\x07next:\x1b]633;B\x07");
        assert_eq!(t.layout.dividers, [2]);
        assert_eq!(t.outcome_at(2).unwrap().status, Some(0));
        assert!(t.completed.is_none() && t.markers.is_empty());
    }
    #[test]
    fn integration_can_be_disabled_and_osc_does_not_supply_history() {
        let mut t = session();
        t.set_integration(rusth_core::ShellIntegration::Off);
        feed(&mut t, "\x1b]633;A\x07custom:\x1b]633;B\x07");
        assert!(!t.ready());
        t.set_integration(rusth_core::ShellIntegration::Detect);
        feed(&mut t, "\r\n\x1b]633;A\x07custom:\x1b]633;B\x07");
        assert!(t.ready());
        feed(
            &mut t,
            "\x1b]633;E;fake command\x07\x1b]633;C\x07Password: ",
        );
        t.input("secret\r");
        feed(&mut t, "\r\n\x1b]633;D;2\x07");
        assert!(t.completed.is_none() && t.markers.is_empty());
    }

    #[test]
    fn variable_gaps_map_mouse_selection_and_reporting_without_changing_grid() {
        use gpui::{point, px, MouseDownEvent, MouseMoveEvent};
        let mut t = session();
        t.rect.origin = point(px(10.), px(8.));
        feed(&mut t, "$ ");
        t.input("ls\r");
        feed(&mut t, "ls\r\none\r\n$ ");
        let original = t.size();
        assert_eq!(t.layout.dividers, [2]);
        let at = |x: f32, y: f32| point(px(10. + x), px(8. + y));
        assert_eq!(t.layout.divider_y(2), 42.);
        assert_eq!(t.pos(at(1., 41.)).0.line, Line(1));
        assert_eq!(t.pos(at(1., 47.)).0.line, Line(2));
        t.start_select(&MouseDownEvent {
            position: at(0., 24.),
            click_count: 1,
            ..Default::default()
        });
        t.drag(&MouseMoveEvent {
            position: at(6., 53.),
            ..Default::default()
        });
        assert_eq!(t.selection().as_deref(), Some("one\n$"));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        t.writer = Some(tx);
        feed(&mut t, "\x1b[?1000h\x1b[?1006h");
        assert!(t.mouse(at(8., 63.), 0, false, false));
        assert!(matches!(rx.try_recv(), Ok(Input::Bytes(b)) if b==b"\x1b[<0;2;3M"));
        t.update_layout(false);
        assert_eq!(t.layout.row_y(2), 36.);
        assert!(t.layout.dividers.is_empty());
        assert_eq!(t.size(), original);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn extra_scroll_is_reachable_even_before_alacritty_has_history() {
        let mut t = session();
        t.resize_grid(GridSize(30, 5));
        t.rect.size.height = gpui::px(90.);
        feed(&mut t, "$ ");
        for _ in 0..2 {
            t.input("ls\r");
            feed(&mut t, "ls\r\none\r\n$ ");
        }
        assert_eq!(t.term.history_size(), 0);
        assert!(t.scrollable() && !t.scrolled());
        assert_eq!(t.layout.row_y(4), 72.);
        feed(&mut t, "\x1b[H");
        assert_eq!(t.layout.row_y(0), 0.);
        assert_eq!(t.layout.row_y(4), 72.);
        feed(&mut t, "\x1b[5;3H");
        t.scroll(1);
        assert!(t.scrolled());
        t.scroll(1);
        assert_eq!(t.layout.row_y(0), 0.);
        t.input("ls\r");
        assert!(!t.scrolled());
        feed(&mut t, "ls\r\ntwo\r\n$ ");
        t.jump_to(0);
        assert_eq!(t.layout.row_y(t.markers[0].row), 0.);
        feed(&mut t, "\r\nmore\r\n");
        assert_eq!(t.layout.row_y(t.markers[0].row), 0.);
        t.follow();
        assert_eq!(t.layout.row_y(4), 72.);
    }

    #[test]
    fn repeated_wrapped_commands_keep_their_starts_after_normal_and_alt_resize() {
        let mut t = session();
        feed(&mut t, "$ ");
        for _ in 0..3 {
            t.input("abcdefghijk\r");
            feed(&mut t, "abcdefghijk\r\nabcdefghijk\r\n$ ");
        }
        t.resize_grid(GridSize(8, 9));
        t.update_layout(true);
        for m in &t.markers {
            assert!(t.row(m.row).starts_with("$ abc"));
        }
        feed(&mut t, "\x1b[?1049h\x1b[2J\x1b]133;A\x07");
        assert!(t.alt() && t.layout.dividers.is_empty());
        t.resize_grid(GridSize(30, 10));
        feed(&mut t, "\x1b[?1049l");
        assert_eq!(t.markers.len(), 3);
        for m in &t.markers {
            assert_eq!(t.row(m.row), "$ abcdefghijk");
        }
        assert_eq!(t.layout.dividers.len(), 3);
        feed(&mut t, "\x1b[2J\x1b[H$ ");
        assert!(t.markers.is_empty() && t.layout.dividers.is_empty());
    }
    #[test]
    fn fine_wheel_deltas_accumulate_until_a_line_or_direction_change() {
        use gpui::{point, px, ScrollDelta, ScrollEvent, TouchPhase};
        let mut t = session();
        let event = |dy| ScrollEvent {
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        };
        for _ in 0..3 {
            assert_eq!(t.wheel_lines(&event(4.5)), 0);
        }
        assert_eq!(t.wheel_lines(&event(4.5)), 1);
        assert_eq!(t.wheel_lines(&event(9.)), 0);
        assert_eq!(t.wheel_lines(&event(-18.)), -1);
        assert_eq!(t.wheel_lines(&event(9.)), 0);
        assert_eq!(
            t.wheel_lines(&ScrollEvent {
                touch_phase: TouchPhase::Started,
                ..event(9.)
            }),
            0
        );
        assert_eq!(
            t.wheel_lines(&ScrollEvent {
                delta: ScrollDelta::Lines(point(0., 3.)),
                ..Default::default()
            }),
            3
        );
    }
    #[test]
    fn thumb_grab_does_not_jump_to_center() {
        let mut t = session();
        t.rect.size.height = gpui::px(600.);
        feed(&mut t, &"row\r\n".repeat(500));
        t.scroll(125);
        let before = t.term.grid().display_offset();
        let (top, _) = t.scroll_info();
        t.grab_scrollbar(gpui::px(top + 2.));
        assert_eq!(before, t.term.grid().display_offset());
        t.scroll_to(gpui::px(top + 22.));
        assert!(t.term.grid().display_offset() < before);
        t.grab_scrollbar(gpui::px(0.));
        assert_eq!(t.term.grid().display_offset(), t.term.history_size());
    }
    #[test]
    fn drag_selection_paints_each_wide_glyph_once() {
        use gpui::{point, px, MouseDownEvent, MouseMoveEvent};
        let mut t = session();
        feed(&mut t, "A中文B");
        let cw = t.cw;
        let at = |column: f32| point(px(column * cw), px(1.));
        for (start, end, text, spans) in [
            (0., 6., "A中文B", vec![(0, 1), (1, 2), (3, 2), (5, 1)]),
            (1., 2., "中", vec![(1, 2)]),
            (3., 2., "中", vec![(1, 2)]),
            (2., 4., "中文", vec![(1, 2), (3, 2)]),
        ] {
            t.start_select(&MouseDownEvent {
                position: at(start),
                click_count: 1,
                ..Default::default()
            });
            t.drag(&MouseMoveEvent {
                position: at(end),
                ..Default::default()
            });
            assert_eq!(t.selection().as_deref(), Some(text));
            let content = t.term.renderable_content();
            let painted: Vec<_> = content
                .display_iter
                .take(6)
                .filter_map(|cell| {
                    let (width, selected) =
                        super::cell_span(cell.point, cell.cell.flags, content.selection)?;
                    selected.then_some((cell.point.column.0, width))
                })
                .collect();
            assert_eq!(painted, spans, "drag from {start} to {end}");
        }
    }
    #[test]
    fn ansi_unicode_and_truecolor() {
        let mut t = session();
        feed(&mut t, "\x1b[38;2;20;150;200m中a\x1b[38;5;202mb");
        let line = &t.term.grid()[Line(0)];
        assert_eq!(
            line[Column(0)].fg,
            Color::Spec(Rgb {
                r: 20,
                g: 150,
                b: 200
            })
        );
        assert!(line[Column(1)].flags.contains(Flags::WIDE_CHAR_SPACER));
        assert_eq!(line[Column(2)].c, 'a');
        assert_eq!(line[Column(3)].fg, Color::Indexed(202));
        assert_eq!(palette(202, LIGHT), 0xff5f00);
        t.select_all();
        assert!(t.selection().unwrap().contains("中ab"));
    }
    #[test]
    fn light_terminal_colors() {
        assert_eq!(palette(NamedColor::Background as usize, LIGHT), 0xe5e4dc);
        assert_eq!(palette(NamedColor::Foreground as usize, LIGHT), 0x333c38);
        assert_eq!(palette(NamedColor::Cursor as usize, LIGHT), 0x225f52);
        let dim = |color| foreground(color, Flags::DIM, LIGHT);
        assert_eq!(dim(Color::Named(NamedColor::Foreground)), (0x5b655f, 1.));
        assert_eq!(dim(Color::Indexed(4)), (0x4e6780, 1.));
        assert_eq!(dim(Color::Indexed(12)), (0x365c80, 1.));
    }
    #[test]
    fn ayu_dark_terminal_colors() {
        assert_eq!(palette(NamedColor::Foreground as usize, DARK), 0xc9cec6);
        assert_eq!(palette(NamedColor::Background as usize, DARK), 0x171818);
        assert_eq!(palette(NamedColor::Cursor as usize, DARK), 0x8ecbb8);
        assert_eq!(palette(2, DARK), 0xa7cc8c);
        assert_eq!(palette(10, DARK), 0xc0e6a5);
        let dim = |color| foreground(color, Flags::DIM, DARK);
        assert_eq!(dim(Color::Named(NamedColor::Foreground)), (0x8d9993, 1.));
        assert_eq!(dim(Color::Named(NamedColor::Green)), (0x7d996c, 1.));
        assert_eq!(dim(Color::Indexed(2)), (0x7d996c, 1.));
        assert_eq!(dim(Color::Indexed(10)), (0xa7cc8c, 1.));
    }
    #[test]
    fn gruvbox_terminal_colors() {
        let p = GRUVBOX_DARK;
        assert_eq!(palette(NamedColor::Foreground as usize, p), 0xebdbb2);
        assert_eq!(palette(NamedColor::Background as usize, p), 0x282828);
        assert_eq!(palette(NamedColor::Cursor as usize, p), 0x83a598);
        assert_eq!(palette(NamedColor::BrightForeground as usize, p), 0xfbf1c7);
        assert_eq!(palette(3, p), 0xd79921);
        assert_eq!(palette(11, p), 0xfabd2f);
        let dim = |color| foreground(color, Flags::DIM, p);
        assert_eq!(dim(Color::Named(NamedColor::Foreground)), (0x766b5d, 1.));
        assert_eq!(dim(Color::Named(NamedColor::Yellow)), (0x966a17, 1.));
        assert_eq!(dim(Color::Indexed(3)), (0x966a17, 1.));
        assert_eq!(dim(Color::Indexed(11)), (0xd79921, 1.));
        assert_eq!(palette(202, p), 0xff5f00);
        assert_eq!(palette(239, p), 0x4e4e4e);
        assert_eq!(
            foreground(Color::Spec(Rgb { r: 1, g: 2, b: 3 }), Flags::empty(), p),
            (0x010203, 1.)
        );
    }
    #[test]
    fn midnight_terminal_colors() {
        let p = MIDNIGHT;
        assert_eq!(palette(NamedColor::Background as usize, p), 0x15181f);
        assert_eq!(palette(NamedColor::Cursor as usize, p), 0xa3c3f6);
        assert_eq!(palette(4, p), 0x61afef);
        assert_eq!(palette(12, p), 0x7fbdf5);
        let dim = |color| foreground(color, Flags::DIM, p);
        assert_eq!(dim(Color::Named(NamedColor::Foreground)), (0x6f6f77, 1.));
        assert_eq!(dim(Color::Indexed(4)), (0x4e82a8, 1.));
        assert_eq!(dim(Color::Indexed(12)), (0x61afef, 1.));
    }
    #[test]
    fn osc7_fragmented_paths_and_controls() {
        let mut t = session();
        assert!(feed(&mut t, "\x1b]7;file://host/tmp/%E4%B8").0.is_none());
        assert_eq!(
            feed(&mut t, "%AD%20doc\x1b\\").0.as_deref(),
            Some("/tmp/中 doc")
        );
        assert!(feed(&mut t, "\x1b]7;file://host/x%0Ay\x07").0.is_none());
    }
    #[test]
    fn clipboard_write_only() {
        let mut t = session();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        t.writer = Some(tx);
        assert_eq!(
            feed(&mut t, "\x1b]52;c;SGVsbG8=\x07").1.as_deref(),
            Some("Hello")
        );
        assert_eq!(feed(&mut t, "\x1b]52;c;?\x07").1, None);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn extended_enter_and_mode_reset() {
        let mut t = session();
        let shift_enter = Keystroke::parse("shift-enter").unwrap();
        let enter = |t: &Terminal| t.key(&shift_enter).unwrap();
        assert_eq!(enter(&t), "\r");
        feed(&mut t, "\x1b[>4;2m");
        assert_eq!(enter(&t), "\x1b[13;2u");
        feed(&mut t, "\x1b[>4;0m\x1b[>1u");
        assert_eq!(enter(&t), "\x1b[13;2u");
        feed(&mut t, "\x1b[<u");
        assert_eq!(enter(&t), "\r");
        feed(&mut t, "\x1b[?1049h\x1b[?2004h\x1b[?1000h\x1b[>1u");
        assert!(t.alt());
        t.reset(&Prefs::default(), LIGHT);
        assert!(!t.alt() && !t.online);
        assert!(!t
            .term
            .mode()
            .intersects(TermMode::MOUSE_MODE | TermMode::BRACKETED_PASTE));
        assert_eq!(enter(&t), "\r");
    }
    #[test]
    fn wait_for_edited_remote_echo() {
        let mut t = session();
        feed(&mut t, "user@host:~$ ");
        t.input("pw");
        feed(&mut t, "p");
        t.input("d");
        t.input("\r");
        assert!(t.completed.is_none());
        feed(&mut t, "wd\r");
        assert!(t.completed.is_none());
        feed(&mut t, "\n/home\r\nuser@host:~$ ");
        assert_eq!(t.completed.take().as_deref(), Some("pwd"));
        assert_eq!(t.markers[0].row, 0);
        t.input("ls\r");
        feed(&mut t, "ls\r\n");
        assert_eq!(t.completed.as_deref(), Some("ls"));
        feed(&mut t, "\x1b[2J");
        assert!(t.markers.is_empty());
    }
    #[test]
    fn no_history_for_password_or_alternate_screen() {
        let mut t = session();
        feed(&mut t, "Password: ");
        t.input("do-not-log");
        t.input("\r");
        feed(&mut t, "\r\n\x1b[?1049happ> ");
        t.input("interactive");
        t.input("\r");
        feed(&mut t, "interactive\r\n\x1b[?1049l\r\n$ ");
        t.input("silent");
        t.input("\r");
        feed(&mut t, "\r\n");
        assert!(t.markers.is_empty() && t.completed.is_none());
    }
    #[test]
    fn scrollback_at_capacity_and_resize() {
        let mut t = session();
        feed(&mut t, &"test\r\n".repeat(5040));
        feed(&mut t, "$ ");
        t.input("whoami\r");
        feed(&mut t, "whoami\r\n");
        feed(&mut t, &"line\r\n".repeat(120));
        assert_eq!(t.term.history_size(), 5000);
        assert_eq!(t.row(t.markers[0].row), "$ whoami");
        t.resize_grid(GridSize(72, 24));
        t.update_layout(true);
        assert_eq!(t.row(t.markers[0].row), "$ whoami");
        t.jump_to(0);
        assert!(t.scrolled());
        feed(&mut t, &"line\r\n".repeat(5100));
        assert!(t.markers.is_empty());
    }
    #[test]
    fn bracketed_paste_or_explicit_approval() {
        let mut t = session();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        t.writer = Some(tx);
        assert!(!t.paste("first\r\nsecond"));
        assert_eq!(t.pasted.take().unwrap(), "first\nsecond");
        assert!(rx.try_recv().is_err());
        feed(&mut t, "\x1b[?2004h");
        assert!(t.paste("a\x03\x1b\nb"));
        assert!(matches!(rx.try_recv().unwrap(), Input::Bytes(b) if b==b"\x1b[200~a\nb\x1b[201~"));
    }
}
