//! Local predictions are always a view over confirmed PTY echo. Never put
//! ghost text in the grid or use unacknowledged keystrokes as a command.
use super::*;
use crate::prefs::{directory_key, Command};
use rusth_core::RemoteEntry;
use std::hash::{BuildHasher, RandomState};
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

mod catalog;
mod paths;
mod remote;
#[cfg(test)]
mod tests;

pub(crate) struct Sources<'a> {
    pub history: &'a [Command],
    pub cwd: &'a str,
    pub home: &'a str,
    pub cached: &'a dyn Fn(&str) -> Option<Arc<[RemoteEntry]>>,
}

const MAX_INPUT: usize = 2048;
const MAX_CANDIDATES: usize = 100;

// A keyed, transient checksum per prefix allows backspace and split echoes
// without keeping a second plaintext copy of potentially non-echoed input.
#[derive(Default)]
struct Echo {
    anchor: String,
    key: RandomState,
    checks: Vec<u64>,
    rebase: bool,
}

impl Echo {
    fn append(&mut self, text: &str) {
        for ch in text.chars() {
            let prev = self.checks.last().copied().unwrap_or_default();
            self.checks.push(self.key.hash_one((prev, ch)));
        }
    }

    fn matches(&self, text: &str) -> bool {
        !self.rebase
            && !self.checks.is_empty()
            && text.chars().count() == self.checks.len()
            && text
                .chars()
                .fold(0_u64, |prev, ch| self.key.hash_one((prev, ch)))
                == self.checks[self.checks.len() - 1]
    }
}

#[derive(Default)]
pub(crate) struct Prediction {
    remote: remote::Remote,
    enabled: bool,
    echo: Option<Echo>,
    prefix: String,
    candidates: Vec<Candidate>,
    // Keep the user's selection across consecutive word accepts, even if
    // several commands share the additional word.
    continuing: Option<String>,
    pub list: bool,
    pub selected: usize,
    dismissed: bool,
}

pub(crate) struct Candidate {
    pub command: String,
    pub label: &'static str,
}

fn offer(items: &mut Vec<Candidate>, prefix: &str, command: String, label: &'static str) {
    if items.len() < MAX_CANDIDATES
        && command.len() > prefix.len()
        && command.starts_with(prefix)
        && safe_text(&command)
        && !items.iter().any(|c| c.command == command)
    {
        items.push(Candidate { command, label });
    }
}

impl Prediction {
    pub fn enable(&mut self, enabled: bool) {
        if !enabled && self.enabled {
            // Discard candidates and caches immediately. The existing echo
            // can still be verified if re-enabled before the next edit.
            *self = Self {
                echo: self.echo.take(),
                ..Self::default()
            };
        }
        self.enabled = enabled;
    }
    pub fn hide(&mut self) {
        self.remote.pending = None;
        self.remote.manual = false;
        self.prefix.clear();
        self.candidates.clear();
        self.selected = 0;
    }
    pub fn refresh_directory(&mut self) {
        self.remote.forget_directory();
        if !self.remote.manual {
            self.prefix.clear();
        }
    }
    pub(super) fn clear_line(&mut self) {
        self.hide();
        self.dismissed = false;
        self.echo = None;
        self.continuing = None;
    }
    pub fn suffix(&self) -> Option<&str> {
        self.candidates
            .get(self.selected)?
            .command
            .strip_prefix(&self.prefix)
    }
    pub fn rows(&self) -> &[Candidate] {
        if self.list || self.remote.manual {
            &self.candidates
        } else {
            &[]
        }
    }
    pub fn visible_rows(&self) -> Range<usize> {
        const SHOW: usize = 7;
        let n = self.rows().len();
        let start = self
            .selected
            .saturating_sub(SHOW / 2)
            .min(n.saturating_sub(SHOW));
        start..start + n.min(SHOW)
    }
    pub fn panel_open(&self) -> bool {
        self.querying() || self.remote.manual || !self.rows().is_empty()
    }
    pub fn querying(&self) -> bool {
        self.remote.pending.is_some()
    }
    pub fn prefix(&self) -> &str {
        &self.prefix
    }
}

