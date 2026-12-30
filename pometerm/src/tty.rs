// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Drawing on an ordinary terminal (over ssh, in another terminal): sends
//! what has changed, and reads the keys back from its sequences.

use crate::front::{Cursor, Front, Input, Taker, View};
use crate::keylog::{KeyLog, Stage};
use crate::server::poll_for;
use crate::sys::{self, pollfd, POLLIN, POLLOUT};
use std::fmt::Write as _;
use std::io;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};
use term::input::{Event, InputParser};
use term::keys::{self, KITTY_ALTERNATE, KITTY_DISAMBIGUATE};
use term::*;

/// How long the rest of a sequence may take: after this an ESC is the key.
const ESCAPE_WAIT: Duration = Duration::from_millis(50);

pub struct Tty {
    fd: OwnedFd,
    signals: OwnedFd,
    _raw: sys::Raw,
    size: (usize, usize),
    colors: Colors,
    out: Vec<u8>,
    shown: Option<View>,
    parser: InputParser,
    waiting_since: Option<Instant>,
    /// The control character that begins a command.
    prefix: u8,
    kitty: u8,
    mouse: u16,
    number: u32,
    log: KeyLog,
}

impl Tty {
    pub fn new(prefix: u8) -> io::Result<Tty> {
        let fd = sys::open_terminal()?;
        let signals = sys::signal_fd(&[libc::SIGWINCH, libc::SIGTERM, libc::SIGHUP, libc::SIGCONT])?;
        let raw = sys::Raw::new(&fd)?;
        let env = |v| std::env::var(v).unwrap_or_default();
        let colors = Colors::of(&env("TERM"), &env("COLORTERM"));
        let size = sys::size(&fd).unwrap_or((80, 24));
        let mut t = Tty {
            fd,
            signals,
            _raw: raw,
            size,
            colors,
            out: Vec::new(),
            shown: None,
            parser: InputParser::default(),
            waiting_since: None,
            prefix,
            kitty: KITTY_DISAMBIGUATE | KITTY_ALTERNATE,
            mouse: 0,
            number: 0,
            log: KeyLog::new("front"),
        };
        // Alternate screen, no wrapping, paste and focus reported, and the
        // keyboard protocol for terminals that have it (others skip it).
        t.send(&format!("\x1b[?1049h\x1b[?7l\x1b[?2004h\x1b[?1004h\x1b[>{}u", t.kitty));
        Ok(t)
    }

    fn send(&mut self, s: &str) {
        self.out.extend(s.bytes());
    }

    fn flush(&mut self) {
        let mut done = 0;
        while done < self.out.len() {
            match sys::write(&self.fd, &self.out[done..]) {
                Ok(n) if n > 0 => done += n,
                _ => break,
            }
        }
        self.out.drain(..done);
    }

    fn event(&mut self, e: Event, out: &mut Vec<Input>) {
        out.push(match e {
            Event::Key(mut k) => {
                self.number = self.number.wrapping_add(1);
                k.seq = self.number;
                self.log.note(Stage::Read, k.seq);
                if k.control() == Some(self.prefix) && k.mods & keys::ALT == 0 {
                    if k.kind == Kind::Release {
                        return;
                    }
                    Input::Menu { seq: k.seq }
                } else {
                    Input::Key(k)
                }
            }
            Event::Paste { data, begin, end } => Input::Paste { data, begin, end },
            Event::Mouse(m) => Input::Mouse(m),
            Event::Focus(on) => Input::Focus(on),
        });
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        self.send(if self.mouse != 0 { "\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1006l" } else { "" });
        self.send("\x1b[<u\x1b[?1004l\x1b[?2004l\x1b[?7h\x1b[0 q\x1b[m\x1b[?25h\x1b[?1049l");
        // The terminal may be slow, but it may also be gone.
        let until = Instant::now() + Duration::from_secs(2);
        while !self.out.is_empty() && Instant::now() < until {
            self.flush();
            if !self.out.is_empty() {
                sys::poll(&mut [poll_for(&self.fd, POLLOUT)], Some(Duration::from_millis(100)));
            }
        }
    }
}

impl Front for Tty {
    fn prefix(&self) -> Option<u8> {
        Some(self.prefix)
    }

    fn size(&self) -> (usize, usize) {
        self.size
    }

    fn poll(&self, read: bool, fds: &mut Vec<pollfd>) {
        fds.push(poll_for(&self.signals, POLLIN));
        let events = if read { POLLIN } else { 0 } | if self.out.is_empty() { 0 } else { POLLOUT };
        fds.push(poll_for(&self.fd, events));
    }

    fn deadline(&self) -> Option<Instant> {
        self.waiting_since.map(|t| t + ESCAPE_WAIT)
    }

