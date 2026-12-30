// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The front on the screen and the keyboard of the Pomera itself, used when
//! pometerm is started on its console.

use crate::config::{directory, near_size, Config};
use crate::font::{Font, SIZES};
use crate::front::{Adjust, Cursor, Front, Input, Taker, View, COMPOSED, SOLID};
use crate::ime::{self, Ime, State};
use crate::keyboard::{Event, Keyboard, Reader, Stroke, Table, JAPANESE, KANA};
use crate::keylog::{KeyLog, Stage};
use crate::paint::Painter;
use crate::screen::{Panel, Screen, Vop};
use crate::server::poll_for;
use crate::sys::{self, pollfd, POLLIN};
use crate::text;
use crate::wall::{self, Pictures, Scene};
use std::collections::{HashMap, VecDeque};
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};
use term::{char_width, Cell, Key, Kind, BOLD, COLOR_RGB};

const RELEASE: libc::c_int = libc::SIGUSR1;
const ACQUIRE: libc::c_int = libc::SIGUSR2;
/// Another program may need a moment until it has let go of the screen.
const TRY_AGAIN: Duration = Duration::from_millis(100);
/// At the end, for keys that are still down.
const LET_GO: Duration = Duration::from_millis(500);

pub struct Gui {
    config: Config,
    console: OwnedFd,
    /// Nothing was read from it since it became raw.
    cooked: bool,
    signals: OwnedFd,
    canvas: Painter,
    screen: Screen<Vop>,
    pictures: Pictures,
    /// What the screen shows below the text.
    picture: Option<String>,
    wallpaper_on: bool,
    /// Brightness that was chosen with keys, by the number of the window.
    chosen: HashMap<u32, u8>,
    window: (u32, String),
    reader: Reader,
    events: VecDeque<Event>,
    strokes: VecDeque<Stroke>,
    keyboard: Keyboard,
    ime: Ime,
    /// Keys whose end the program is not to see: the input method had them.
    used: Vec<u32>,
    /// Another console is shown; another program has the screen.
    away: bool,
    lent: bool,
    /// When to try to get the screen back.
    back: Option<Instant>,
    log: KeyLog,
    /// Pictures shown, and how long the slowest took to draw and to copy.
    flips: u32,
    slowest: (Duration, Duration),
    /// The last one: the terminal as it was.
    _raw: sys::Raw,
}

/// The size to begin with: the one chosen last, unless the configuration has
/// changed since then.
pub fn first_size(config: &Config, wanted: Option<usize>) -> usize {
    let usual = config.font_size.unwrap_or(18);
    let saved = || {
        let s = std::fs::read_to_string(size_file()).ok()?;
        let (size, then) = s.trim().split_once(' ')?;
        (then.parse() == Ok(usual)).then(|| size.parse().ok())?
    };
    near_size(wanted.or_else(saved).unwrap_or(usual))
}
fn size_file() -> std::path::PathBuf {
    directory("XDG_STATE_HOME", ".local/state").join("pometerm/font_size")
}
fn save_size(size: usize, config: &Config) {
    let path = size_file();
    let _ = path.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(path, format!("{size} {}\n", config.font_size.unwrap_or(18)));
}

/// The columns and rows that there will be, before anything is opened.
pub fn expected_size(size: usize) -> Option<(usize, usize)> {
    let s = std::fs::read_to_string("/sys/class/graphics/fb0/virtual_size").ok()?;
    let (w, h) = s.trim().split_once(',')?;
    Some((w.parse::<usize>().ok()? / (size / 2), h.parse::<usize>().ok()? / (size + 2)))
}

/// The program before may need a moment until it has let go of the screen.
fn open_screen() -> std::io::Result<Vop> {
    for _ in 0..10 {
        match Vop::open() {
            Err(e) if matches!(e.raw_os_error(), Some(libc::EBUSY | libc::EACCES)) => std::thread::sleep(TRY_AGAIN / 2),
            r => return r,
        }
    }
    Vop::open()
}