fn safe_text(text: &str) -> bool {
    text.len() <= MAX_INPUT
        && !text.chars().any(|ch| {
            ch.is_control()
                || matches!(ch, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' |
            '\u{2028}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
}

fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "api-key",
        "apikey",
        "authorization:",
        "bearer ",
        "private key",
        "sshpass ",
        "access_key",
        "access-key",
        "private_key",
        "private-key",
        "--passphrase",
        "--auth=",
    ]
    .iter()
    .any(|s| lower.contains(s))
        || lower
            .split_whitespace()
            .any(|word| word.contains("://") && word.contains('@'))
        || credential_option(text)
}

// Short options have command-specific meanings, e.g. SSH -p is a port,
// while mysql -p and docker login -p can contain passwords.
fn credential_option(text: &str) -> bool {
    let mut words = text.split_ascii_whitespace();
    let mut command = words.next();
    if command == Some("sudo") {
        command = words.next();
    }
    let Some(program) = command.and_then(|s| s.rsplit('/').next()) else {
        return false;
    };
    let flags: &[&str] = match program {
        "mysql" | "mariadb" | "mysqldump" | "mysqladmin" | "mongo" | "mongosh" => &["-p"],
        "docker" | "podman" if words.next() == Some("login") => &["-p"],
        "redis-cli" => &["-a"],
        "curl" => &["-u", "-U", "--user", "--proxy-user"],
        _ => return false,
    };
    words.any(|arg| flags.iter().any(|flag| arg.starts_with(flag)))
}

fn history_matches(prefix: &str, history: &[Command], cwd: &str) -> Vec<Candidate> {
    let cwd = directory_key(cwd);
    let now = chrono::Utc::now().timestamp_millis();
    let mut items = Vec::new();
    for (index, item) in history.iter().enumerate() {
        if item.command.len() <= prefix.len()
            || !item.command.starts_with(prefix)
            || !safe_text(&item.command)
            || sensitive(&item.command)
        {
            continue;
        }
        let recent = match now.saturating_sub(item.last_used) {
            0..=86_400_000 => 6,
            86_400_001..=604_800_000 => 3,
            _ => 0,
        };
        let score = (100_usize.saturating_sub(index) as u32)
            + recent
            + 18 * u32::from(item.favorite)
            + 10 * u32::from(cwd.is_some() && item.directory == cwd)
            + 5 * item.count.max(1).ilog2().min(5);
        items.push((score, item));
    }
    items.sort_by_key(|&(score, _)| std::cmp::Reverse(score));
    items
        .into_iter()
        .take(MAX_CANDIDATES)
        .map(|(_, item)| Candidate {
            command: item.command.clone(),
            label: if item.favorite { "置顶" } else { "历史" },
        })
        .collect()
}

fn next_word<'a>(prefix: &str, text: &'a str) -> &'a str {
    let mut quote = None;
    let mut escaped = false;
    let mut started = false;
    for (index, ch) in prefix
        .chars()
        .map(|c| (None, c))
        .chain(text.char_indices().map(|(i, c)| (Some(i), c)))
    {
        let separator = ch.is_whitespace() && !escaped && quote.is_none();
        if let Some(index) = index {
            if separator && started {
                return &text[..index];
            }
            started |= !separator;
        }
        if escaped {
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if quote == Some(ch) {
            quote = None;
        } else if quote.is_none() && matches!(ch, '"' | '\'') {
            quote = Some(ch);
        }
    }
    text
}

impl Terminal {
    fn at_shell(&self) -> bool {
        if !self.online
            || self.read_only
            || self.alt()
            || self.submitted.is_some()
            || self
                .term
                .mode()
                .intersects(TermMode::MOUSE_MODE | TermMode::KITTY_KEYBOARD_PROTOCOL)
            || !self.term.mode().contains(TermMode::SHOW_CURSOR)
        {
            return false;
        }
        match self.shell.ready {
            Some(marked) => marked,
            // A bare '>' also occurs in continuation prompts, REPLs and DB
            // clients. Require a shell-like prompt in unmarked sessions.
            None => {
                self.prompt.as_deref().is_some_and(shell_like)
                    || (self.prompt.is_none() && shell_like(&self.logical().1))
            }
        }
    }

    // Unlike copying a selection, keep every space before the cursor. Refuse
    // inline completion over a real suffix, a right prompt or another predictor.
    fn line_to_caret(&self) -> Option<String> {
        let grid = self.term.grid();
        let p = grid.cursor.point;
        let last = self.term.last_column();
        if grid.cursor.input_needs_wrap
            || grid[p.line][last].flags.contains(Flags::WRAPLINE)
            || (p.column.0..=last.0).any(|col| {
                let cell = &grid[p.line][Column(col)];
                cell.c != ' '
                    || cell.zerowidth().is_some()
                    || cell
                        .flags
                        .intersects(Flags::WIDE_CHAR_SPACER | Flags::INVERSE)
            })
        {
            return None;
        }
        let mut first = p.line.0;
        while first > grid.topmost_line().0
            && grid[Line(first - 1)][last].flags.contains(Flags::WRAPLINE)
        {
            first -= 1;
            if (p.line.0 - first) as usize * grid.columns() > MAX_INPUT * 2 {
                return None;
            }
        }
        let mut line = String::new();
        for row in first..=p.line.0 {
            let end = if row == p.line.0 {
                p.column.0
            } else {
                grid.columns()
            };
            for col in 0..end {
                let cell = &grid[Line(row)][Column(col)];
                if cell.flags.contains(Flags::HIDDEN) {
                    return None;
                }
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                line.push(cell.c);
                if let Some(combining) = cell.zerowidth() {
                    line.extend(combining);
                }
            }
        }
        Some(line)
    }

