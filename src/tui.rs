//! Ratatui-based TUI for the directory selector and dialogs.
//!
//! A custom ratatui `Backend` serializes the `Buffer` to the terminal's stderr
//! using the ANSI framing that the spec suite expects. Interactive input uses
//! crossterm raw mode; `--and-keys` / `--and-type` inject synthetic keys.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::buffer::{Buffer, Cell};
use ratatui::backend::WindowSize;
use ratatui::layout::{Position, Size};
use ratatui::Terminal;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthChar;

use crate::dirs::{format_relative_time, has_date_prefix, rank_tries, strip_date_prefix, Trial};

static COLORS_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_colors_enabled(enabled: bool) {
    COLORS_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn colors_enabled() -> bool {
    COLORS_ENABLED.load(Ordering::Relaxed)
}

// --- Styling primitives (match lib/tui.rb) ---

pub const RESET: &str = "\x1b[0m";
pub const RESET_FG: &str = "\x1b[39m";
pub const RESET_INTENSITY: &str = "\x1b[22m";
pub const BOLD: &str = "\x1b[1m";
pub const HIGHLIGHT: &str = "\x1b[1;33m";
pub const ACCENT: &str = "\x1b[1;38;5;214m";
pub const MUTED: &str = "\x1b[38;5;245m";
pub const INPUT_CURSOR_ON: &str = "\x1b[7m";
pub const INPUT_CURSOR_OFF: &str = "\x1b[27m";
pub const SELECTED_BG: &str = "\x1b[48;5;238m";
pub const SELECTED_FG: &str = "\x1b[38;5;255m";
pub const DANGER_BG: &str = "\x1b[48;5;52m";

pub fn bold(s: &str) -> String {
    if !colors_enabled() || s.is_empty() { return s.to_string(); }
    format!("{}{}{}", BOLD, s, RESET_INTENSITY)
}

pub fn dim(s: &str) -> String {
    if !colors_enabled() || s.is_empty() { return s.to_string(); }
    format!("{}{}{}", MUTED, s, RESET_FG)
}

pub fn highlight(s: &str) -> String {
    if !colors_enabled() || s.is_empty() { return s.to_string(); }
    format!("{}{}{}{}", HIGHLIGHT, s, RESET_FG, RESET_INTENSITY)
}

pub fn accent(s: &str) -> String {
    if !colors_enabled() || s.is_empty() { return s.to_string(); }
    format!("{}{}{}{}", ACCENT, s, RESET_FG, RESET_INTENSITY)
}

pub fn selected_fg() -> &'static str {
    if colors_enabled() { SELECTED_FG } else { "" }
}

// --- Width calculation ---

pub fn char_width(c: char) -> usize {
    let code = c as u32;
    if (0xFE00..=0xFE0F).contains(&code) { return 0; }
    if (0x1F300..=0x1FAFF).contains(&code) { return 2; }
    UnicodeWidthChar::width(c).unwrap_or(0)
}

pub fn visible_width(text: &str) -> usize {
    let mut w = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Skip CSI/OSC escape sequence
            if let Some(&next) = chars.peek() {
                if next == '[' {
                    chars.next();
                    while let Some(cc) = chars.next() {
                        if ('@'..='~').contains(&cc) { break; }
                    }
                } else if next == ']' {
                    chars.next();
                    while let Some(cc) = chars.next() {
                        if cc == '\x07' { break; }
                    }
                }
            }
            continue;
        }
        w += char_width(c);
    }
    w
}

pub fn truncate(text: &str, max_width: usize, overflow: &str) -> String {
    if visible_width(text) <= max_width { return text.to_string(); }
    let ov_w = visible_width(overflow);
    let target = max_width.saturating_sub(ov_w);
    let mut out = String::new();
    let mut width = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            if let Some(&next) = chars.peek() {
                if next == '[' {
                    out.push(chars.next().unwrap());
                    while let Some(cc) = chars.next() {
                        out.push(cc);
                        if ('@'..='~').contains(&cc) { break; }
                    }
                }
            }
            continue;
        }
        let cw = char_width(c);
        if width + cw > target { break; }
        out.push(c);
        width += cw;
    }
    format!("{}{}", out.trim_end(), overflow)
}

pub fn truncate_from_start(text: &str, max_width: usize) -> String {
    let vis = visible_width(text);
    if vis <= max_width { return text.to_string(); }
    let to_skip = vis - max_width;
    let mut out = String::new();
    let mut skipped = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            if let Some(&next) = chars.peek() {
                if next == '[' {
                    out.push(chars.next().unwrap());
                    while let Some(cc) = chars.next() {
                        out.push(cc);
                        if ('@'..='~').contains(&cc) { break; }
                    }
                }
            }
            continue;
        }
        let cw = char_width(c);
        if skipped < to_skip {
            skipped += cw;
        } else {
            out.push(c);
        }
    }
    out
}

// --- Ratatui style state parsed from styled strings ---

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
struct Sgr {
    fg: Option<u8>,      // 256-color index
    yellow: bool,        // SGR 33
    bg: Option<u8>,
    bold: bool,
    dim: bool,
    reverse: bool,
}

impl Sgr {
    fn from_ratatui(style: Style) -> Self {
        let fg = match style.fg {
            Some(Color::Indexed(n)) => Some(n),
            _ => None,
        };
        let bg = match style.bg {
            Some(Color::Indexed(n)) => Some(n),
            _ => None,
        };
        let yellow = style.fg == Some(Color::Yellow);
        Sgr {
            fg, yellow, bg,
            bold: style.add_modifier.contains(Modifier::BOLD),
            dim: style.add_modifier.contains(Modifier::DIM),
            reverse: style.add_modifier.contains(Modifier::REVERSED),
        }
    }

    fn to_ratatui(&self) -> Style {
        let mut s = Style::default();
        if let Some(n) = self.fg { s = s.fg(Color::Indexed(n)); }
        if self.yellow { s = s.fg(Color::Yellow); }
        if let Some(n) = self.bg { s = s.bg(Color::Indexed(n)); }
        let mut m = Modifier::empty();
        if self.bold { m |= Modifier::BOLD; }
        if self.dim { m |= Modifier::DIM; }
        if self.reverse { m |= Modifier::REVERSED; }
        s.add_modifier(m)
    }

}


fn apply_sgr(state: &mut Sgr, params: &str) {
    let parts: Vec<&str> = params.split(';').collect();
    let mut i = 0;
    while i < parts.len() {
        match parts[i] {
            "" | "0" => *state = Sgr::default(),
            "1" => state.bold = true,
            "2" => state.dim = true,
            "7" => state.reverse = true,
            "22" => { state.bold = false; state.dim = false; }
            "27" => state.reverse = false,
            "33" => { state.yellow = true; state.fg = None; }
            "39" => { state.fg = None; state.yellow = false; }
            "49" => state.bg = None,
            "38" if i + 2 < parts.len() && parts[i + 1] == "5" => {
                state.fg = parts[i + 2].parse().ok();
                state.yellow = false;
                i += 2;
            }
            "48" if i + 2 < parts.len() && parts[i + 1] == "5" => {
                state.bg = parts[i + 2].parse().ok();
                i += 2;
            }
            _ => {}
        }
        i += 1;
    }
}