impl Gui {
    pub fn open(config: &Config, size: usize) -> Result<Gui, String> {
        let error = |e: std::io::Error| e.to_string();
        let console = sys::open_terminal().map_err(error)?;
        let Some((ours, shown)) = sys::console(&console) else { return Err(text::NOT_THE_CONSOLE.into()) };
        if ours != shown {
            return Err(text::NOT_THE_CONSOLE.into());
        }
        // Before there are threads: they inherit what is set here.
        let signals = sys::signal_fd(&[RELEASE, ACQUIRE, libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT]).map_err(error)?;
        sys::place_thread(false);
        let font = Font::new(size).ok_or(text::NO_FONT)?;
        let keyboard = Keyboard::new(Table::of_console(&console), sys::console_locks(&console));
        let vop = open_screen().map_err(text::no_screen)?;
        let (width, height) = (vop.width, vop.height);
        let mut reader = Reader::new().map_err(error)?;
        reader.start();
        if !reader.found() {
            return Err(text::NO_KEYBOARD.into());
        }
        let raw = sys::Raw::new(&console).map_err(error)?;
        let mut pictures = Pictures::new(width, height, vop.takes_frames).map_err(error)?;
        let _ = sys::write(&console, b"\x1b[?25l");
        sys::console_switching(&console, Some((RELEASE, ACQUIRE))).map_err(error)?;
        // Most likely the one that is seen first.
        wall::scene(config, 1, "").picture.map(|p| pictures.get(&p));
        let mut ime = Ime::new();
        ime.start();
        let mut canvas = Painter::new(width, height, font);
        canvas.tint = config.tint;
        Ok(Gui {
            config: config.clone(),
            console,
            cooked: true,
            signals,
            canvas,
            screen: Screen::new(vop, width, height),
            pictures,
            picture: None,
            wallpaper_on: true,
            chosen: HashMap::new(),
            window: (0, String::new()),
            reader,
            events: VecDeque::new(),
            strokes: VecDeque::new(),
            keyboard,
            ime,
            used: Vec::new(),
            away: false,
            lent: false,
            back: None,
            log: KeyLog::new("screen"),
            flips: 0,
            slowest: Default::default(),
            _raw: raw,
        })
    }

    // ---- the screen

    fn active(&self) -> bool {
        !self.away && !self.lent && self.back.is_none()
    }

    /// Stops using the screen and the keyboard.
    fn let_go(&mut self) {
        self.back = None;
        self.reader.stop();
        self.take_events();
        self.keyboard.forget();
        self.pictures.forget_frames();
        self.screen.panel.suspend();
    }

    /// Gets them back, as soon as nobody else has them.
    fn get_back(&mut self, out: &mut Vec<Input>) {
        if self.away || self.lent {
            return;
        }
        if self.screen.panel.resume().is_err() {
            self.back = Some(Instant::now() + TRY_AGAIN);
            return;
        }
        self.back = None;
        self.reader.start();
        self.screen.forget(self.canvas.width);
        self.canvas.redraw();
        self.picture = None;
        out.push(Input::Redraw);
    }

    /// Takes the news of the display.
    fn flips(&mut self) {
        while let Ok(Some(time)) = self.screen.panel.news() {
            self.flips += 1;
            self.log.note_at(Stage::Shown, self.flips, time.saturating_add(sys::clock_distance()) as u64);
        }
        if self.active() {
            self.screen.go_on();
        }
    }

    fn scene(&self) -> Scene {
        wall::scene(&self.config, self.window.0, &self.window.1)
    }

    /// The brightness, when the one that suits the picture is this.
    fn brightness(&self, suits: u8) -> u8 {
        self.chosen.get(&self.window.0).copied().or(self.scene().brightness).unwrap_or(suits)
    }