    pub(super) fn track_edit(&mut self, text: &str) {
        if !self.prediction.enabled {
            self.prediction.echo = None;
            return;
        }
        self.prediction.hide();
        self.prediction.continuing = None;
        self.prediction.dismissed = false;
        if text.contains(['\r', '\n', '\x03', '\x15']) || !self.at_shell() {
            self.prediction.clear_line();
            return;
        }
        if self.prompt.is_none() {
            self.prediction.echo = self.line_to_caret().map(|anchor| Echo {
                anchor,
                ..Default::default()
            });
        }
        let Some(mut echo) = self.prediction.echo.take() else {
            return;
        };
        if !safe_text(text) && text != "\x7f" {
            // Let the shell own navigation, paste, history and Tab. Rebase
            // only on the next printable edit to a visibly complete line.
            echo.rebase = true;
        } else {
            if echo.rebase {
                let Some(line) = self.line_to_caret() else {
                    self.prediction.echo = Some(echo);
                    return;
                };
                let Some(shown) = line.strip_prefix(&echo.anchor).filter(|s| safe_text(s)) else {
                    return;
                };
                echo.checks.clear();
                echo.append(shown);
                echo.rebase = false;
            }
            if text == "\x7f" {
                echo.checks.pop();
            } else if echo.checks.len() + text.len() <= MAX_INPUT {
                echo.append(text);
            } else {
                return;
            }
        }
        self.prediction.echo = Some(echo);
    }

    fn confirmed_prefix(&self) -> Option<String> {
        let edit = self.prediction.echo.as_ref()?;
        if !self.prediction.enabled
            || edit.rebase
            || self.prompt.is_none()
            || !self.at_shell()
            || self.dragging
            || self.term.selection.is_some()
            || self.scrolled()
            || !self.composition.is_empty()
            || self.pasted.is_some()
        {
            return None;
        }
        let line = self.line_to_caret()?;
        let prefix = line.strip_prefix(&edit.anchor)?;
        (!prefix.is_empty()
            && !prefix.starts_with(char::is_whitespace)
            && safe_text(prefix)
            && edit.matches(prefix)
            && !sensitive(prefix))
        .then(|| prefix.to_owned())
    }

    pub fn update_prediction(&mut self, sources: Sources<'_>, focused: bool) {
        let Some(prefix) = (focused && !self.prediction.dismissed)
            .then(|| self.confirmed_prefix())
            .flatten()
        else {
            self.prediction.hide();
            return;
        };
        if self.prediction.prefix != prefix {
            self.prediction.selected = 0;
            let mut items = Vec::new();
            if !self.prediction.remote.manual {
                items = history_matches(&prefix, sources.history, sources.cwd);
            }
            self.prediction
                .remote
                .suggest(&prefix, sources.cwd, &mut items);
            paths::suggest(
                &prefix,
                &sources,
                self.prediction.remote.directory(),
                &mut items,
            );
            if !self.prediction.remote.manual {
                catalog::suggest(&prefix, &mut items);
            }
            if let Some(command) = self.prediction.continuing.take() {
                if let Some(index) = items.iter().position(|item| item.command == command) {
                    self.prediction.selected = index;
                }
            }
            self.prediction.candidates = items;
            self.prediction.prefix = prefix;
        }
    }