struct Segment {
    text: String,
    sgr: Sgr,
}

fn parse_styled_segments(s: &str) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut cur = String::new();
    let mut state = Sgr::default();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            let mut params = String::new();
            while let Some(cc) = chars.next() {
                if ('@'..='~').contains(&cc) {
                    if cc == 'm' {
                        if !cur.is_empty() {
                            out.push(Segment { text: std::mem::take(&mut cur), sgr: state });
                        }
                        apply_sgr(&mut state, &params);
                    }
                    break;
                }
                params.push(cc);
            }
            continue;
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(Segment { text: cur, sgr: state });
    }
    out
}

/// Serialize a ratatui Buffer directly to stderr with the frame layout used by
/// the spec suite.
pub struct TryBackend {
    pub width: usize,
    pub height: usize,
    pub cursor: Option<(u16, u16)>,
    out: io::Stderr,
}


fn push_sgr_diff(out: &mut String, from: Sgr, to: Sgr) {
    let mut resets: Vec<String> = Vec::new();
    let mut sets: Vec<String> = Vec::new();
    if to.fg != from.fg || to.yellow != from.yellow {
        if to.yellow {
            sets.push("33".into());
        } else if let Some(f) = to.fg {
            sets.push(format!("38;5;{}", f));
        } else {
            resets.push("39".into());
        }
    }
    if to.bold != from.bold || to.dim != from.dim {
        if !to.bold && !to.dim {
            resets.push("22".into());
        } else if to.bold {
            sets.insert(0, "1".into());
        } else {
            sets.push("2".into());
        }
    }
    if to.reverse != from.reverse {
        if to.reverse { sets.push("7".into()); } else { resets.push("27".into()); }
    }
    if to.bg != from.bg {
        if let Some(b) = to.bg {
            sets.push(format!("48;5;{}", b));
        } else {
            resets.push("49".into());
        }
    }
    for code in resets {
        out.push_str("\x1b[");
        out.push_str(&code);
        out.push('m');
    }
    if !sets.is_empty() {
        out.push_str("\x1b[");
        out.push_str(&sets.join(";"));
        out.push('m');
    }
}

impl TryBackend {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, cursor: None, out: io::stderr() }
    }

    pub fn render_buffer(&mut self, buf: &Buffer) -> io::Result<()> {
        let mut frame = String::from("\x1b[H");
        let w = self.width.min(buf.area.width as usize);
        let h = self.height.min(buf.area.height as usize);
        for row in 0..h {
            frame.push_str("\r\x1b[K");
            let mut active = Sgr::default();
            for col in 0..w {
                let cell: &Cell = &buf[(col as u16, row as u16)];
                let style = Sgr::from_ratatui(cell.style());
                if style != active {
                    push_sgr_diff(&mut frame, active, style);
                    active = style;
                }
                let sym = cell.symbol();
                if sym.is_empty() {
                    frame.push(' ');
                } else {
                    frame.push_str(sym);
                }
            }
            frame.push_str(RESET);
            if row + 1 < h { frame.push('\n'); }
        }
        if let Some((r, c)) = self.cursor {
            frame.push_str(&format!("\x1b[{};{}H", r, c));
            frame.push_str("\x1b[?25h");
        } else {
            frame.push_str("\x1b[?25l");
        }
        frame.push_str(RESET);
        self.out.write_all(frame.as_bytes())?;
        self.out.flush()
    }
}

impl Backend for TryBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where I: Iterator<Item = (u16, u16, &'a Cell)> {
        let mut buf = Buffer::empty(ratatui::layout::Rect::new(0, 0, self.width as u16, self.height as u16));
        for (x, y, cell) in content {
            if x < self.width as u16 && y < self.height as u16 {
                buf[(x, y)] = cell.clone();
            }
        }
        self.render_buffer(&buf)
    }
    fn hide_cursor(&mut self) -> io::Result<()> { self.out.write_all(b"\x1b[?25l") }
    fn show_cursor(&mut self) -> io::Result<()> { self.out.write_all(b"\x1b[?25h") }
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(Position { x: 0, y: 0 })
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, p: P) -> io::Result<()> {
        let p = p.into();
        self.cursor = Some((p.y + 1, p.x + 1));
        Ok(())
    }
    fn clear(&mut self) -> io::Result<()> { Ok(()) }
    fn clear_region(&mut self, _: ratatui::backend::ClearType) -> io::Result<()> { Ok(()) }
    fn size(&self) -> io::Result<Size> {
        Ok(Size::new(self.width as u16, self.height as u16))
    }
    fn window_size(&mut self) -> io::Result<WindowSize> {
        Ok(WindowSize {
            columns_rows: Size::new(self.width as u16, self.height as u16),
            pixels: Size::new(0, 0),
        })
    }
    fn flush(&mut self) -> io::Result<()> { self.out.flush() }
}

// --- Line assembly onto a ratatui Buffer ---

fn put_styled(buf: &mut Buffer, x: usize, y: usize, text: &str, max_width: usize) -> usize {
    let mut col = x;
    for seg in parse_styled_segments(text) {
        let mut style = seg.sgr.to_ratatui();
        let bg = buf[(col as u16, y as u16)].style().bg;
        if style.bg.is_none() { style.bg = bg; }
        for ch in seg.text.chars() {
            let cw = char_width(ch);
            if cw == 0 {
                if col > x {
                    let prev = col - 1;
                    let mut sym = buf[(prev as u16, y as u16)].symbol().to_string();
                    sym.push(ch);
                    buf[(prev as u16, y as u16)].set_symbol(&sym);
                }
                continue;
            }
            if col + cw > x + max_width || col + cw > buf.area.width as usize { break; }
            buf[(col as u16, y as u16)].set_symbol(&ch.to_string()).set_style(style);
            if cw > 1 {
                for k in 1..cw {
                    if col + k < buf.area.width as usize {
                        buf[((col + k) as u16, y as u16)].set_symbol("").set_style(style);
                    }
                }
            }
            col += cw;
        }
    }
    col
}

struct Line {
    left: String,
    center: String,
    right: String,
    background: Option<&'static str>,
}