    /// The wallpaper and its brightness change with the text, in one step.
    fn dress(&mut self) {
        let name = self.scene().picture.filter(|_| self.wallpaper_on);
        let Some((name, p, suits)) = name.and_then(|n| self.pictures.get(&n)) else {
            // None, or not read yet: the ground lets nothing through.
            return self.canvas.set_brightness(0, false);
        };
        if self.picture.as_ref() != Some(&name) {
            self.screen.set_wallpaper(Some(p));
            self.pictures.shown(&name);
            self.picture = Some(name);
        }
        let chosen = self.chosen.contains_key(&self.window.0) || self.scene().brightness.is_some();
        self.canvas.set_brightness(self.brightness(suits), chosen);
        // The one of the next window, so that it is there when it is needed.
        wall::scene(&self.config, self.window.0 + 1, "").picture.map(|p| self.pictures.get(&p));
    }

    // ---- keys

    /// Keys that the console got: from before the devices were ours, or from
    /// one that we do not use.
    fn take_console(&mut self) {
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = sys::read(&self.console, &mut buf) {
            if self.cooked {
                // An Enter from before the terminal was raw.
                buf[..n].iter_mut().filter(|b| **b == b'\n').for_each(|b| *b = b'\r');
            }
            self.strokes.push_back(Stroke::Key(Key::raw(&buf[..n])));
        }
        self.cooked = false;
    }

    fn take_events(&mut self) {
        self.reader.take(&mut self.events);
        while let Some(e) = self.events.pop_front() {
            self.strokes.extend(self.keyboard.event(e));
        }
    }

    /// What came of a key that the input method had.
    fn deliver(&mut self, o: ime::Outcome, out: &mut Vec<Input>) {
        if !o.commit.is_empty() {
            out.push(Input::Key(Key { seq: o.seq, ..Key::raw(o.commit.as_bytes()) }));
        }
        match o.key.filter(|k| !(JAPANESE..=KANA).contains(&k.code)) {
            Some(k) => {
                self.used.retain(|c| *c != k.code);
                out.push(Input::Key(k));
            }
            None if o.commit.is_empty() => out.push(Input::Redraw),
            None => {}
        }
    }

    /// Looks for an answer of the input method. False: it has to be waited
    /// for.
    fn ime_answer(&mut self, out: &mut Vec<Input>) -> bool {
        let starting = self.ime.is_starting();
        match self.ime.answer() {
            Ok(Some(o)) => self.deliver(o, out),
            Ok(None) => return !self.ime.busy(),
            Err(o) => {
                // Nobody has asked for it yet: nothing to tell.
                if !starting || o.key.is_some() {
                    out.push(Input::Say(if starting { text::NO_IME } else { text::IME_ENDED }.into()));
                }
                self.deliver(o, out);
            }
        }
        true
    }

    fn pump(&mut self, taker: Taker, out: &mut Vec<Input>) {
        loop {
            let had = out.len();
            if !self.ime_answer(out) {
                return;
            }
            if taker != Taker::Program && out[had..].iter().any(|i| matches!(i, Input::Key(_))) {
                return;
            }
            if self.ime.busy() {
                continue; // it was only its first word
            }
            let Some(stroke) = self.strokes.pop_front().or_else(|| self.keyboard.repeated()) else { return };
            match stroke {
                Stroke::Console(n) => sys::console_show(&self.console, n),
                Stroke::Menu(seq) => return out.push(Input::Menu { seq }),
                Stroke::WithMenu(k) => return out.push(Input::WithMenu(k)),
                Stroke::Key(k) => {
                    if self.key(k, taker, out) && taker != Taker::Program {
                        return;
                    }
                }
            }
        }
    }