    fn read(&mut self, taker: Taker, out: &mut Vec<Input>) {
        for s in sys::signals(&self.signals) {
            match s {
                libc::SIGWINCH | libc::SIGCONT => {
                    self.size = sys::size(&self.fd).unwrap_or(self.size);
                    self.shown = None;
                    out.push(Input::Resized);
                }
                _ => out.push(Input::Gone),
            }
        }
        let mut buf = [0; 4096];
        let room = if taker == Taker::Program { buf.len() } else { 1 };
        let mut events = Vec::new();
        match sys::read(&self.fd, &mut buf[..room]) {
            Ok(0) => out.push(Input::Gone),
            Ok(n) => {
                self.parser.feed(&buf[..n], &mut events);
                self.waiting_since = self.parser.waiting().then(Instant::now);
            }
            Err(e) if sys::would_block(&e) => {
                if self.waiting_since.is_some_and(|t| t.elapsed() >= ESCAPE_WAIT) {
                    self.parser.timeout(&mut events);
                    self.waiting_since = None;
                }
            }
            Err(_) => out.push(Input::Gone),
        }
        for e in events {
            self.event(e, out);
        }
    }

    fn rest(&mut self, out: &mut Vec<Input>) {
        let mut events = Vec::new();
        self.parser.timeout(&mut events);
        for e in events {
            self.event(e, out);
        }
    }

    fn ready(&mut self) -> bool {
        self.flush();
        self.out.is_empty()
    }

    fn draw(&mut self, view: &View) {
        let old = self.shown.take().filter(|o| (o.cols, o.rows) == (view.cols, view.rows));
        let s = render(old.as_ref(), view, self.colors);
        self.send(&s);
        self.shown = Some(view.clone());
        self.flush();
    }

    fn redraw(&mut self) {
        self.shown = None;
    }

    fn wishes(&mut self, kitty: u8, mouse: u16) {
        // Always enough to tell Shift+Enter from Enter.
        let kitty = kitty | KITTY_DISAMBIGUATE | KITTY_ALTERNATE;
        if kitty != self.kitty {
            self.kitty = kitty;
            self.send(&format!("\x1b[={kitty};1u"));
        }
        if mouse != self.mouse {
            if self.mouse != 0 {
                self.send(&format!("\x1b[?{}l", self.mouse));
            }
            self.send(&if mouse != 0 { format!("\x1b[?{mouse}h\x1b[?1006h") } else { "\x1b[?1006l".into() });
            self.mouse = mouse;
        }
        self.flush();
    }

    fn clipboard(&mut self, text: &[u8]) {
        let s = format!("\x1b]52;c;{}\x1b\\", base64(text));
        self.send(&s);
        self.flush();
    }

    fn bell(&mut self) {
        self.send("\x07");
        self.flush();
    }
}

/// What turns the old picture (None: anything) into the new one.
fn render(old: Option<&View>, view: &View, colors: Colors) -> String {
    let mut s = String::from("\x1b[?2026h\x1b[?25l");
    let begun = s.len();
    let mut empty = View::default();
    let before = old.unwrap_or_else(|| {
        s += "\x1b[m\x1b[2J";
        empty.clear(view.cols, view.rows);
        &empty
    });
    let mut pen = Pen { colors, style: None };
    for y in 0..view.rows {
        draw_row(&mut s, view, before, y, &mut pen);
    }
    if s.len() == begun && old.is_some_and(|o| o.cursor == view.cursor) {
        return String::new();
    }
    s += "\x1b[m";
    if let Some(Cursor { x, y, shape }) = view.cursor {
        let _ = write!(s, "\x1b[{};{}H\x1b[{shape} q\x1b[?25h", y + 1, x + 1);
    }
    s += "\x1b[?2026l";
    s
}

/// Characters after which the cursor is surely where we think: terminals do
/// not agree on the width of all the others.
fn sure(c: u32) -> bool {
    matches!(c, 0 | 0x20..=0x7e | 0xa1..=0x2ff | 0x3001..=0x3029 | 0x3041..=0x3096 | 0x30a1..=0x30ff | 0x4e00..=0x9fff | 0xff01..=0xff9d)
        && !matches!(c, 0xa1 | 0xa4 | 0xa7..=0xa8 | 0xaa | 0xad..=0xae | 0xb0..=0xb4 | 0xb6..=0xba | 0xbc..=0xbf | 0xd7 | 0xf7)
}