impl Line {
    fn new() -> Self {
        Self { left: String::new(), center: String::new(), right: String::new(), background: None }
    }
    fn with_background(mut self, bg: &'static str) -> Self { self.background = Some(bg); self }

    fn render(&self, buf: &mut Buffer, y: usize, width: usize) {
        let max_content = width.saturating_sub(1);
        let content_width = width.max(1);
        let mut left = self.left.clone();
        if visible_width(&left) > content_width {
            left = truncate(&left, max_content, "…");
        }
        let left_w = visible_width(&left);
        let mut center = self.center.clone();
        if !center.is_empty() {
            let max_center = max_content.saturating_sub(left_w).saturating_sub(4);
            if max_center > 0 {
                center = truncate(&center, max_center, "…");
            } else {
                center.clear();
            }
        }
        let center_w = visible_width(&center);
        let used = left_w + center_w + if center_w > 0 { 2 } else { 0 };
        let avail_right = max_content.saturating_sub(used).saturating_sub(1);
        let mut right = self.right.clone();
        if !right.is_empty() {
            if avail_right == 0 {
                right.clear();
            } else if visible_width(&right) > avail_right {
                right = truncate_from_start(&right, avail_right);
            }
        }
        let right_w = visible_width(&right);

        let mut col = 0usize;
        if let Some(bg) = self.background {
            if colors_enabled() && bg.contains('5') {
                let idx: u8 = bg.trim_end_matches('m').split(';').last().and_then(|s| s.parse().ok()).unwrap_or(0);
                let mut bg_style = Style::default().bg(Color::Indexed(idx));
                if bg == SELECTED_BG { bg_style = bg_style.fg(Color::Indexed(255)); }
                for c in 0..max_content {
                    buf[(c as u16, y as u16)]
                        .set_symbol(" ")
                        .set_style(bg_style);
                }
            }
        }
        col = put_styled(buf, col, y, &left, max_content);
        let center_col = if center_w == 0 { 0 } else { (max_content.saturating_sub(center_w) / 2).max(left_w + 1) };
        if !center.is_empty() {
            for c in col..center_col {
                if c < max_content { buf[(c as u16, y as u16)].set_symbol(" "); }
            }
            col = put_styled(buf, center_col, y, &center, max_content);
        }
        let right_col = if right.is_empty() { max_content } else { max_content.saturating_sub(right_w) };
        for c in col..right_col {
            if c < max_content { buf[(c as u16, y as u16)].set_symbol(" "); }
        }
        if !right.is_empty() {
            put_styled(buf, right_col, y, &right, max_content);
        }
    }
}

struct Frame {
    header: Vec<Line>,
    body: Vec<Line>,
    footer: Vec<Line>,
    cursor_prefix: Option<usize>,
    cursor_line: Option<usize>,
}

impl Frame {
    fn new() -> Self { Self { header: vec![], body: vec![], footer: vec![], cursor_prefix: None, cursor_line: None } }

    fn build_buffer(&self, width: usize, height: usize) -> (Buffer, Option<(u16, u16)>) {
        let mut buf = Buffer::empty(ratatui::layout::Rect::new(0, 0, width as u16, height as u16));
        let mut row = 0usize;
        for line in &self.header {
            if row >= height { break; }
            line.render(&mut buf, row, width);
            row += 1;
        }
        let footer_lines = self.footer.len();
        let body_space = height.saturating_sub(row).saturating_sub(footer_lines);
        for (i, line) in self.body.iter().enumerate() {
            if i >= body_space || row >= height { break; }
            line.render(&mut buf, row, width);
            row += 1;
        }
        let gap = body_space.saturating_sub(self.body.len());
        for _ in 0..gap {
            if row >= height { break; }
            for c in 0..width.saturating_sub(1) {
                buf[(c as u16, row as u16)].set_symbol(" ");
            }
            row += 1;
        }
        for line in &self.footer {
            if row >= height { break; }
            line.render(&mut buf, row, width);
            row += 1;
        }
        let cursor = match (self.cursor_line, self.cursor_prefix) {
            (Some(r), Some(c)) => Some(((r + 1) as u16, (c + 1) as u16)),
            _ => None,
        };
        (buf, cursor)
    }
}

enum Presenter {
    /// Spec-exact ANSI serializer (used for `--and-exit` / `--and-keys` / non-TTY).
    Spec(TryBackend),
    /// Standard ratatui terminal on the crossterm backend (interactive TTY).
    Interactive(Terminal<CrosstermBackend<io::Stderr>>),
}

impl Presenter {
    fn new(interactive: bool, width: usize, height: usize) -> Self {
        if interactive {
            let backend = CrosstermBackend::new(io::stderr());
            Self::Interactive(Terminal::new(backend).expect("could not create terminal"))
        } else {
            Self::Spec(TryBackend::new(width, height))
        }
    }

    fn width(&self) -> usize {
        match self {
            Self::Spec(b) => b.width,
            Self::Interactive(t) => t.size().map(|s| s.width as usize).unwrap_or(80),
        }
    }

    fn height(&self) -> usize {
        match self {
            Self::Spec(b) => b.height,
            Self::Interactive(t) => t.size().map(|s| s.height as usize).unwrap_or(24),
        }
    }

    fn present(&mut self, frame: &Frame) {
        match self {
            Self::Spec(b) => {
                let (buf, cursor) = frame.build_buffer(b.width, b.height);
                b.cursor = cursor;
                let _ = b.render_buffer(&buf);
            }
            Self::Interactive(t) => {
                let size = t.size().map(|s| (s.width as usize, s.height as usize)).unwrap_or((80, 24));
                let (buf, cursor) = frame.build_buffer(size.0, size.1);
                let _ = t.draw(|f| {
                    *f.buffer_mut() = buf;
                    if let Some((row, col)) = cursor {
                        f.set_cursor_position(Position { x: col.saturating_sub(1), y: row.saturating_sub(1) });
                    }
                });
            }
        }
    }
}

fn divider(screen_width: usize) -> Line {
    let mut l = Line::new();
    l.left = dim(&"─".repeat(screen_width.saturating_sub(1).max(1)));
    l
}

// --- Input field ---

pub struct InputField {
    pub text: Vec<char>,
    pub cursor: usize,
}

impl InputField {
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        Self { text: chars.clone(), cursor: chars.len() }
    }

    pub fn as_string(&self) -> String { self.text.iter().collect() }

    fn clamp(&mut self) {
        if self.cursor > self.text.len() { self.cursor = self.text.len(); }
    }

    /// Returns true when the key was consumed as text editing.
    pub fn handle_key(&mut self, key: &str) -> bool {
        if key.is_empty() { return false; }
        match key {
            "\x7f" | "\x08" => {
                if self.cursor > 0 {
                    self.text.remove(self.cursor - 1);
                    self.cursor -= 1;
                }
                true
            }
            "\x1b[3~" => {
                if self.cursor < self.text.len() { self.text.remove(self.cursor); }
                true
            }
            "\x01" => { self.cursor = 0; true }
            "\x05" => { self.cursor = self.text.len(); true }
            "\x02" => { self.cursor = self.cursor.saturating_sub(1); true }
            "\x06" => { self.cursor = (self.cursor + 1).min(self.text.len()); true }
            "\x0b" => { self.text.truncate(self.cursor); true }
            "\x15" => {
                let rest: Vec<char> = self.text[self.cursor..].to_vec();
                self.text = rest;
                self.cursor = 0;
                true
            }
            "\x17" => {
                if self.cursor > 0 {
                    let mut pos = self.cursor - 1;
                    while pos > 0 && !self.text[pos].is_ascii_alphanumeric() { pos -= 1; }
                    while pos > 0 && self.text[pos - 1].is_ascii_alphanumeric() { pos -= 1; }
                    if pos < self.cursor && self.text[self.cursor - 1].is_ascii_alphanumeric() {
                        // keep Ruby semantics: skip separators, then word
                    }
                    let mut p = self.cursor as i64 - 1;
                    while p >= 0 && !self.text[p as usize].is_ascii_alphanumeric() { p -= 1; }
                    while p >= 0 && self.text[p as usize].is_ascii_alphanumeric() { p -= 1; }
                    let new_pos = (p + 1).max(0) as usize;
                    self.text.drain(new_pos..self.cursor);
                    self.cursor = new_pos;
                    let _ = pos;
                }
                true
            }
            "\x1b[D" | "\x1bOD" => { self.cursor = self.cursor.saturating_sub(1); true }
            "\x1b[C" | "\x1bOC" => { self.cursor = (self.cursor + 1).min(self.text.len()); true }
            "\x1b[H" | "\x1b[1~" | "\x1b[7~" | "\x1bOH" => { self.cursor = 0; true }
            "\x1b[F" | "\x1b[4~" | "\x1b[8~" | "\x1bOF" => { self.cursor = self.text.len(); true }
            _ => {
                let mut chars = key.chars();
                if let Some(c) = chars.next() {
                    if chars.next().is_none() && c >= ' ' && c != '\x7f' {
                        self.text.insert(self.cursor, c);
                        self.cursor += 1;
                        self.clamp();
                        return true;
                    }
                }
                false
            }
        }
    }