    /// True: somebody got the key.
    fn key(&mut self, mut k: Key, taker: Taker, out: &mut Vec<Input>) -> bool {
        if k.kind == Kind::Release {
            if let Some(i) = self.used.iter().position(|c| *c == k.code) {
                self.used.swap_remove(i);
                return false;
            }
        } else if taker != Taker::Command {
            if self.config.ime_key.is_some() && k.control() == self.config.ime_key {
                k = Key { seq: k.seq, ..Key::new(JAPANESE, 0) };
            }
            if self.ime.wants(&k) {
                self.log.note(Stage::Ime, k.seq);
                if self.used.len() < 32 && !self.used.contains(&k.code) {
                    self.used.push(k.code);
                }
                match self.ime.give(k) {
                    Ok(()) => return false, // the answer comes later
                    Err(back) => {
                        out.push(Input::Say(text::NO_IME.into()));
                        k = back;
                    }
                }
            }
        }
        if (JAPANESE..=KANA).contains(&k.code) {
            return false; // means nothing to anyone else
        }
        self.used.retain(|c| *c != k.code);
        out.push(Input::Key(k));
        true
    }
}

impl Front for Gui {
    fn prefix(&self) -> Option<u8> {
        None
    }

    fn size(&self) -> (usize, usize) {
        self.canvas.size()
    }

    fn poll(&self, read: bool, fds: &mut Vec<pollfd>) {
        fds.push(poll_for(&self.signals, POLLIN));
        fds.push(poll_for(self.pictures.fd(), POLLIN));
        fds.extend(self.ime.fd().map(|f| poll_for(f, POLLIN)));
        if read {
            fds.push(poll_for(self.reader.fd(), POLLIN));
            if self.active() {
                fds.push(poll_for(&self.console, POLLIN));
            }
        }
        if self.active() && self.screen.panel.pending() {
            fds.push(pollfd { fd: self.screen.panel.fd(), events: POLLIN, revents: 0 });
        }
    }

    fn deadline(&self) -> Option<Instant> {
        let keys = match (self.ime.busy(), self.strokes.is_empty()) {
            (true, _) => self.ime.deadline(),
            (false, false) => Some(Instant::now()),
            (false, true) => self.keyboard.deadline(),
        };
        keys.into_iter().chain(self.back).min()
    }

    fn read(&mut self, taker: Taker, out: &mut Vec<Input>) {
        for s in sys::signals(&self.signals) {
            match s {
                RELEASE => {
                    if !self.away && !self.lent {
                        self.let_go();
                    }
                    self.away = true;
                    sys::console_answer(&self.console, false);
                }
                ACQUIRE => {
                    sys::console_answer(&self.console, true);
                    self.away = false;
                    self.get_back(out);
                }
                _ => out.push(Input::Gone),
            }
        }
        if self.back.is_some_and(|t| t <= Instant::now()) {
            self.get_back(out);
        }
        self.flips();
        if let Some(wrong) = self.pictures.take() {
            out.push(Input::Redraw);
            out.extend(wrong.iter().map(|(name, e)| Input::Say(text::bad_picture(name, e))));
        }
        if self.active() {
            self.take_console();
        }
        self.take_events();
        self.pump(taker, out);
    }

    fn rest(&mut self, out: &mut Vec<Input>) {
        // A key that is still down would go on typing for the shell.
        let until = Instant::now() + LET_GO;
        self.take_events();
        while self.keyboard.anything_down() && Instant::now() < until {
            sys::poll(&mut [poll_for(self.reader.fd(), POLLIN)], Some(TRY_AGAIN));
            self.take_events();
        }
        self.keyboard.forget(); // nothing is repeated any more
        let until = Instant::now() + LET_GO;
        loop {
            self.pump(Taker::Program, out);
            match self.ime.fd().filter(|_| self.ime.busy() && Instant::now() < until) {
                Some(fd) => sys::poll(&mut [poll_for(fd, POLLIN)], Some(TRY_AGAIN)),
                None if self.ime.busy() || self.strokes.is_empty() => break,
                None => {} // after a command: the others
            }
        }
        let o = self.ime.end();
        self.deliver(o, out);
        for s in std::mem::take(&mut self.strokes) {
            if let Stroke::Key(k) = s {
                self.key(k, Taker::Command, out);
            }
        }
        out.retain(|i| matches!(i, Input::Key(_)));
        self.reader.stop();
    }