fn draw_row(s: &mut String, view: &View, before: &View, y: usize, pen: &mut Pen) {
    let (row, start) = (view.row(y), y * view.cols);
    // Plain blanks up to the edge are cheaper to erase.
    let tail = row.iter().rposition(|c| *c != Cell::BLANK).map_or(0, |x| x + 1);
    let mut at = None; // the column where the terminal's cursor is
    let mut x = 0;
    while x < view.cols {
        let c = &row[x];
        let width = if c.width == 2 { 2 } else { 1 };
        if (x..x + width).all(|x| view.same(before, start + x)) {
            x += width;
            continue;
        }
        if at != Some(x) {
            let _ = write!(s, "\x1b[{};{}H", y + 1, x + 1);
        }
        if x >= tail {
            pen.set(s, &Cell::BLANK);
            s.push_str("\x1b[K");
            return;
        }
        pen.set(s, c);
        let chars = match c.cluster() {
            Some(i) => view.clusters.get(i).map_or(&[][..], |k| k.chars()),
            None => std::slice::from_ref(&c.ch),
        };
        if c.attr & HIDDEN != 0 || c.width == 0 || chars.is_empty() || chars[0] == 0 {
            s.push_str(if width == 2 { "  " } else { " " });
        } else {
            s.extend(chars.iter().map(|&c| char::from_u32(c).filter(|c| !c.is_control()).unwrap_or('\u{fffd}')));
        }
        x += width;
        at = (chars.len() == 1 && sure(chars[0]) && x < view.cols).then_some(x);
    }
}

/// What the terminal can show.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug)]
enum Colors {
    None,
    Sixteen,
    Indexed,
    True,
}

impl Colors {
    fn of(term: &str, colorterm: &str) -> Colors {
        let has = |names: &[&str]| names.iter().any(|n| term.contains(n));
        if colorterm == "truecolor" || colorterm == "24bit" || has(&["direct"]) {
            Colors::True
        } else if has(&["256color", "kitty", "ghostty", "alacritty", "foot", "wezterm"]) {
            Colors::Indexed
        } else if term.is_empty() || term.starts_with("vt") || term == "dumb" {
            Colors::None
        } else {
            Colors::Sixteen
        }
    }
}

struct Pen {
    colors: Colors,
    style: Option<(u32, u32, u16)>,
}

impl Pen {
    fn set(&mut self, s: &mut String, c: &Cell) {
        let mut style = (c.fg, c.bg, c.attr & !HIDDEN);
        if self.colors == Colors::None {
            // Dark on light shows as reversed, so that what is chosen can be
            // told without colours.
            let light = |c, default| if c == 0 { default } else { rgb(c).iter().sum::<u32>() };
            style = (0, 0, style.2 ^ if light(c.bg, 0) > light(c.fg, 765) { REVERSE } else { 0 });
        }
        if self.style == Some(style) {
            return;
        }
        self.style = Some(style);
        s.push_str("\x1b[0");
        for (bit, code) in [(BOLD, 1), (DIM, 2), (ITALIC, 3), (UNDERLINE, 4), (BLINK, 5), (REVERSE, 7), (STRIKE, 9)] {
            if style.2 & bit != 0 {
                let _ = write!(s, ";{code}");
            }
        }
        self.color(s, style.0, 30);
        self.color(s, style.1, 40);
        s.push('m');
    }
    fn color(&self, s: &mut String, c: u32, base: u32) {
        let v = c & !COLOR_KIND;
        let index = match c & COLOR_KIND {
            0 => return,
            COLOR_RGB if self.colors == Colors::True => {
                let _ = write!(s, ";{};2;{};{};{}", base + 8, v >> 16, v >> 8 & 255, v & 255);
                return;
            }
            COLOR_INDEX if v < 16 || self.colors >= Colors::Indexed => v,
            _ if self.colors >= Colors::Indexed => nearest(rgb(c), 16..256),
            _ => nearest(rgb(c), 0..16),
        };
        let _ = match index {
            0..=7 => write!(s, ";{}", base + index),
            8..=15 => write!(s, ";{}", base + 60 + index - 8),
            _ => write!(s, ";{};5;{index}", base + 8),
        };
    }
}

/// Red, green and blue of a colour (the usual ones for the first 16).
pub fn rgb(c: u32) -> [u32; 3] {
    let v = c & !COLOR_KIND;
    if c & COLOR_KIND == COLOR_RGB {
        return [v >> 16 & 255, v >> 8 & 255, v & 255];
    }
    let level = |i: u32| if i == 0 { 0 } else { 55 + 40 * i };
    match v {
        7 => [229; 3],
        8 => [127; 3],
        0..=15 => std::array::from_fn(|i| if v >> i & 1 == 0 { 0 } else if v < 8 { 205 } else { 255 }),
        16..=231 => [level((v - 16) / 36), level((v - 16) / 6 % 6), level((v - 16) % 6)],
        _ => [8 + 10 * (v.min(255) - 232); 3],
    }
}