    pub fn render(&self) -> String {
        if self.text.is_empty() { return String::new(); }
        let before: String = self.text[..self.cursor].iter().collect();
        let cursor_char = self.text.get(self.cursor).copied().unwrap_or(' ');
        let after: String = if self.cursor < self.text.len() {
            self.text[self.cursor + 1..].iter().collect()
        } else { String::new() };
        if colors_enabled() {
            format!("{}{}{}{}{}", before, INPUT_CURSOR_ON, cursor_char, INPUT_CURSOR_OFF, after)
        } else {
            format!("{}{}{}", before, cursor_char, after)
        }
    }
}

// --- Key normalization / token parsing ---

pub fn parse_key_tokens(spec: &str) -> Vec<String> {
    let use_token_mode = spec.contains(',') || (!spec.is_empty() && spec.bytes().all(|b| b.is_ascii_uppercase() || b == b'-' || b == b'=' || b.is_ascii_digit()));
    if !use_token_mode {
        return parse_raw_keys(spec);
    }
    let mut keys = Vec::new();
    for tok in spec.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match tok.to_uppercase().as_str() {
            "UP" => keys.push("\x1b[A".into()),
            "DOWN" => keys.push("\x1b[B".into()),
            "LEFT" => keys.push("\x1b[D".into()),
            "RIGHT" => keys.push("\x1b[C".into()),
            "ENTER" => keys.push("\r".into()),
            "ESC" => keys.push("\x1b".into()),
            "BACKSPACE" => keys.push("\x7f".into()),
            "CTRL-A" => keys.push("\x01".into()),
            "CTRL-B" => keys.push("\x02".into()),
            "CTRL-C" => keys.push("\x03".into()),
            "CTRL-D" => keys.push("\x04".into()),
            "CTRL-E" => keys.push("\x05".into()),
            "CTRL-F" => keys.push("\x06".into()),
            "CTRL-G" => keys.push("\x07".into()),
            "CTRL-H" => keys.push("\x08".into()),
            "CTRL-K" => keys.push("\x0b".into()),
            "CTRL-N" => keys.push("\x0e".into()),
            "CTRL-P" => keys.push("\x10".into()),
            "CTRL-R" => keys.push("\x12".into()),
            "CTRL-T" => keys.push("\x14".into()),
            "CTRL-U" => keys.push("\x15".into()),
            "CTRL-W" => keys.push("\x17".into()),
            "DELETE" => keys.push("\x1b[3~".into()),
            _ => {
                if let Some(rest) = tok.strip_prefix("TYPE=") {
                    for c in rest.chars() { keys.push(c.to_string()); }
                } else if tok.len() == 1 {
                    keys.push(tok.to_string());
                } else {
                    keys.push(tok.to_string());
                }
            }
        }
    }
    keys
}

fn parse_raw_keys(s: &str) -> Vec<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\x1b' && i + 2 < bytes.len() && bytes[i + 1] == b'[' {
            let mut j = i + 2;
            while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) { j += 1; }
            if j < bytes.len() {
                out.push(String::from_utf8_lossy(&bytes[i..=j]).into_owned());
                i = j + 1;
                continue;
            }
        }
        // UTF-8 char
        let ch = s[i..].chars().next().unwrap();
        out.push(ch.to_string());
        i += ch.len_utf8();
    }
    out
}

// --- Selector state machine ---

#[derive(Debug, Clone)]
pub enum Action {
    Cd { path: String },
    Mkdir { path: String },
    Delete { paths: Vec<(String, String)>, base_path: String },
    Rename { base_path: String, old: String, new: String },
    Ascend { source: String, dest: String, basename: String, base_path: String },
    Cancel,
}

pub struct SelectorOptions {
    pub base_path: String,
    pub initial_input: Option<String>,
    pub search_term: String,
    pub test_render_once: bool,
    pub test_no_cls: bool,
    pub test_keys: Option<Vec<String>>,
    pub test_confirm: Option<String>,
    pub width: usize,
    pub height: usize,
    pub try_projects: Option<String>,
    pub interactive: bool,
}

pub struct Selector {
    opts: SelectorOptions,
    search: InputField,
    cursor_pos: usize,
    scroll_offset: usize,
    marked: Vec<String>,
    delete_mode: bool,
    delete_status: Option<String>,
    keys: Option<Vec<String>>,
    test_had_keys: bool,
    presenter: Presenter,
    trials: Vec<Trial>,
}

