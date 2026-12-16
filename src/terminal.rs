use crate::{prefs::Prefs, service::Input, ui::Palette};
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as CellPos, Side},
    selection::{Selection, SelectionType},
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
    clear: bool,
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
            b"133" | b"633" => match p[1] {
                b"B" => self.ready = Some(true),
                b"A" | b"C" | b"D" => self.ready = Some(false),
                _ => (),
            },
            _ => (),
        }
    }
    fn csi_dispatch(&mut self, p: &vte::Params, inter: &[u8], _: bool, c: char) {
        let mut it = p.iter().map(|x| x[0]);
        match (inter, c, it.next()) {
            (b">", 'm', Some(4)) => self.modifiers = it.next().unwrap_or(0) != 0,
            (b"", 'J', Some(2 | 3)) => self.clear = true,
            _ => (),
        }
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
pub struct Marker {
    pub command: String,
    pub row: i32,
    anchor: String,
}
pub struct Terminal {
    term: Term<Listener>,
    listener: Listener,
    parser: Processor,
    scanner: vte::Parser,
    shell: Shell,
    pub writer: Option<UnboundedSender<Input>>,
    pub read_only: bool,
    pub markers: Vec<Marker>,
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
            writer: None,
            read_only: false,
            markers: vec![],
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
        if text.ends_with('\r') && !self.alt() {
            self.submitted = Some(self.logical().1);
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
        let _ = p;
        (self.shell.cwd.take(), clip)
    }
    fn advance(&mut self, bytes: &[u8]) {
        let alt = self.alt();
        let before = self.term.history_size() as i32;
        // Reserve a bounded extra batch so we can measure how many rows moved
        // even when scrollback was already full. No scanning 5,000 rows per LF.
        if !alt && !self.markers.is_empty() {
            let limit = 10_000 + self.term.screen_lines();
            self.term.grid_mut().update_history(limit);
        }
        self.scanner.advance(&mut self.shell, bytes);
        self.parser.advance(&mut self.term, bytes);
        if self.alt() || self.shell.clear {
            self.prompt = None;
            self.submitted = None;
        }
        if !self.alt() {
            let delta = self.term.history_size() as i32 - before;
            self.term.grid_mut().update_history(5000);
            if !alt && self.shell.clear {
                self.markers.clear();
                self.jump = None;
                self.hover = None;
            } else if !alt && delta != 0 {
                let top = self.term.topmost_line().0;
                self.markers.retain_mut(|m| {
                    m.row -= delta;
                    m.row >= top
                });
            }
        }
        self.shell.clear = false;
    }
    fn finish_command(&mut self) {
        let Some(prompt) = self.submitted.take() else {
            return;
        };
        if self.alt() {
            return;
        }
        let (row, anchor) = self.logical();
        let Some(command) = anchor
            .strip_prefix(&prompt)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let command = command.to_owned();
        self.completed = Some(command.clone());
        self.markers.push(Marker {
            row,
            anchor,
            command,
        });
        if self.markers.len() > 500 {
            self.markers.remove(0);
        }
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
    fn reanchor(&mut self) {
        if self.markers.is_empty() || self.alt() {
            return;
        }
        let mut row = self.term.bottommost_line().0;
        let mut found = Vec::new();
        for mut mark in std::mem::take(&mut self.markers).into_iter().rev() {
            let mut i = row;
            while i >= self.term.topmost_line().0 {
                let line = self.row(i);
                if !line.is_empty()
                    && (line == mark.anchor
                        || mark.anchor.starts_with(&line)
                        || line.starts_with(&mark.anchor))
                {
                    mark.row = i;
                    found.push(mark);
                    row = i - 1;
                    break;
                }
                i -= 1
            }
        }
        found.reverse();
        self.markers = found;
    }
    pub fn ready(&self) -> bool {
        if self.alt() || !self.online || self.prompt.is_some() || self.submitted.is_some() {
            return false;
        }
        let (_, line) = self.logical();
        self.shell.ready.unwrap_or_else(|| {
            line.trim_end()
                .ends_with(['$', '#', '%', '>', '❯', '➜', 'λ'])
        })
    }
    pub fn input(&mut self, text: &str) {
        if !self.online || self.read_only {
            return;
        }
        if !self.alt() {
            if matches!(text, "\x03" | "\x15") {
                self.prompt = None;
                self.submitted = None;
            } else {
                if self.ready() {
                    self.prompt = Some(self.logical().1);
                }
                if text.ends_with('\r') && !text.starts_with('\x1b') {
                    self.submitted = self.prompt.take();
                    self.shell.ready = None;
                }
            }
        }
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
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
    pub fn scroll(&mut self, n: i32) {
        self.term.scroll_display(Scroll::Delta(n))
    }
    pub fn jump_to(&mut self, i: usize) {
        if let Some(mark) = self.markers.get(i) {
            let delta = -mark.row - self.term.grid().display_offset() as i32;
            self.scroll(delta);
            self.jump = Some((i, Instant::now()))
        }
    }
    pub fn scroll_info(&self) -> (f32, f32) {
        let history = self.term.history_size();
        let max = f32::from(self.rect.size.height);
        let h = (max * self.term.screen_lines() as f32 / self.term.total_lines() as f32)
            .max(22.)
            .min(max);
        (
            (max - h) * (1. - self.term.grid().display_offset() as f32 / history.max(1) as f32),
            h,
        )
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
        self.scroll(
            ((1. - ratio) * self.term.history_size() as f32).round() as i32
                - self.term.grid().display_offset() as i32,
        )
    }
    pub fn scrollable(&self) -> bool {
        self.term.history_size() > 0 && !self.alt()
    }
    pub fn scrolled(&self) -> bool {
        self.term.grid().display_offset() > 0
    }
    fn pos(&self, at: Point<Pixels>) -> (CellPos, Side) {
        let x = f32::from(at.x - self.rect.left()) / self.cw;
        let y = f32::from(at.y - self.rect.top()) / self.lh;
        let pt = CellPos::new(
            Line(
                (y as usize).min(self.term.screen_lines() - 1) as i32
                    - self.term.grid().display_offset() as i32,
            ),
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
            self.term.resize(GridSize(cols, rows));
            if !self.alt() {
                self.reanchor()
            }
            self.resized()
        }
        let content = self.term.renderable_content();
        let cursor = content.cursor.point;
        let offset = content.display_offset as i32;
        let origin = |c: CellPos| {
            point(
                rect.left() + px(c.column.0 as f32 * self.cw),
                rect.top() + px((c.line.0 + offset) as f32 * self.lh),
            )
        };
        self.caret = Bounds::new(origin(cursor), size(px(self.cw), px(self.lh)));
        if !self.alt() {
            for (i, m) in self.markers.iter().enumerate() {
                let row = m.row + offset;
                if row < 0 || row >= rows as i32 {
                    continue;
                }
                let pos = point(rect.left(), rect.top() + px(row as f32 * self.lh));
                if let Some((_, started)) = self.jump.filter(|(n, _)| *n == i) {
                    let elapsed = started.elapsed().as_secs_f32();
                    let fade = if cx.reduce_motion() {
                        1.
                    } else {
                        ((1.4 - elapsed) / 0.40).clamp(0., 1.)
                    };
                    if elapsed < 1.4 {
                        w.paint_quad(fill(
                            Bounds::new(pos, size(rect.size.width, px(self.lh))),
                            Hsla::from(rgb(colors.accent)).opacity(0.18 * fade),
                        ));
                        if fade < 1. && w.is_visible() {
                            w.request_animation_frame();
                        }
                    }
                }
                if p.divider != 0 {
                    let line = Bounds::new(pos, size(rect.size.width, px(1.)));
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
        }
        // Shape adjacent ASCII together. Wide, combining and fallback glyphs
        // stay pinned to the exact column reported by the terminal grid.
        let mut batch: Option<GlyphRun> = None;
        let dimensions = (fs, self.lh);
        for cell in content.display_iter {
            let c = cell.cell;
            let flags = c.flags;
            let focused_cursor = focused
                && self.online
                && cell.point == cursor
                && content.mode.contains(TermMode::SHOW_CURSOR);
            let selected = content.selection.is_some_and(|s| s.contains(cell.point));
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
            let width = px(self.cw
                * if flags.contains(Flags::WIDE_CHAR) {
                    2.
                } else {
                    1.
                });
            let cell_bounds = Bounds::new(pos, size(width, px(self.lh)));
            if bg != colors.term {
                w.paint_quad(fill(cell_bounds, rgb(bg)))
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
                w.paint_quad(fill(b, rgb(colors.accent)))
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
            if flags.intersects(
                Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER,
            ) || c.c == ' '
            {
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
        }
    }
}
fn terminal_font(w: &Window) -> &'static str {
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
        self.writer = None;
        self.online = false;
        self.shell = Shell::default();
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
    use crate::ui::theme::{DARK, GRUVBOX_DARK, LIGHT};
    fn session() -> Terminal {
        let mut t = Terminal::new();
        t.online = true;
        t
    }
    fn feed(t: &mut Terminal, s: &str) -> (Option<String>, Option<String>) {
        t.write(s.as_bytes(), &Prefs::default(), DARK)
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
        t.term.resize(GridSize(72, 24));
        t.reanchor();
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