    fn ready(&mut self) -> bool {
        self.flips();
        self.active()
    }

    fn draw(&mut self, view: &View) {
        let begun = Instant::now();
        self.window.clone_from(&view.window);
        self.dress();
        if self.ime.state.composing() {
            let mut v = view.clone();
            show_composing(&mut v, &self.ime.state);
            self.canvas.draw(&v);
        } else {
            self.canvas.draw(view);
        }
        let drawn = Instant::now();
        self.screen.show(&mut self.canvas);
        self.slowest = (self.slowest.0.max(drawn - begun), self.slowest.1.max(drawn.elapsed()));
    }

    fn redraw(&mut self) {
        self.canvas.redraw();
    }

    fn wishes(&mut self, kitty: u8, _mouse: u16) {
        self.keyboard.releases = kitty & term::keys::KITTY_EVENTS != 0;
    }

    fn clipboard(&mut self, _text: &[u8]) {} // the session keeps it
    fn bell(&mut self) {}

    fn ime(&self) -> Option<&str> {
        Some(&self.ime.state.label)
    }

    fn adjust(&mut self, what: Adjust) -> Option<String> {
        let picture = self.scene().picture;
        Some(match what {
            Adjust::Bigger | Adjust::Smaller => {
                let at = SIZES.iter().position(|s| *s == self.canvas.font.size()).unwrap_or(0);
                let to = if what == Adjust::Bigger { (at + 1).min(SIZES.len() - 1) } else { at.saturating_sub(1) };
                if to != at {
                    self.canvas.font.set_size(SIZES[to]);
                    self.canvas.redraw();
                    save_size(SIZES[to], &self.config);
                }
                let (cols, rows) = self.canvas.size();
                text::font_size(SIZES[to], cols, rows - 1)
            }
            _ if picture.is_none() => text::NO_WALLPAPER.into(),
            Adjust::Wallpaper => {
                #[cfg(feature = "fault")]
                assert!(std::env::var_os("POMETERM_PANIC").is_none(), "asked for");
                self.wallpaper_on = !self.wallpaper_on;
                if self.wallpaper_on { text::WALLPAPER_ON } else { text::WALLPAPER_OFF }.into()
            }
            Adjust::Brighter | Adjust::Darker => {
                self.wallpaper_on = true;
                let suits = picture.and_then(|p| self.pictures.get(&p)).map_or(30, |p| p.2);
                let now = self.brightness(suits);
                let percent = if what == Adjust::Brighter { (now + 5).min(100) } else { now.saturating_sub(5) };
                self.chosen.insert(self.window.0, percent);
                text::brightness(percent)
            }
        })
    }

    fn lend(&mut self) -> bool {
        if !self.lent && !self.away {
            self.let_go();
        }
        self.lent = true;
        true
    }

    fn take_back(&mut self) {
        // The keys of a program that did not keep them to itself: the shell
        // on this console must not get them one day.
        while sys::read(&self.console, &mut [0; 4096]).is_ok_and(|n| n > 0) {}
        self.lent = false;
        self.back = (!self.away).then(Instant::now);
    }
}

impl Drop for Gui {
    fn drop(&mut self) {
        let c = &self.screen.counts;
        let (draw, copy) = (self.slowest.0.as_micros(), self.slowest.1.as_micros());
        self.log.remark(&format!(
            "shown {} skipped {} failed {} tints {} slowest_draw_us {draw} slowest_copy_us {copy} syn_dropped {}",
            c.shown,
            c.skipped,
            c.failed,
            self.canvas.tint_changes,
            self.reader.dropped()
        ));
        self.reader.stop();
        let _ = sys::console_switching(&self.console, None);
        let _ = sys::write(&self.console, b"\x1b[?25h");
        // The fields go after this: the old picture, then the old terminal.
    }
}