impl Selector {
    pub fn new(opts: SelectorOptions) -> Self {
        let initial = opts.initial_input.as_deref()
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join("-"))
            .unwrap_or_else(|| opts.search_term.split_whitespace().collect::<Vec<_>>().join("-"));
        let search = InputField::new(&initial);
        std::fs::create_dir_all(&opts.base_path).ok();
        let trials = crate::dirs::load_all_tries(&opts.base_path);
        let keys = opts.test_keys.clone();
        let test_had_keys = keys.as_ref().map(|k| !k.is_empty()).unwrap_or(false);
        let presenter = Presenter::new(opts.interactive, opts.width, opts.height);
        Self {
            opts, search, cursor_pos: 0, scroll_offset: 0,
            marked: Vec::new(), delete_mode: false, delete_status: None,
            keys, test_had_keys, presenter, trials,
        }
    }

    fn setup_terminal(&self) {
        use crossterm::{cursor::SetCursorStyle, execute, terminal::{EnterAlternateScreen, SetTitle}};
        if self.opts.interactive {
            let _ = execute!(io::stderr(), EnterAlternateScreen, SetTitle("try"),
                SetCursorStyle::BlinkingBlock);
        } else if !self.opts.test_no_cls {
            let _ = io::stderr().write_all(b"\x1b[?1049h\x1b]2;try\x07\x1b[1 q");
            let _ = io::stderr().flush();
        }
    }

    fn restore_terminal(&self) {
        use crossterm::{cursor::SetCursorStyle, execute, style::ResetColor,
            terminal::LeaveAlternateScreen};
        if self.opts.interactive {
            let _ = execute!(io::stderr(), ResetColor, SetCursorStyle::DefaultUserShape,
                LeaveAlternateScreen);
        } else if !self.opts.test_no_cls {
            let _ = io::stderr().write_all(b"\x1b[0m\x1b[0 q\x1b[?1049l");
            let _ = io::stderr().flush();
        }
    }

    fn read_key(&mut self) -> Option<String> {
        if let Some(keys) = &mut self.keys {
            if !keys.is_empty() { return Some(keys.remove(0)); }
            if self.test_had_keys { return Some("\x1b".into()); }
            return None;
        }
        if self.test_had_keys { return Some("\x1b".into()); }
        if self.opts.interactive { read_crossterm_key() } else { read_terminal_key() }
    }

    pub fn run(&mut self) -> Action {
        self.setup_terminal();
        let result = self.main_loop();
        self.restore_terminal();
        result
    }

    fn main_loop(&mut self) -> Action {
        if self.opts.test_render_once && self.keys.as_ref().map(|k| k.is_empty()).unwrap_or(true) {
            let max_results = (self.opts.height.saturating_sub(6)).max(3);
            let tries = rank_tries(&self.trials, &self.search.as_string(), max_results);
            self.render(&tries);
            return Action::Cancel;
        }
        loop {
            let max_results = (self.opts.height.saturating_sub(6)).max(3);
            let tries = rank_tries(&self.trials, &self.search.as_string(), max_results);
            let show_create = self.show_create_new();
            let total = tries.len() + if show_create { 1 } else { 0 };
            self.cursor_pos = self.cursor_pos.min(total.saturating_sub(1));

            self.render(&tries);

            let key = match self.read_key() {
                Some(k) => k,
                None => continue,
            };
            if key == "\x03" || key == "\x1b" || key == "\r" || key == "\n" {
                // handled below
            } else if self.search.handle_key(&key) {
                self.cursor_pos = 0;
                continue;
            }
            match key.as_str() {
                "\r" | "\n" => {
                    if self.delete_mode && !self.marked.is_empty() {
                        let selected = self.confirm_batch_delete(&tries);
                        if let Some(action) = selected { return action; }
                    } else if self.cursor_pos < tries.len() {
                        return Action::Cd { path: tries[self.cursor_pos].1.path.clone() };
                    } else if show_create {
                        if let Some(action) = self.handle_create_new() { return action; }
                    }
                }
                "\x1b[A" | "\x10" => self.cursor_pos = self.cursor_pos.saturating_sub(1),
                "\x1b[B" | "\x0e" => self.cursor_pos = (self.cursor_pos + 1).min(total.saturating_sub(1)),
                "\x04" => {
                    if self.cursor_pos < tries.len() {
                        let path = tries[self.cursor_pos].1.path.clone();
                        if let Some(i) = self.marked.iter().position(|p| *p == path) {
                            self.marked.remove(i);
                        } else {
                            self.marked.push(path);
                            self.delete_mode = true;
                        }
                        if self.marked.is_empty() { self.delete_mode = false; }
                    }
                }
                "\x14" => {
                    if !self.search.as_string().is_empty() {
                        if let Some((_, trial)) = crate::dirs::best_title_match(&self.trials, &self.search.as_string()) {
                            return Action::Cd { path: trial.path };
                        }
                    }
                    if let Some(action) = self.handle_create_new() { return action; }
                }
                "\x12" => {
                    if self.cursor_pos < tries.len() {
                        if let Some(action) = self.run_rename_dialog(&tries[self.cursor_pos].1) { return action; }
                    }
                }
                "\x07" => {
                    if self.cursor_pos < tries.len() {
                        if let Some(action) = self.run_ascend_dialog(&tries[self.cursor_pos].1) { return action; }
                    }
                }
                "\x03" | "\x1b" => {
                    if self.delete_mode {
                        self.marked.clear();
                        self.delete_mode = false;
                    } else {
                        return Action::Cancel;
                    }
                }
                _ => {}
            }
        }
    }

    fn render(&mut self, tries: &[(crate::fuzzy::Match, Trial)]) {
        let width = self.presenter.width();
        let height = self.presenter.height();
        let mut frame = Frame::new();

        // Header
        let mut l = Line::new();
        l.left = format!("{}{}", "📁", accent(" Try Directory Selection"));
        frame.header.push(l);
        frame.header.push(divider(width));
        let mut l = Line::new();
        let prefix = "Search: ";
        l.left = format!("{}{}", dim(prefix), self.search.render());
        frame.header.push(l);
        frame.cursor_line = Some(frame.header.len() - 1);
        frame.cursor_prefix = Some(visible_width(prefix) + self.search.cursor);
        frame.header.push(divider(width));

        // Footer
        frame.footer.push(divider(width));
        if let Some(status) = self.delete_status.take() {
            let mut l = Line::new();
            l.left = bold(&status);
            frame.footer.push(l);
        } else if self.delete_mode {
            let mut l = Line::new().with_background(DANGER_BG);
            l.left = format!("{} {}{} marked  |  Ctrl-D: Toggle  Enter: Confirm  Esc: Cancel",
                bold(" DELETE MODE "), self.marked.len(), "");
            frame.footer.push(l);
        } else {
            let mut l = Line::new();
            l.center = dim("↑/↓: Navigate  Enter: Select  ^R: Rename  ^G: Graduate  ^D: Delete  Esc: Cancel");
            frame.footer.push(l);
        }

        let header_lines = frame.header.len();
        let footer_lines = frame.footer.len();
        let max_visible = height.saturating_sub(header_lines).saturating_sub(footer_lines).max(3);
        let show_create_new = self.show_create_new();
        let total_items = tries.len() + if show_create_new { 1 } else { 0 };
        if self.cursor_pos < self.scroll_offset {
            self.scroll_offset = self.cursor_pos;
        } else if self.cursor_pos >= self.scroll_offset + max_visible {
            self.scroll_offset = self.cursor_pos - max_visible + 1;
        }
        let visible_end = (self.scroll_offset + max_visible).min(total_items);

        for idx in self.scroll_offset..visible_end {
            if idx == tries.len() && !tries.is_empty() {
                frame.body.push(Line::new());
            }
            if idx < tries.len() {
                frame.body.push(self.render_entry_line(&tries[idx].0, &tries[idx].1, idx == self.cursor_pos, width));
            } else {
                frame.body.push(self.render_create_line(idx == self.cursor_pos));
            }
        }
        self.presenter.present(&frame);
    }

    fn render_entry_line(&self, m: &crate::fuzzy::Match, entry: &Trial, selected: bool, width: usize) -> Line {
        let is_marked = self.marked.contains(&entry.path);
        let background = if is_marked {
            Some(DANGER_BG)
        } else if selected {
            Some(SELECTED_BG)
        } else { None };

        let mut l = Line::new();
        if let Some(bg) = background { l = l.with_background(bg); }
        let fg = selected_fg();
        let arrow = if selected { format!("{}{}{}", highlight("→ "), fg, "") } else { "  ".to_string() };
        let icon = if is_marked { "🗑️" } else if entry.is_symlink { "🔗" } else { "📁" };
        l.left = format!("{}{} ", arrow, icon);
        let (plain, rendered) = self.formatted_entry_name(&entry.basename, &m.positions, selected);
        let prefix_width = 5;
        let max_name_width = width.saturating_sub(prefix_width).saturating_sub(1);
        let display = if plain.chars().count() > max_name_width && max_name_width > 2 {
            format!("{}…", truncate_with_ansi(&rendered, max_name_width - 1))
        } else { rendered };
        l.left.push_str(&display);
        let similarity = crate::dirs::title_similarity(&entry.basename, &self.search.as_string());
        let meta = format!("{}, {:.1}", format_relative_time(entry.mtime), similarity);
        l.right = if selected { meta } else { dim(&meta) };
        l
    }

    fn show_create_new(&self) -> bool {
        let query = self.search.as_string();
        !query.is_empty() && !crate::dirs::has_exact_title(&self.trials, &query)
    }

    fn render_create_line(&self, selected: bool) -> Line {
        let mut l = Line::new();
        if selected { l = l.with_background(SELECTED_BG); }
        let prefix = if selected { format!("{}{}", highlight("→ "), selected_fg()) } else { "  ".into() };
        let date = crate::dirs::now_date_prefix();
        let query = self.search.as_string();
        let label = if query.is_empty() {
            format!("📂 Create new: {}-", date)
        } else {
            let score = crate::dirs::rank_by_title(&self.trials, &query)
                .first()
                .map(|(s, _)| *s)
                .unwrap_or(0.0);
            format!("📂 Create new: {}-{}  [similarity {:.1}]", date, query, score)
        };
        l.left = format!("{}{}", prefix, label);
        l
    }

    fn formatted_entry_name(&self, basename: &str, positions: &[usize], selected: bool) -> (String, String) {
        if has_date_prefix(basename) {
            let date_part = &basename[..10];
            let name_part = &basename[11..];
            let date_rendered = if selected { date_part.to_string() } else { dim(date_part) };
            let hyphen = if positions.contains(&10) { highlight("-") }
                else if selected { "-".into() } else { dim("-") };
            let fg = selected_fg();
            let name_rendered = highlight_with_positions(name_part, positions, 11, selected);
            (basename.to_string(), format!("{}{}{}{}{}", date_rendered, hyphen, if positions.contains(&10) { fg } else { "" }, name_rendered, ""))
        } else {
            (basename.to_string(), highlight_with_positions(basename, positions, 0, selected))
        }
    }

    fn handle_create_new(&self) -> Option<Action> {
        let date = crate::dirs::now_date_prefix();
        let query = self.search.as_string();
        if crate::dirs::has_exact_title(&self.trials, &query) {
            let (_, trial) = crate::dirs::best_title_match(&self.trials, &query)?;
            return Some(Action::Cd { path: trial.path });
        }
        if !query.is_empty() {
            let name = format!("{}-{}", date, query).split_whitespace().collect::<Vec<_>>().join("-");
            return Some(Action::Mkdir { path: std::path::Path::new(&self.opts.base_path).join(name).to_string_lossy().into_owned() });
        }
        // Prompt for a new name on stderr
        let _ = write!(io::stderr(), "Enter new try name\n\n> {}-", date);
        let _ = io::stderr().flush();
        let mut line = String::new();
        let read = if let Some(keys) = &self.keys {
            let mut buf = String::new();
            for k in keys {
                if k == "\r" || k == "\n" { break; }
                if k == "\x7f" { buf.pop(); }
                else if k.chars().count() == 1 { buf.push_str(k); }
            }
            buf
        } else {
            io::stdin().read_line(&mut line).ok();
            line.trim_end_matches(['\r', '\n']).to_string()
        };
        if read.is_empty() { return None; }
        let name = format!("{}-{}", date, read).split_whitespace().collect::<Vec<_>>().join("-");
        Some(Action::Mkdir { path: std::path::Path::new(&self.opts.base_path).join(name).to_string_lossy().into_owned() })
    }

    fn run_rename_dialog(&mut self, entry: &Trial) -> Option<Action> {
        self.delete_mode = false;
        self.marked.clear();
        let current = entry.basename.clone();
        let mut input = InputField::new(&current);
        let mut error: Option<String> = None;
        loop {
            self.render_rename_dialog(&current, &input, error.as_deref());
            let key = self.read_key()?;
            if input.handle_key(&key) { error = None; continue; }
            match key.as_str() {
                "\r" | "\n" => {
                    match finalize_rename(&self.opts.base_path, &current, &input.as_string()) {
                        Ok(None) => return None,
                        Ok(Some(new)) => return Some(Action::Rename {
                            base_path: self.opts.base_path.clone(), old: current.clone(), new,
                        }),
                        Err(e) => error = Some(e),
                    }
                }
                "\x1b" | "\x03" => return None,
                _ => {}
            }
        }
    }

    fn render_rename_dialog(&mut self, current: &str, input: &InputField, error: Option<&str>) {
        let width = self.presenter.width();
        let mut frame = Frame::new();
        let mut l = Line::new();
        l.center = format!("{}{}", "✏️", accent("  Rename directory"));
        frame.header.push(l);
        frame.header.push(divider(width));
        let mut l = Line::new();
        l.left = format!("📁 {}", current);
        frame.body.push(l);
        frame.body.push(Line::new());
        frame.body.push(Line::new());
        let mut l = Line::new();
        let prefix = "New name: ";
        l.center = format!("{}{}", dim(prefix), input.render());
        let input_w = input.text.len().max(input.cursor + 1);
        let center_start = (width.saturating_sub(1).saturating_sub(visible_width(prefix)).saturating_sub(input_w)) / 2;
        frame.cursor_line = Some(frame.header.len() + 3);
        frame.cursor_prefix = Some(center_start + visible_width(prefix) + input.cursor);
        frame.body.push(l);
        if let Some(e) = error {
            frame.body.push(Line::new());
            let mut l = Line::new();
            l.center = bold(e);
            frame.body.push(l);
        }
        frame.footer.push(divider(width));
        let mut l = Line::new();
        l.center = dim("Enter: Confirm  Esc: Cancel");
        frame.footer.push(l);
        self.presenter.present(&frame);
    }

    fn run_ascend_dialog(&mut self, entry: &Trial) -> Option<Action> {
        self.delete_mode = false;
        self.marked.clear();
        let current = entry.basename.clone();
        let project_name = strip_date_prefix(&current);
        let projects_dir = self.opts.try_projects.clone().unwrap_or_else(|| {
            std::path::Path::new(&self.opts.base_path).parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.opts.base_path.clone())
        });
        let default_dest = std::path::Path::new(&projects_dir).join(project_name).to_string_lossy().into_owned();
        let mut input = InputField::new(&default_dest);
        let mut error: Option<String> = None;
        loop {
            self.render_ascend_dialog(&current, &input, &projects_dir, error.as_deref());
            let key = self.read_key()?;
            if input.handle_key(&key) { error = None; continue; }
            match key.as_str() {
                "\r" | "\n" => {
                    match finalize_ascend(entry, &input.as_string()) {
                        Ok(dest) => return Some(Action::Ascend {
                            source: entry.path.clone(),
                            dest,
                            basename: current.clone(),
                            base_path: self.opts.base_path.clone(),
                        }),
                        Err(e) => error = Some(e),
                    }
                }
                "\x1b" | "\x03" => return None,
                _ => {}
            }
        }
    }

    fn render_ascend_dialog(&mut self, current: &str, input: &InputField, projects_dir: &str, error: Option<&str>) {
        let width = self.presenter.width();
        let mut frame = Frame::new();
        let mut l = Line::new();
        l.center = format!("{}{}", "🚀", accent("  Graduate try to project"));
        frame.header.push(l);
        frame.header.push(divider(width));
        let mut l = Line::new();
        l.left = format!("📁 {}", current);
        frame.body.push(l);
        frame.body.push(Line::new());
        let hint = if self.opts.try_projects.is_some() { "$TRY_PROJECTS" } else { "parent of $TRY_PATH" };
        let mut l = Line::new();
        l.center = dim(&format!("Destination ({}: {})", hint, projects_dir));
        frame.body.push(l);
        let mut l = Line::new();
        let prefix = "Move to: ";
        l.center = format!("{}{}", dim(prefix), input.render());
        let input_w = input.text.len().max(input.cursor + 1);
        let center_start = (width.saturating_sub(1).saturating_sub(visible_width(prefix)).saturating_sub(input_w)) / 2;
        frame.cursor_line = Some(frame.header.len() + 3);
        frame.cursor_prefix = Some(center_start + visible_width(prefix) + input.cursor);
        frame.body.push(l);
        frame.body.push(Line::new());
        let mut l = Line::new();
        l.center = dim("A symlink will be left in the tries directory");
        frame.body.push(l);
        if let Some(e) = error {
            frame.body.push(Line::new());
            let mut l = Line::new();
            l.center = bold(e);
            frame.body.push(l);
        }
        frame.footer.push(divider(width));
        let mut l = Line::new();
        l.center = dim("Enter: Confirm  Esc: Cancel");
        frame.footer.push(l);
        self.presenter.present(&frame);
    }

    fn confirm_batch_delete(&mut self, tries: &[(crate::fuzzy::Match, Trial)]) -> Option<Action> {
        let marked_items: Vec<Trial> = tries.iter()
            .map(|(_, t)| t.clone())
            .filter(|t| self.marked.contains(&t.path))
            .collect();
        if marked_items.is_empty() { return None; }
        let mut input = InputField::new("");
        if self.keys.as_ref().map(|k| !k.is_empty()).unwrap_or(false) {
            while let Some(k) = self.keys.as_mut().and_then(|v| if v.is_empty() { None } else { Some(v.remove(0)) }) {
                if k == "\r" || k == "\n" { break; }
                input.handle_key(&k);
            }
            return self.process_delete_confirmation(&marked_items, &input.as_string());
        }
        if let Some(confirm) = self.opts.test_confirm.clone() {
            return self.process_delete_confirmation(&marked_items, &confirm);
        }
        if !atty_stderr() {
            let mut buf = String::new();
            io::stdin().read_line(&mut buf).ok();
            return self.process_delete_confirmation(&marked_items, buf.trim_end_matches(['\r', '\n']));
        }
        loop {
            self.render_delete_dialog(&marked_items, &input);
            let key = self.read_key()?;
            if input.handle_key(&key) { continue; }
            match key.as_str() {
                "\r" | "\n" => return self.process_delete_confirmation(&marked_items, &input.as_string()),
                "\x1b" | "\x03" => {
                    self.delete_status = Some("Delete cancelled".into());
                    self.marked.clear();
                    self.delete_mode = false;
                    return None;
                }
                _ => {}
            }
        }
    }

    fn render_delete_dialog(&mut self, marked: &[Trial], input: &InputField) {
        let width = self.presenter.width();
        let mut frame = Frame::new();
        let count = marked.len();
        let mut l = Line::new();
        l.center = format!("{}{}", "🗑️", accent(&format!("  Delete {} {}?", count, if count == 1 { "directory" } else { "directories" })));
        frame.header.push(l);
        frame.header.push(divider(width));
        for item in marked {
            let mut l = Line::new().with_background(DANGER_BG);
            l.left = format!("🗑️ {}", item.basename);
            frame.body.push(l);
        }
        frame.body.push(Line::new());
        frame.body.push(Line::new());
        let mut l = Line::new();
        let prefix = "Type YES to confirm: ";
        l.center = format!("{}{}", dim(prefix), input.render());
        let input_w = input.text.len().max(input.cursor + 1);
        let center_start = (width.saturating_sub(1).saturating_sub(visible_width(prefix)).saturating_sub(input_w)) / 2;
        frame.cursor_line = Some(frame.header.len() + marked.len() + 3);
        frame.cursor_prefix = Some(center_start + visible_width(prefix) + input.cursor);
        frame.body.push(l);
        frame.footer.push(divider(width));
        let mut l = Line::new();
        l.center = dim("Enter: Confirm  Esc: Cancel");
        frame.footer.push(l);
        self.presenter.present(&frame);
    }

    fn process_delete_confirmation(&mut self, marked: &[Trial], confirmation: &str) -> Option<Action> {
        if confirmation != "YES" {
            self.delete_status = Some("Delete cancelled".into());
            self.marked.clear();
            self.delete_mode = false;
            return None;
        }
        let base_real = std::fs::canonicalize(&self.opts.base_path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| self.opts.base_path.clone());
        let mut validated = Vec::new();
        for item in marked {
            let target = match std::fs::canonicalize(&item.path) {
                Ok(p) => p.to_string_lossy().into_owned(),
                Err(e) => {
                    self.delete_status = Some(format!("Error: {}", e));
                    return None;
                }
            };
            if !target.starts_with(&format!("{}/", base_real)) {
                self.delete_status = Some(format!("Safety check failed: {} is not inside {}", target, base_real));
                return None;
            }
            validated.push((target, item.basename.clone()));
        }
        let names = marked.iter().map(|t| t.basename.clone()).collect::<Vec<_>>().join(", ");
        self.delete_status = Some(format!("Deleted: {}", names));
        self.trials = crate::dirs::load_all_tries(&self.opts.base_path);
        self.marked.clear();
        self.delete_mode = false;
        Some(Action::Delete { paths: validated, base_path: base_real })
    }
}