fn nearest(want: [u32; 3], from: std::ops::Range<u32>) -> u32 {
    let far = |i: &u32| rgb(COLOR_INDEX | i).iter().zip(want).map(|(a, b)| a.abs_diff(b).pow(2)).sum::<u32>();
    from.min_by_key(far).unwrap_or(0)
}

fn base64(data: &[u8]) -> String {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { SET[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sgr(colors: Colors, fg: u32, bg: u32) -> String {
        let mut s = String::new();
        Pen { colors, style: None }.set(&mut s, &Cell { fg, bg, ..Cell::BLANK });
        s
    }

    /// Random pictures one after the other: a terminal that gets only the
    /// differences must show each of them.
    #[test]
    fn differences_give_the_picture() {
        let mut seed = 1u64;
        let mut below = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        const TEXT: [&str; 12] = ["a", " ", "日", "本語", "か\u{3099}", "👨\u{200d}👩", "…", "⚠\u{fe0f}", "ｶﾞ", "xyz", "■", "é"];
        for (cols, rows) in [(2, 1), (7, 3), (40, 12)] {
            let (mut source, mut shown) = (Vt::new(cols, rows, ()), Vt::new(cols, rows, ()));
            shown.feed(b"\x1b[?7lrubbish");
            let mut old: Option<View> = None;
            for round in 0..3000 {
                for _ in 0..below(6) {
                    let s = match below(8) {
                        0 => format!("\x1b[{};{}H", below(rows) + 1, below(cols) + 1),
                        1 => format!("\x1b[{}m", [0, 1, 4, 7, 31, 44, 95][below(7)]),
                        2 => format!("\x1b[38;2;{};1;2;48;5;{}m", below(256), below(256)),
                        3 => ["\x1b[K", "\x1b[J", "\x1b[P", "\x1b[2@", "\x1b[L", "\n"][below(6)].into(),
                        _ => TEXT[below(12)].into(),
                    };
                    source.feed(s.as_bytes());
                }
                let mut view = View::default();
                view.clear(cols, rows);
                for y in 0..rows {
                    view.put_cells(y, source.line(y).cells(), source.clusters());
                }
                view.cursor = Some(Cursor { x: source.cursor().x, y: source.cursor().y, shape: 0 });
                if below(50) == 0 {
                    old = None;
                }
                let s = render(old.as_ref(), &view, Colors::True);
                let mut at = 0;
                while at < s.len() {
                    at += shown.feed(&s.as_bytes()[at..]);
                }
                let mut got = View::default();
                got.clear(cols, rows);
                for y in 0..rows {
                    got.put_cells(y, shown.line(y).cells(), shown.clusters());
                }
                for i in 0..cols * rows {
                    // A blank and a space look the same.
                    for v in [&mut view, &mut got] {
                        if v.cells[i].ch == ' ' as u32 {
                            v.cells[i].ch = 0;
                        }
                    }
                    assert!(view.same(&got, i), "round {round}, cell {i}: {:?} {:?}", view.cells[i], got.cells[i]);
                }
                assert_eq!((shown.cursor().x, shown.cursor().y), (source.cursor().x, source.cursor().y));
                assert_eq!(render(Some(&view), &view, Colors::True), "");
                old = Some(view);
            }
        }
    }

    #[test]
    fn fewer_colors() {
        for (t, c, want) in [
            ("xterm-256color", "", Colors::Indexed),
            ("xterm-256color", "truecolor", Colors::True),
            ("linux", "", Colors::Sixteen),
            ("vt220", "", Colors::None),
        ] {
            assert_eq!(Colors::of(t, c), want);
        }
        let (dark, lime, light, tab) = (COLOR_RGB | 0x101408, COLOR_RGB | 0xb2e85c, COLOR_RGB | 0xececf2, COLOR_RGB | 0x4a485c);
        assert_eq!(sgr(Colors::True, dark, lime), "\x1b[0;38;2;16;20;8;48;2;178;232;92m");
        assert_eq!(sgr(Colors::Indexed, COLOR_RGB | 0xff0000, COLOR_RGB | 0x080808), "\x1b[0;38;5;196;48;5;232m");
        assert_eq!(sgr(Colors::Sixteen, COLOR_RGB | 0xff0000, COLOR_INDEX | 21), "\x1b[0;91;104m");
        // The tab shown and the others differ on any terminal.
        assert_eq!(sgr(Colors::None, dark, lime), "\x1b[0;7m");
        assert_eq!(sgr(Colors::None, light, tab), "\x1b[0m");
        assert_ne!(sgr(Colors::Sixteen, dark, lime), sgr(Colors::Sixteen, light, tab));
        assert_eq!(sgr(Colors::None, 0, 0), "\x1b[0m");
        assert_eq!([base64(b""), base64(b"a"), base64(b"ab"), base64(b"abc")], ["", "YQ==", "YWI=", "YWJj"]);
    }
}