/// Puts the unfinished text at the cursor, and the candidates near it.
pub fn show_composing(view: &mut View, s: &State) {
    const fn style(fg: u32, bg: u32, attr: u16) -> Cell {
        Cell { ch: 0, fg: COLOR_RGB | fg, bg: if bg == 0 { 0 } else { COLOR_RGB | bg }, attr, width: 1 }
    }
    const CHOSEN: Cell = style(0x101408, 0x7ebeff, COMPOSED | SOLID);
    const LIST: Cell = style(0xececf2, 0x1e1c2e, SOLID);
    const PICKED: Cell = style(0xffffff, 0x3c5c8c, SOLID | BOLD);
    let (cols, rows) = (view.cols, view.rows);
    if cols < 2 || rows < 2 {
        return;
    }
    // From the cursor on, over the ends of the lines.
    let (mut x, mut y) = (view.at.0.min(cols - 1), view.at.1.min(rows - 1));
    let mut placed = Vec::new();
    let (mut caret, mut list_at) = ((x, y), (x, y));
    for (i, c) in s.preedit.char_indices().chain([(s.preedit.len(), ' ')]) {
        let w = char_width(c);
        if x + w > cols {
            (x, y) = (0, y + 1);
        }
        if i == s.caret {
            caret = (x, y);
        }
        if i == s.chosen.0 && s.chosen.0 < s.chosen.1 {
            list_at = (x, y);
        }
        if i < s.preedit.len() && w > 0 {
            placed.push((x, y, c, (s.chosen.0..s.chosen.1).contains(&i)));
            x += w;
        }
    }
    // Text that goes below the screen moves up, over what is there.
    let last = placed.last().map_or(0, |p| p.1).max(caret.1);
    let up = last.saturating_sub(rows - 1);
    for (x, y, c, chosen) in placed.into_iter().filter(|p| p.1 > up) {
        // In the colours of the place where it will be.
        let below = view.cells[(y - up) * cols + x];
        let style = if chosen { CHOSEN } else { Cell { ch: 0, attr: below.attr & SOLID | COMPOSED, width: 1, ..below } };
        view.mend(y - up, x, x + char_width(c));
        view.text(x, y - up, c.encode_utf8(&mut [0; 4]), style);
    }
    let (first, last) = (list_at.1.saturating_sub(up).max(1), last - up);
    // While a part is chosen, that is where one looks.
    view.cursor = (s.chosen.0 == s.chosen.1).then(|| Cursor { x: caret.0, y: caret.1.saturating_sub(up).max(1), shape: 0 });

    let Some(c) = &s.candidates else { return };
    let mut lines: Vec<String> = c.texts.iter().enumerate().map(|(i, t)| format!(" {} {t} ", (i + 1) % 10)).collect();
    if c.count as usize > c.texts.len() {
        lines.push(format!(" {}/{} ", c.index.unwrap_or(c.first) + 1, c.count));
    }
    let width = lines.iter().map(|l| term::text_width(l)).max().unwrap_or(0).max(12).min(cols);
    // Below, or above when there is no room; where there is more of it when
    // there is too little on both sides.
    let (below, above) = (rows - 1 - last, first - 1);
    let height = lines.len().min(below.max(above));
    let top = if height <= below { last + 1 } else { first - height };
    let left = list_at.0.min(cols - width);
    // The one that is picked stays in sight.
    let picked = c.index.and_then(|i| i.checked_sub(c.first)).map(|i| i as usize);
    let skip = picked.map_or(0, |p| (p + 1).saturating_sub(height));
    for (i, line) in lines.iter().enumerate().skip(skip).take(height) {
        let (y, style) = (top + i - skip, if picked == Some(i) { PICKED } else { LIST });
        view.mend(y, left, left + width);
        view.fill(y, left, left + width, style);
        let mut x = left;
        for c in line.chars() {
            if x + char_width(c) > left + width {
                break;
            }
            x = view.text(x, y, c.encode_utf8(&mut [0; 4]), style);
        }
    }
}