fn finalize_rename(base_path: &str, old: &str, buffer: &str) -> Result<Option<String>, String> {
    let new_name = buffer.trim().split_whitespace().collect::<Vec<_>>().join("-");
    if new_name.is_empty() { return Err("Name cannot be empty".into()); }
    if new_name.contains('/') { return Err("Name cannot contain /".into()); }
    if new_name == old { return Ok(None); }
    if std::path::Path::new(base_path).join(&new_name).exists() {
        return Err(format!("Directory exists: {}", new_name));
    }
    Ok(Some(new_name))
}

fn finalize_ascend(entry: &Trial, buffer: &str) -> Result<String, String> {
    let dest = expand_path(buffer.trim());
    if dest.is_empty() { return Err("Destination cannot be empty".into()); }
    if std::path::Path::new(&dest).exists() {
        return Err(format!("Destination already exists: {}", dest));
    }
    let parent = std::path::Path::new(&dest).parent().unwrap_or(std::path::Path::new("/"));
    if !parent.is_dir() {
        return Err(format!("Parent directory does not exist: {}", parent.display()));
    }
    let _ = entry;
    Ok(dest)
}

fn expand_path(p: &str) -> String {
    if p == "~" || p.starts_with("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return p.replacen('~', &home, 1);
    }
    if p.starts_with('/') { return p.to_string(); }
    let cwd = std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    std::path::Path::new(&cwd).join(p).to_string_lossy().into_owned()
}