    pub fn prediction_key(&mut self, k: &Keystroke) -> bool {
        let m = k.modifiers;
        if m.alt || m.shift || m.platform || !self.prediction.enabled {
            return false;
        }
        if k.key == "f2"
            && !m.control
            && self.at_shell()
            && !self.scrolled()
            && self.composition.is_empty()
            && self.term.selection.is_none()
            && (self.ready() || self.prediction.echo.is_some())
        {
            self.prediction.list = !self.prediction.panel_open() && !self.prediction.list;
            if self.prediction.remote.manual || self.prediction.querying() {
                self.prediction.prefix.clear();
            }
            self.prediction.remote.pending = None;
            self.prediction.remote.manual = false;
            self.prediction.dismissed = false;
            return true;
        }
        if k.key == "escape"
            && !m.control
            && (self.prediction.querying() || self.prediction.remote.manual)
        {
            self.prediction.hide();
            self.prediction.dismissed = true;
            return true;
        }
        let Some(suffix) = self.prediction.suffix() else {
            return false;
        };
        if self.confirmed_prefix().as_ref() != Some(&self.prediction.prefix) {
            return false;
        }
        match k.key.as_str() {
            "up" | "down" if !self.prediction.rows().is_empty() && !m.control => {
                let n = self.prediction.candidates.len();
                let delta = if k.key == "up" { n - 1 } else { 1 };
                self.prediction.selected = (self.prediction.selected + delta) % n;
            }
            "escape" if !m.control => {
                self.prediction.hide();
                self.prediction.dismissed = true;
            }
            "right" => {
                let insert = if m.control {
                    next_word(&self.prediction.prefix, suffix)
                } else {
                    suffix
                }
                .to_owned();
                let keep = (insert.len() < suffix.len())
                    .then(|| format!("{}{suffix}", self.prediction.prefix));
                self.input(&insert);
                self.prediction.continuing = keep;
            }
            _ => return false,
        }
        true
    }

    pub fn click_prediction(&mut self, index: usize, displayed: &str) {
        if !self
            .prediction
            .rows()
            .get(index)
            .is_some_and(|c| c.command == displayed)
            || self.confirmed_prefix().as_ref() != Some(&self.prediction.prefix)
        {
            return;
        }
        if let Some(rest) = displayed.strip_prefix(self.prediction.prefix()) {
            self.input(rest);
        }
    }

    pub fn scroll_predictions(&mut self, event: &ScrollEvent) {
        let count = self.prediction.rows().len();
        if count == 0 {
            return;
        }
        let lines = self.wheel_lines(event);
        self.prediction.selected = self
            .prediction
            .selected
            .saturating_add_signed(-(lines as isize))
            .min(count - 1);
    }

    pub fn cursor_offset(&self) -> (f32, f32) {
        let cursor = self.term.grid().cursor.point;
        (
            cursor.column.0 as f32 * self.cw,
            self.layout.row_y(cursor.line.0),
        )
    }

    pub(super) fn paint_prediction(
        &self,
        p: &Prefs,
        colors: Palette,
        face: &Font,
        w: &mut Window,
        cx: &mut App,
    ) {
        if !self.prediction.rows().is_empty() {
            return;
        }
        let Some(suffix) = self.prediction.suffix() else {
            return;
        };
        let room = self.term.columns() - self.term.grid().cursor.point.column.0;
        let mut column = 0;
        let clipped = suffix.width() > room;
        let limit = room - usize::from(clipped);
        if p.cursor == 0 {
            if let Some(width) = suffix
                .graphemes(true)
                .next()
                .map(UnicodeWidthStr::width)
                .filter(|&n| n > 1 && n <= limit)
            {
                // The first glyph can occupy two cells. Inverting only its
                // left half makes the right half disappear into the canvas.
                let mut block = self.caret;
                block.size.width = px(self.cw * width as f32);
                w.paint_quad(fill(block, rgb(colors.accent)));
            }
        }
        let mut draw = |text: &str, x: usize| {
            let block = p.cursor == 0 && x == 0;
            GlyphRun {
                text: text.into(),
                color: Hsla::from(rgb(if block { colors.term } else { colors.fg }))
                    .opacity(if block { 0.90 } else { 0.52 }),
                at: self.caret.origin + point(px(x as f32 * self.cw), px(0.)),
                style: Flags::empty(),
                end: 0,
            }
            .paint(face, (p.font as f32, self.lh), w, cx);
        };
        if suffix.is_ascii() {
            if limit > 0 {
                let first = usize::from(p.cursor == 0);
                if first == 1 {
                    draw(&suffix[..1], 0);
                }
                if limit > first && suffix.len() > first {
                    draw(&suffix[first..suffix.len().min(limit)], first);
                }
            }
            if clipped {
                draw("…", limit);
            }
            return;
        }
        for cluster in suffix.graphemes(true) {
            let width = cluster.width();
            if column + width > limit {
                break;
            }
            if cluster != " " && width > 0 {
                draw(cluster, column);
            }
            column += width;
        }
        if clipped {
            draw("…", column);
        }
    }
}

fn shell_like(prompt: &str) -> bool {
    let prompt = prompt.trim_end();
    prompt.ends_with(['$', '#', '❯', '➜', 'λ'])
        || (prompt.ends_with('%')
            && !prompt
                .trim_end_matches('%')
                .ends_with(|c: char| c.is_ascii_digit()))
}