fn highlight_with_positions(text: &str, positions: &[usize], offset: usize, selected: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if positions.contains(&(i + offset)) {
            let start = i;
            i += 1;
            while i < chars.len() && positions.contains(&(i + offset)) { i += 1; }
            let batch: String = chars[start..i].iter().collect();
            out.push_str(&highlight(&batch));
            if selected { out.push_str(selected_fg()); }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn truncate_with_ansi(text: &str, max_length: usize) -> String {
    let mut out = String::new();
    let mut visible = 0usize;
    let mut in_esc = false;
    for ch in text.chars() {
        if ch == '\x1b' {
            in_esc = true;
            out.push(ch);
        } else if in_esc {
            out.push(ch);
            if ch == 'm' { in_esc = false; }
        } else if visible < max_length {
            out.push(ch);
            visible += 1;
        } else { break; }
    }
    out
}

fn atty_stderr() -> bool {
    extern "C" { fn isatty(fd: i32) -> i32; }
    unsafe { isatty(2) == 1 }
}

fn crossterm_key_string(k: crossterm::event::KeyEvent) -> Option<String> {
    use crossterm::event::{KeyCode, KeyEventKind, KeyModifiers};
    if k.kind == KeyEventKind::Release {
        return None;
    }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    Some(match k.code {
        KeyCode::Char(c) if ctrl => (((c as u8) & 0x1f) as char).to_string(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Enter => "\r".into(),
        KeyCode::Esc => "\x1b".into(),
        KeyCode::Backspace => "\x7f".into(),
        KeyCode::Delete => "\x1b[3~".into(),
        KeyCode::Up => "\x1b[A".into(),
        KeyCode::Down => "\x1b[B".into(),
        KeyCode::Right => "\x1b[C".into(),
        KeyCode::Left => "\x1b[D".into(),
        KeyCode::Home => "\x1b[H".into(),
        KeyCode::End => "\x1b[F".into(),
        _ => String::new(),
    })
}

fn read_crossterm_key() -> Option<String> {
    use crossterm::event::{read, Event};
    loop {
        match read() {
            Ok(Event::Key(k)) => return crossterm_key_string(k),
            Ok(Event::Resize(_, _)) => return Some(String::new()),
            Ok(_) => continue,
            Err(_) => return None,
        }
    }
}

fn read_terminal_key() -> Option<String> {
    use std::io::Read;
    let mut buf = [0u8; 1];
    match io::stdin().read(&mut buf) {
        Ok(0) | Err(_) => return None,
        Ok(_) => {}
    }
    if buf[0] != 0x1b { return Some(String::from_utf8_lossy(&buf).into_owned()); }
    let mut seq = vec![0x1b];
    // Use nonblocking read to detect standalone ESC
    extern "C" { fn fcntl(fd: i32, cmd: i32, ...) -> i32; }
    const F_GETFL: i32 = 3;
    const F_SETFL: i32 = 4;
    const O_NONBLOCK: i32 = 0x800;
    unsafe { fcntl(0, F_SETFL, fcntl(0, F_GETFL) | O_NONBLOCK); }
    let mut next = [0u8; 1];
    let got = io::stdin().read(&mut next).unwrap_or(0);
    if got == 0 {
        unsafe { fcntl(0, F_SETFL, fcntl(0, F_GETFL) & !O_NONBLOCK); }
        return Some("\x1b".into());
    }
    seq.push(next[0]);
    if next[0] == b'[' {
        loop {
            let n = io::stdin().read(&mut next).unwrap_or(0);
            if n == 0 { break; }
            seq.push(next[0]);
            if (0x40..=0x7e).contains(&next[0]) { break; }
        }
    } else if next[0] == b'O' {
        let n = io::stdin().read(&mut next).unwrap_or(0);
        if n > 0 { seq.push(next[0]); }
    }
    unsafe { fcntl(0, F_SETFL, fcntl(0, F_GETFL) & !O_NONBLOCK); }
    Some(String::from_utf8_lossy(&seq).into_owned())
}

pub fn enable_raw_mode() {
    crossterm::terminal::enable_raw_mode().ok();
}

pub fn disable_raw_mode() {
    crossterm::terminal::disable_raw_mode().ok();
}

pub fn terminal_size(width_override: Option<usize>, height_override: Option<usize>) -> (usize, usize) {
    let env_w = std::env::var("TRY_WIDTH").ok().and_then(|s| s.parse::<usize>().ok()).filter(|n| *n > 0);
    let env_h = std::env::var("TRY_HEIGHT").ok().and_then(|s| s.parse::<usize>().ok()).filter(|n| *n > 0);
    let (cols, rows) = match crossterm::terminal::size() {
        Ok((c, r)) if r > 0 && c > 0 => (c, r),
        _ => (80, 24),
    };
    (width_override.or(env_w).unwrap_or(cols as usize).max(1),
     height_override.or(env_h).unwrap_or(rows as usize).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_token_parsing() {
        assert_eq!(parse_key_tokens("CTRL-D,ENTER,YES,ENTER"),
            vec!["\x04", "\r", "YES", "\r"]);
        assert_eq!(parse_key_tokens("\x1b[B\r"), vec!["\x1b[B", "\r"]);
    }

    #[test]
    fn visible_width_and_truncation() {
        assert_eq!(visible_width("📁 hi"), 5);
        assert_eq!(visible_width("\x1b[1;33mhi\x1b[0m"), 2);
        assert_eq!(truncate("abcdef", 4, "…"), "abc…");
    }

    #[test]
    fn input_field_editing() {
        let mut input = InputField::new("abc");
        assert!(input.handle_key("\x7f"));
        assert_eq!(input.as_string(), "ab");
        assert!(input.handle_key("Z"));
        assert_eq!(input.as_string(), "abZ");
        assert_eq!(input.cursor, 3);
    }

    #[test]
    fn crossterm_control_keys() {
        use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
        for (ch, expected) in [
            ('d', "\x04"), ('g', "\x07"), ('r', "\x12"),
            ('c', "\x03"), ('n', "\x0e"), ('p', "\x10"),
        ] {
            let event = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
            assert_eq!(crossterm_key_string(event), Some(expected.to_string()));
        }
        assert_eq!(
            crossterm_key_string(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE)),
            Some("d".to_string())
        );
        let release = KeyEvent::new_with_kind(
            KeyCode::Char('d'), KeyModifiers::CONTROL, KeyEventKind::Release,
        );
        assert_eq!(crossterm_key_string(release), None);
    }
}
