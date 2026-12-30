// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! One terminal: takes a program's output and keeps the screen.

use crate::cell::*;
use crate::keys::KeyModes;
use crate::parser::{Action, Parser, MAX_PARAMS};

/// Where the lines go that leave the top of the main screen.
pub trait History {
    fn push(&mut self, line: &[Cell], wrapped: bool, clusters: &[Cluster]);
    /// Takes the newest line back; `add` gives the index of a cluster.
    fn pop(&mut self, line: &mut Vec<Cell>, add: &mut dyn FnMut(Cluster) -> u32) -> Option<bool>;
    fn clear(&mut self);
}

/// No history (tests, tools).
impl History for () {
    fn push(&mut self, _: &[Cell], _: bool, _: &[Cluster]) {}
    fn pop(&mut self, _: &mut Vec<Cell>, _: &mut dyn FnMut(Cluster) -> u32) -> Option<bool> {
        None
    }
    fn clear(&mut self) {}
}

#[derive(Clone)]
pub struct Line {
    /// At least as many as the columns: a narrower screen keeps the rest.
    cells: Vec<Cell>,
    /// Cells from here on are plain blanks.
    len: usize,
    /// Goes on in the next line.
    wrapped: bool,
    clusters: bool,
    stamp: u64,
}

impl Line {
    fn new(cols: usize) -> Line {
        Line { cells: vec![Cell::BLANK; cols], len: 0, wrapped: false, clusters: false, stamp: 0 }
    }
    fn fill(&mut self, from: usize, to: usize, bg: u32) {
        let to = to.min(self.cells.len());
        if bg == 0 {
            let end = to.min(self.len);
            if from < end {
                self.cells[from..end].fill(Cell::BLANK);
            }
            if to >= self.len {
                self.len = self.len.min(from);
            }
        } else if from < to {
            self.cells[from..to].fill(Cell::blank(bg));
            self.len = self.len.max(to);
        }
    }
    /// No wide character may lie across x - 1 and x.
    fn split(&mut self, x: usize) {
        if x > 0 && x < self.cells.len() && self.cells[x].width == 0 {
            self.cells[x - 1] = Cell::blank(self.cells[x - 1].bg);
            self.cells[x] = Cell::blank(self.cells[x].bg);
        }
    }
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }
    pub fn wrapped(&self) -> bool {
        self.wrapped
    }
    pub fn stamp(&self) -> u64 {
        self.stamp
    }
    pub fn has_clusters(&self) -> bool {
        self.clusters
    }
}

struct Screen {
    lines: Vec<Line>,
    /// The line of each row: scrolling moves these only.
    order: Vec<u16>,
}

impl Screen {
    fn new(cols: usize, rows: usize) -> Screen {
        Screen { lines: vec![Line::new(cols); rows], order: (0..rows as u16).collect() }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Pen {
    fg: u32,
    bg: u32,
    attr: u16,
}

#[derive(Clone, Copy, Default)]
struct Saved {
    cx: usize,
    cy: usize,
    wrap_next: bool,
    pen: Pen,
    origin: bool,
    graphics: [bool; 2],
    shift: usize,
}

/// What a program asked for besides the picture. Taken by the owner.
#[derive(Default)]
pub struct Events {
    /// Answers for the program, whole sequences.
    pub reply: Vec<u8>,
    pub bell: bool,
    /// OSC 52: text for the clipboard.
    pub clipboard: Option<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cursor {
    pub x: usize,
    pub y: usize,
    pub visible: bool,
    /// DECSCUSR: 0 default, 1-2 block, 3-4 underline, 5-6 bar.
    pub shape: u8,
}

const MAX_KITTY: usize = 16;
const MAX_REPLY: usize = 64 * 1024;

pub struct Vt<H: History> {
    cols: usize,
    rows: usize,
    screen: [Screen; 2],
    alt: usize, // 0 main, 1 alternate
    cx: usize,
    cy: usize,
    /// The last column was written: the next character wraps first.
    wrap_next: bool,
    pen: Pen,
    top: usize,
    bot: usize,
    saved: [Saved; 2],
    /// The main screen's row while the alternate one is shown.
    main_row: usize,
    tabs: Vec<bool>,
    graphics: [bool; 2],
    shift: usize,
    clusters: Vec<Cluster>,
    cluster_limit: usize,
    last_char: u32,
    stamp: u64,
    parser: Parser,
    utf8: u32,
    utf8_left: u8,
    utf8_min: u32,

    origin: bool,
    autowrap: bool,
    insert: bool,
    newline: bool,
    cursor_app: bool,
    cursor_visible: bool,
    cursor_shape: u8,
    pub mouse: u16,
    pub mouse_sgr: bool,
    pub focus: bool,
    pub paste: bool,
    /// DEC 2026: the program is in the middle of a picture.
    pub sync: bool,
    kitty: [Vec<u8>; 2],
    pub title: String,
    pub events: Events,
    pub history: H,
}

impl<H: History> Vt<H> {
    pub fn new(cols: usize, rows: usize, history: H) -> Vt<H> {
        let (cols, rows) = clamp_size(cols, rows);
        Vt {
            cols,
            rows,
            screen: [Screen::new(cols, rows), Screen::new(cols, rows)],
            alt: 0,
            cx: 0,
            cy: 0,
            wrap_next: false,
            pen: Pen::default(),
            top: 0,
            bot: rows - 1,
            saved: [Saved::default(); 2],
            main_row: 0,
            tabs: default_tabs(),
            graphics: [false; 2],
            shift: 0,
            clusters: Vec::new(),
            cluster_limit: 1024,
            last_char: 0,
            stamp: 1,
            parser: Parser::default(),
            utf8: 0,
            utf8_left: 0,
            utf8_min: 0,
            origin: false,
            autowrap: true,
            insert: false,
            newline: false,
            cursor_app: false,
            cursor_visible: true,
            cursor_shape: 0,
            mouse: 0,
            mouse_sgr: false,
            focus: false,
            paste: false,
            sync: false,
            kitty: [vec![0], vec![0]],
            title: String::new(),
            events: Events::default(),
            history,
        }
    }

    pub fn cols(&self) -> usize {
        self.cols
    }
    pub fn rows(&self) -> usize {
        self.rows
    }
    pub fn alternate(&self) -> bool {
        self.alt == 1
    }
    pub fn line(&self, row: usize) -> &Line {
        let s = &self.screen[self.alt];
        &s.lines[s.order[row] as usize]
    }
    /// Which line is in this row; with its stamp, tells whether the row is
    /// the one seen before.
    pub fn line_id(&self, row: usize) -> u32 {
        (self.alt as u32) << 16 | self.screen[self.alt].order[row] as u32
    }
    /// Changes from here on get a new stamp.
    pub fn next_stamp(&mut self) {
        self.stamp += 1;
    }
    pub fn clusters(&self) -> &[Cluster] {
        &self.clusters
    }
    pub fn cursor(&self) -> Cursor {
        Cursor { x: self.cx, y: self.cy, visible: self.cursor_visible, shape: self.cursor_shape }
    }
    pub fn key_modes(&self) -> KeyModes {
        KeyModes { kitty: self.kitty_flags(), cursor_app: self.cursor_app }
    }
    fn kitty_flags(&self) -> u8 {
        self.kitty[self.alt].last().copied().unwrap_or(0)
    }
    pub fn row_text(&self, row: usize) -> String {
        let mut s = String::new();
        for c in &self.line(row).cells[..self.cols] {
            push_text(&mut s, c, &self.clusters);
        }
        s
    }

    fn line_mut(&mut self, row: usize) -> &mut Line {
        let s = &mut self.screen[self.alt];
        let l = &mut s.lines[s.order[row] as usize];
        l.stamp = self.stamp;
        l
    }

    /// Takes output. Stops behind the end of a synchronized update, so that
    /// the owner can show the finished picture; returns how much was taken.
    pub fn feed(&mut self, data: &[u8]) -> usize {
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            if self.parser.ground() && b >= 0x20 && b != 0x7f {
                if b < 0x80 && self.utf8_left == 0 {
                    let n = data[i..].iter().position(|c| !(0x20..0x7f).contains(c)).unwrap_or(data.len() - i);
                    self.ascii(&data[i..i + n]);
                    i += n;
                    continue;
                }
                self.utf8_byte(b);
                i += 1;
                continue;
            }
            if self.utf8_left != 0 {
                self.utf8_left = 0;
                self.put(0xfffd);
            }
            i += 1;
            match self.parser.byte(b) {
                Action::None => {}
                Action::Control(c) => self.control(c),
                Action::Esc { inter, last } => self.escape(inter, last),
                Action::Csi(last) => {
                    let sync = self.sync;
                    self.csi(last);
                    if sync && !self.sync {
                        break;
                    }
                }
                Action::Osc => self.osc(),
                Action::Dcs => self.dcs(),
            }
        }
        i
    }

    fn utf8_byte(&mut self, b: u8) {
        if self.utf8_left > 0 {
            if b & 0xc0 == 0x80 {
                let v = self.utf8 << 6 | (b & 0x3f) as u32;
                self.utf8 = v;
                self.utf8_left -= 1;
                // Overlong forms, surrogates and too large values end at the
                // second byte already.
                let shift = 6 * self.utf8_left as u32;
                let (low, high) = (v << shift, (v << shift) | ((1 << shift) - 1));
                if high < self.utf8_min || low > 0x10ffff || (low >= 0xd800 && high <= 0xdfff) {
                    self.utf8_left = 0;
                    self.put(0xfffd);
                    self.put(0xfffd);
                } else if self.utf8_left == 0 {
                    self.put(v);
                }
                return;
            }
            self.utf8_left = 0;
            self.put(0xfffd);
        }
        (self.utf8, self.utf8_left, self.utf8_min) = match b {
            0..=0x7f => return self.ascii(&[b]),
            0xc2..=0xdf => ((b & 0x1f) as u32, 1, 0x80),
            0xe0..=0xef => ((b & 0x0f) as u32, 2, 0x800),
            0xf0..=0xf4 => ((b & 0x07) as u32, 3, 0x10000),
            _ => return self.put(0xfffd),
        };
    }

    fn ascii(&mut self, mut s: &[u8]) {
        if self.graphics[self.shift] || self.insert {
            for &b in s {
                self.put(b as u32);
            }
            return;
        }
        if let Some(&b) = s.last() {
            self.last_char = b as u32;
        }
        while !s.is_empty() {
            self.wrap_if_due();
            let n = s.len().min(self.cols - self.cx);
            let (cx, pen, cols) = (self.cx, self.pen, self.cols);
            let l = self.line_mut(self.cy);
            l.split(cx);
            l.split(cx + n);
            for (c, &b) in l.cells[cx..cx + n].iter_mut().zip(s) {
                *c = Cell { ch: b as u32, fg: pen.fg, bg: pen.bg, attr: pen.attr, width: 1 };
            }
            l.len = l.len.max(cx + n);
            self.cx += n;
            if self.cx == cols {
                self.cx = cols - 1;
                self.wrap_next = true;
                if !self.autowrap && s.len() > n {
                    // Without wrapping the last column takes the rest.
                    s = &s[s.len() - 1..];
                    continue;
                }
            }
            s = &s[n..];
        }
    }

    fn wrap_if_due(&mut self) {
        if std::mem::take(&mut self.wrap_next) && self.autowrap {
            self.line_mut(self.cy).wrapped = true;
            self.cx = 0;
            self.index();
        }
    }

    /// The cell that a combining character joins.
    fn previous(&self) -> Option<usize> {
        let mut x = if self.wrap_next { self.cx } else { self.cx.checked_sub(1)? };
        let cells = &self.line(self.cy).cells;
        if cells[x].width == 0 {
            x = x.checked_sub(1)?;
        }
        (cells[x].ch != 0).then_some(x)
    }

    /// Joins c to the character before the cursor when it belongs there.
    fn join(&mut self, c: char) -> bool {
        let Some(x) = self.previous() else { return char_width(c) == 0 };
        let cell = self.line(self.cy).cells[x];
        let one = [cell.ch];
        let have: &[u32] = match cell.cluster() {
            Some(i) => self.clusters.get(i).map_or(&[], |k| k.chars()),
            None => &one,
        };
        let Some(width) = join_width(have, cell.width, c) else { return false };
        if width > cell.width && x + 1 >= self.cols {
            // No room to widen. Kept narrow, it would be wide again wherever
            // it is drawn next.
            return char_width(c) == 0;
        }
        if have.len() == CLUSTER_MAX {
            return true;
        }
        let mut chars = have.to_vec();
        chars.push(c as u32);
        let index = self.add_cluster(Cluster::new(&chars));
        let cols = self.cols;
        let l = self.line_mut(self.cy);
        l.clusters = true;
        l.cells[x].ch = CLUSTER | index;
        if width > cell.width {
            l.split(x + 2);
            l.cells[x].width = 2;
            l.cells[x + 1] = Cell { ch: 0, width: 0, ..cell };
            l.len = l.len.max(x + 2);
            if x + 2 < cols {
                self.cx = x + 2;
            } else {
                self.cx = cols - 1;
                self.wrap_next = true;
            }
        }
        true
    }

    fn add_cluster(&mut self, c: Cluster) -> u32 {
        if self.clusters.len() >= self.cluster_limit {
            self.sweep_clusters();
        }
        self.clusters.push(c);
        self.clusters.len() as u32 - 1
    }

    /// Drops the clusters that no cell uses.
    fn sweep_clusters(&mut self) {
        let old = std::mem::take(&mut self.clusters);
        for l in self.screen.iter_mut().flat_map(|s| &mut s.lines).filter(|l| l.clusters) {
            l.clusters = false;
            for c in &mut l.cells {
                if let Some(i) = c.cluster() {
                    c.ch = CLUSTER | self.clusters.len() as u32;
                    self.clusters.push(old[i]);
                    l.clusters = true;
                }
            }
        }
        self.cluster_limit = (self.clusters.len() * 2).max(1024);
    }

    fn put(&mut self, cp: u32) {
        let cp = if cp < 0x80 && self.graphics[self.shift] { line_drawing(cp as u8) } else { cp };
        let c = char::from_u32(cp).unwrap_or('\u{fffd}');
        if (0x80..0xa0).contains(&cp) {
            return;
        }
        let width = char_width(c);
        if (width == 0 || cp == 0x200d || cp >= 0x1f000 || self.after_joiner()) && self.join(c) {
            return;
        }
        if width == 0 {
            return;
        }
        self.last_char = cp;
        self.wrap_if_due();
        if width == 2 && self.cx + 1 == self.cols {
            if self.autowrap {
                self.wrap_next = true;
                self.wrap_if_due();
            } else {
                self.cx -= 1;
            }
        }
        let (cx, pen, cols) = (self.cx, self.pen, self.cols);
        if self.insert {
            self.insert_cells(width);
        }
        let l = self.line_mut(self.cy);
        l.split(cx);
        l.split(cx + width);
        let cell = Cell { ch: c as u32, fg: pen.fg, bg: pen.bg, attr: pen.attr, width: width as u8 };
        l.cells[cx] = cell;
        if width == 2 {
            l.cells[cx + 1] = Cell { ch: 0, width: 0, ..cell };
        }
        l.len = l.len.max(cx + width);
        self.cx += width;
        if self.cx >= cols {
            self.cx = cols - 1;
            self.wrap_next = true;
        }
    }

    fn after_joiner(&self) -> bool {
        self.previous().and_then(|x| self.line(self.cy).cells[x].cluster()).is_some_and(|i| {
            self.clusters.get(i).and_then(|k| k.chars().last()) == Some(&0x200d)
        })
    }

    fn control(&mut self, c: u8) {
        match c {
            7 => self.events.bell = true,
            8 => {
                self.cx = self.cx.saturating_sub(1);
                self.wrap_next = false;
            }
            9 => self.tab(1),
            10..=12 => {
                self.index();
                if self.newline {
                    self.cx = 0;
                }
                self.wrap_next = false;
            }
            13 => {
                self.cx = 0;
                self.wrap_next = false;
            }
            14 => self.shift = 1,
            15 => self.shift = 0,
            _ => {}
        }
    }

    fn tab(&mut self, n: u32) {
        for _ in 0..n.min(MAX_COLS as u32) {
            let next = (self.cx + 1..self.cols).find(|&x| self.tabs[x]);
            // In a full line a tab does not take the wrap away.
            self.cx = next.unwrap_or(self.cols - 1);
        }
    }
    fn tab_back(&mut self, n: u32) {
        for _ in 0..n.min(MAX_COLS as u32) {
            self.cx = (0..self.cx).rev().find(|&x| self.tabs[x]).unwrap_or(0);
        }
        self.wrap_next = false;
    }

    /// Down one line, scrolling at the bottom margin.
    fn index(&mut self) {
        if self.cy == self.bot {
            self.scroll_up(self.top, 1, true);
        } else if self.cy + 1 < self.rows {
            self.cy += 1;
        }
    }
    fn reverse_index(&mut self) {
        if self.cy == self.top {
            self.scroll_down(self.top, 1);
        } else {
            self.cy = self.cy.saturating_sub(1);
        }
        self.wrap_next = false;
    }

    /// Rows top..=bot move up by n; blank ones come in at the bottom.
    fn scroll_up(&mut self, top: usize, n: usize, keep: bool) {
        let n = n.min(self.bot + 1 - top);
        let s = &mut self.screen[self.alt];
        if keep && top == 0 && self.alt == 0 {
            for &i in &s.order[..n] {
                let l = &s.lines[i as usize];
                self.history.push(&l.cells[..l.len], l.wrapped, &self.clusters);
            }
        }
        s.order[top..=self.bot].rotate_left(n);
        self.clear_rows(self.bot + 1 - n, self.bot + 1);
    }
    fn scroll_down(&mut self, top: usize, n: usize) {
        let n = n.min(self.bot + 1 - top);
        self.screen[self.alt].order[top..=self.bot].rotate_right(n);
        self.clear_rows(top, top + n);
    }
    fn clear_rows(&mut self, from: usize, to: usize) {
        let bg = self.pen.bg;
        for r in from..to {
            let l = self.line_mut(r);
            l.fill(0, usize::MAX, bg);
            l.wrapped = false;
            l.clusters = false;
        }
    }
    /// Erases from..to of the cursor's row; a whole tail takes the hidden
    /// part along.
    fn erase_cells(&mut self, from: usize, to: usize) {
        let (bg, cols) = (self.pen.bg, self.cols);
        let l = self.line_mut(self.cy);
        l.split(from);
        l.split(to);
        if to >= cols {
            l.fill(from, usize::MAX, bg);
            l.wrapped = false;
        } else {
            l.fill(from, to, bg);
        }
    }

    /// The part right of the screen would no longer fit what is shown.
    fn cut_hidden(&mut self) {
        let cols = self.cols;
        let l = self.line_mut(self.cy);
        l.split(cols);
        l.fill(cols, usize::MAX, 0);
    }
    fn insert_cells(&mut self, n: usize) {
        self.cut_hidden();
        let (cx, cols, bg) = (self.cx, self.cols, self.pen.bg);
        let n = n.min(cols - cx);
        let l = self.line_mut(self.cy);
        l.split(cx);
        l.split(cols - n);
        l.cells.copy_within(cx..cols - n, cx + n);
        l.len = if l.len > cx { (l.len + n).min(cols) } else { l.len };
        l.cells[cx..cx + n].fill(Cell::blank(bg));
        l.len = l.len.max(if bg == 0 { 0 } else { cx + n });
    }
    fn delete_cells(&mut self, n: usize) {
        self.cut_hidden();
        let (cx, cols, bg) = (self.cx, self.cols, self.pen.bg);
        let n = n.min(cols - cx);
        let l = self.line_mut(self.cy);
        l.split(cx);
        l.split(cx + n);
        l.cells.copy_within(cx + n..cols, cx);
        l.cells[cols - n..cols].fill(Cell::blank(bg));
        if bg != 0 {
            l.len = cols;
        }
    }

    fn move_to(&mut self, x: usize, y: usize) {
        self.cx = x.min(self.cols - 1);
        self.cy = y.min(self.rows - 1);
        self.wrap_next = false;
    }
    /// Absolute row of the program's row (from 0) under DECOM.
    fn place(&mut self, x: usize, y: usize) {
        if self.origin {
            self.move_to(x, (self.top + y).min(self.bot));
        } else {
            self.move_to(x, y);
        }
    }

    fn save(&mut self) {
        self.saved[self.alt] = Saved {
            cx: self.cx,
            cy: self.cy,
            wrap_next: self.wrap_next,
            pen: self.pen,
            origin: self.origin,
            graphics: self.graphics,
            shift: self.shift,
        };
    }
    fn restore(&mut self) {
        let s = self.saved[self.alt];
        self.move_to(s.cx, s.cy);
        self.wrap_next = s.wrap_next && self.cx == self.cols - 1;
        self.pen = s.pen;
        self.origin = s.origin;
        self.graphics = s.graphics;
        self.shift = s.shift;
    }

    fn switch_screen(&mut self, alt: bool, cursor: bool) {
        if alt == (self.alt == 1) {
            return;
        }
        if alt {
            self.main_row = self.cy;
            if cursor {
                self.save();
            }
        }
        self.alt = alt as usize;
        // The rows may be the same ones as before: they need a new stamp.
        for r in 0..self.rows {
            self.line_mut(r);
        }
        if alt {
            self.clear_rows(0, self.rows);
        } else if cursor {
            self.restore();
        }
        self.wrap_next &= !alt;
    }

    fn escape(&mut self, inter: u8, last: u8) {
        match (inter, last) {
            (0, b'7') => self.save(),
            (0, b'8') => self.restore(),
            (0, b'D') => {
                self.index();
                self.wrap_next = false;
            }
            (0, b'E') => {
                self.index();
                self.cx = 0;
                self.wrap_next = false;
            }
            (0, b'H') => self.tabs[self.cx] = true,
            (0, b'M') => self.reverse_index(),
            (0, b'c') => self.reset(),
            (b'(', _) => self.graphics[0] = last == b'0',
            (b')', _) => self.graphics[1] = last == b'0',
            (b'#', b'8') => {
                (self.top, self.bot) = (0, self.rows - 1);
                self.move_to(0, 0);
                for r in 0..self.rows {
                    let cols = self.cols;
                    let l = self.line_mut(r);
                    l.split(cols);
                    l.cells[..cols].fill(Cell { ch: 'E' as u32, ..Cell::BLANK });
                    l.len = l.len.max(cols);
                }
            }
            _ => {}
        }
    }

    fn soft_reset(&mut self) {
        self.pen = Pen::default();
        (self.top, self.bot) = (0, self.rows - 1);
        self.origin = false;
        self.autowrap = true;
        self.insert = false;
        self.cursor_app = false;
        self.cursor_visible = true;
        self.cursor_shape = 0;
        self.graphics = [false; 2];
        self.shift = 0;
        self.saved = [Saved::default(); 2];
        self.kitty = [vec![0], vec![0]];
    }
    fn reset(&mut self) {
        self.switch_screen(false, false);
        self.soft_reset();
        self.newline = false;
        self.mouse = 0;
        self.mouse_sgr = false;
        self.focus = false;
        self.paste = false;
        self.sync = false;
        self.tabs = default_tabs();
        self.clear_rows(0, self.rows);
        self.move_to(0, 0);
    }

    fn reply(&mut self, s: &str) {
        // A program that asks and never reads gets no more answers.
        if self.events.reply.len() < MAX_REPLY {
            self.events.reply.extend(s.bytes());
        }
    }

    fn csi(&mut self, last: u8) {
        let p = |i, d| self.parser.arg(i, d);
        let n = p(0, 1) as usize;
        let one = p(0, 1);
        match (self.parser.prefix, self.parser.inter_byte(), last) {
            (0, 0, b'@') => {
                self.insert_cells(n);
                self.wrap_next = false;
            }
            (0, 0, b'A') => {
                let limit = if self.cy >= self.top { self.top } else { 0 };
                self.move_to(self.cx, self.cy.saturating_sub(n).max(limit));
            }
            (0, 0, b'B' | b'e') => {
                let limit = if self.cy <= self.bot { self.bot } else { self.rows - 1 };
                self.move_to(self.cx, (self.cy + n).min(limit));
            }
            (0, 0, b'C' | b'a') => self.move_to(self.cx + n, self.cy),
            (0, 0, b'D') => self.move_to(self.cx.saturating_sub(n), self.cy),
            (0, 0, b'E') => {
                let limit = if self.cy <= self.bot { self.bot } else { self.rows - 1 };
                self.move_to(0, (self.cy + n).min(limit));
            }
            (0, 0, b'F') => {
                let limit = if self.cy >= self.top { self.top } else { 0 };
                self.move_to(0, self.cy.saturating_sub(n).max(limit));
            }
            (0, 0, b'G' | b'`') => self.move_to(n - 1, self.cy),
            (0, 0, b'H' | b'f') => {
                let x = p(1, 1) as usize - 1;
                self.place(x, n - 1);
            }
            (0, 0, b'd') => self.place(self.cx, n - 1),
            (0, 0, b'I') => self.tab(one),
            (0, 0, b'Z') => self.tab_back(one),
            (0 | b'?', 0, b'J') => self.erase_display(p(0, 0)),
            (0 | b'?', 0, b'K') => {
                match p(0, 0) {
                    0 => self.erase_cells(self.cx, self.cols),
                    1 => self.erase_cells(0, self.cx + 1),
                    2 => self.erase_cells(0, self.cols),
                    _ => {}
                }
                self.wrap_next = false;
            }
            (0, 0, b'L') if self.cy >= self.top && self.cy <= self.bot => {
                self.scroll_down(self.cy, n);
                self.move_to(0, self.cy);
            }
            (0, 0, b'M') if self.cy >= self.top && self.cy <= self.bot => {
                self.scroll_up(self.cy, n, false);
                self.move_to(0, self.cy);
            }
            (0, 0, b'P') => {
                self.delete_cells(n);
                self.wrap_next = false;
            }
            (0, 0, b'S') => self.scroll_up(self.top, n, true),
            (0, 0, b'T') if self.parser.count <= 1 => self.scroll_down(self.top, n),
            (0, 0, b'X') => {
                self.erase_cells(self.cx, (self.cx + n).min(self.cols));
                self.wrap_next = false;
            }
            (0, 0, b'b') if self.last_char != 0 => {
                for _ in 0..n.min(self.cols * self.rows) {
                    self.put(self.last_char);
                }
            }
            (0, 0, b'c') if p(0, 0) == 0 => self.reply("\x1b[?62;22;52c"),
            (b'>', 0, b'c') if p(0, 0) == 0 => self.reply("\x1b[>1;279;0c"),
            (b'=', 0, b'c') if p(0, 0) == 0 => self.reply("\x1bP!|00000000\x1b\\"),
            (b'>', 0, b'q') if p(0, 0) == 0 => {
                self.reply(concat!("\x1bP>|pometerm ", env!("CARGO_PKG_VERSION"), "\x1b\\"));
            }
            (0, 0, b'g') => match p(0, 0) {
                0 => self.tabs[self.cx] = false,
                3 => self.tabs.fill(false),
                _ => {}
            },
            (0, 0, b'h' | b'l') => {
                for i in 0..self.parser.count {
                    match self.parser.arg(i, 0) {
                        4 => self.insert = last == b'h',
                        20 => self.newline = last == b'h',
                        _ => {}
                    }
                }
            }
            (b'?', 0, b'h' | b'l') => {
                for i in 0..self.parser.count {
                    let mode = self.parser.arg(i, 0);
                    self.set_mode(mode, last == b'h');
                }
            }
            (b'?' | 0, b'$', b'p') => self.report_mode(p(0, 0)),
            (0, 0, b'm') => self.sgr(),
            (0, 0, b'n') => match p(0, 0) {
                5 => self.reply("\x1b[0n"),
                6 => self.report_cursor(""),
                _ => {}
            },
            (b'?', 0, b'n') => match p(0, 0) {
                6 => self.report_cursor("?"),
                996 => self.reply("\x1b[?997;1n"),
                _ => {}
            },
            (0, 0, b'r') => {
                let bot = (p(1, self.rows as u32) as usize).min(self.rows);
                if n < bot {
                    (self.top, self.bot) = (n - 1, bot - 1);
                    self.place(0, 0);
                }
            }
            (0, 0, b's') => self.save(),
            (0, 0, b'u') => self.restore(),
            (0, 0, b't') if p(0, 0) == 18 => {
                let s = format!("\x1b[8;{};{}t", self.rows, self.cols);
                self.reply(&s);
            }
            (0, b'!', b'p') => self.soft_reset(),
            (0, b' ', b'q') => self.cursor_shape = p(0, 0).min(6) as u8,
            (b'?', 0, b'u') => {
                let s = format!("\x1b[?{}u", self.kitty_flags());
                self.reply(&s);
            }
            (b'>', 0, b'u') => {
                let stack = &mut self.kitty[self.alt];
                if stack.len() == MAX_KITTY {
                    stack.remove(1);
                }
                stack.push(p(0, 0) as u8 & 31);
            }
            (b'<', 0, b'u') => {
                let stack = &mut self.kitty[self.alt];
                let left = stack.len().saturating_sub(n);
                stack.truncate(left.max(1));
                if left == 0 {
                    stack[0] = 0;
                }
            }
            (b'=', 0, b'u') => {
                let flags = p(0, 0) as u8 & 31;
                let mode = p(1, 1);
                if let Some(f) = self.kitty[self.alt].last_mut() {
                    match mode {
                        1 => *f = flags,
                        2 => *f |= flags,
                        3 => *f &= !flags,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn report_cursor(&mut self, mark: &str) {
        let y = if self.origin { self.cy.saturating_sub(self.top) } else { self.cy };
        let s = format!("\x1b[{mark}{};{}R", y + 1, self.cx + 1);
        self.reply(&s);
    }

    fn erase_display(&mut self, what: u32) {
        match what {
            0 => {
                self.erase_cells(self.cx, self.cols);
                self.clear_rows(self.cy + 1, self.rows);
            }
            1 => {
                self.clear_rows(0, self.cy);
                self.erase_cells(0, self.cx + 1);
            }
            2 => self.clear_rows(0, self.rows),
            3 => self.history.clear(),
            _ => return,
        }
        self.wrap_next = false;
    }

    fn set_mode(&mut self, mode: u32, on: bool) {
        match mode {
            1 => self.cursor_app = on,
            6 => {
                self.origin = on;
                self.place(0, 0);
            }
            7 => self.autowrap = on,
            25 => self.cursor_visible = on,
            9 | 1000 | 1002 | 1003 => self.mouse = if on { mode as u16 } else { 0 },
            1004 => self.focus = on,
            1006 => self.mouse_sgr = on,
            47 | 1047 => self.switch_screen(on, false),
            1048 if on => self.save(),
            1048 => self.restore(),
            1049 => self.switch_screen(on, true),
            2004 => self.paste = on,
            2026 => self.sync = on,
            _ => {}
        }
    }

    fn report_mode(&mut self, mode: u32) {
        let on = if self.parser.prefix == b'?' {
            match mode {
                1 => Some(self.cursor_app),
                6 => Some(self.origin),
                7 => Some(self.autowrap),
                25 => Some(self.cursor_visible),
                9 | 1000 | 1002 | 1003 => Some(self.mouse as u32 == mode),
                1004 => Some(self.focus),
                1006 => Some(self.mouse_sgr),
                47 | 1047 | 1049 => Some(self.alt == 1),
                2004 => Some(self.paste),
                2026 => Some(self.sync),
                _ => None,
            }
        } else {
            match mode {
                4 => Some(self.insert),
                20 => Some(self.newline),
                _ => None,
            }
        };
        let mark = if self.parser.prefix == b'?' { "?" } else { "" };
        let s = format!("\x1b[{mark}{mode};{}$y", on.map_or(0, |o| if o { 1 } else { 2 }));
        self.reply(&s);
    }

    /// A colour at params[i] (38, 48 or 58): the value, and the parameters
    /// it took.
    fn color(&self, i: usize) -> (Option<u32>, usize) {
        let ps = &self.parser.params;
        let end = self.parser.count;
        let subs = (i + 1..end).take_while(|&k| ps[k].sub).count();
        let get = |k: usize| if k < end { ps[k].value } else { 0 };
        let rgb = |k: usize| COLOR_RGB | (get(k) & 255) << 16 | (get(k + 1) & 255) << 8 | (get(k + 2) & 255);
        if subs > 0 {
            let value = match get(i + 1) {
                5 if subs >= 2 => Some(COLOR_INDEX | (get(i + 2) & 255)),
                2 if subs >= 5 => Some(rgb(i + 3)),
                2 if subs >= 4 => Some(rgb(i + 2)),
                _ => None,
            };
            return (value, subs);
        }
        match get(i + 1) {
            5 if i + 2 < end => (Some(COLOR_INDEX | (get(i + 2) & 255)), 2),
            2 if i + 4 < end => (Some(rgb(i + 2)), 4),
            _ => (None, end - i - 1),
        }
    }

    fn sgr(&mut self) {
        if self.parser.count == 0 {
            self.pen = Pen::default();
        }
        let mut i = 0;
        while i < self.parser.count.min(MAX_PARAMS) {
            let v = self.parser.params[i].value;
            let subs = (i + 1..self.parser.count).take_while(|&k| self.parser.params[k].sub).count();
            let mut taken = subs;
            let pen = &mut self.pen;
            match v {
                0 => *pen = Pen::default(),
                1 => pen.attr |= BOLD,
                2 => pen.attr |= DIM,
                3 => pen.attr |= ITALIC,
                4 if subs > 0 && self.parser.params[i + 1].value == 0 => pen.attr &= !UNDERLINE,
                4 | 21 => pen.attr |= UNDERLINE,
                5 | 6 => pen.attr |= BLINK,
                7 => pen.attr |= REVERSE,
                8 => pen.attr |= HIDDEN,
                9 => pen.attr |= STRIKE,
                22 => pen.attr &= !(BOLD | DIM),
                23 => pen.attr &= !ITALIC,
                24 => pen.attr &= !UNDERLINE,
                25 => pen.attr &= !BLINK,
                27 => pen.attr &= !REVERSE,
                28 => pen.attr &= !HIDDEN,
                29 => pen.attr &= !STRIKE,
                30..=37 => pen.fg = COLOR_INDEX | (v - 30),
                39 => pen.fg = 0,
                40..=47 => pen.bg = COLOR_INDEX | (v - 40),
                49 => pen.bg = 0,
                90..=97 => pen.fg = COLOR_INDEX | (v - 90 + 8),
                100..=107 => pen.bg = COLOR_INDEX | (v - 100 + 8),
                38 | 48 | 58 => {
                    let (c, n) = self.color(i);
                    taken = n;
                    if let Some(c) = c {
                        match v {
                            38 => self.pen.fg = c,
                            48 => self.pen.bg = c,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            i += 1 + taken;
        }
    }

    fn osc(&mut self) {
        let s = std::mem::take(&mut self.parser.string);
        let split = s.iter().position(|&b| b == b';').unwrap_or(s.len());
        let rest = s.get(split + 1..).unwrap_or(&[]);
        match &s[..split] {
            b"0" | b"2" => {
                self.title = String::from_utf8_lossy(rest).chars().filter(|c| !c.is_control()).take(200).collect();
            }
            // Notifications mark the window like a bell. OSC 9;4 is a progress bar.
            b"9" if !rest.starts_with(b"4;") => self.events.bell = true,
            b"777" => self.events.bell = true,
            b"10" if rest == b"?" => self.reply("\x1b]10;rgb:ecec/ecec/f2f2\x1b\\"),
            b"11" if rest == b"?" => self.reply("\x1b]11;rgb:0a0a/0808/1414\x1b\\"),
            b"52" => {
                // Reading the clipboard is not given to programs.
                let data = rest.iter().position(|&b| b == b';').map_or(&[][..], |i| &rest[i + 1..]);
                if data != b"?" {
                    if let Some(text) = base64(data) {
                        self.events.clipboard = Some(text);
                    }
                }
            }
            _ => {}
        }
    }

    fn dcs(&mut self) {
        let s = std::mem::take(&mut self.parser.string);
        if s.starts_with(b"+q") {
            self.reply("\x1bP0+r\x1b\\");
        } else if s == b"$q q" {
            let r = format!("\x1bP1$r{} q\x1b\\", self.cursor_shape);
            self.reply(&r);
        } else if s.starts_with(b"$q") {
            self.reply("\x1bP0$r\x1b\\");
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = clamp_size(cols, rows);
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        // Main: what does not fit goes to the history, and comes back.
        let old_y = if self.alt == 0 { self.cy } else { self.main_row };
        let mut main_y = old_y;
        let s = &mut self.screen[0];
        while s.order.len() > rows {
            let last = s.order.len() - 1;
            if last > main_y && s.lines[s.order[last] as usize].len == 0 {
                s.order.pop();
            } else if main_y > 0 {
                let l = &s.lines[s.order.remove(0) as usize];
                self.history.push(&l.cells[..l.len], l.wrapped, &self.clusters);
                main_y -= 1;
            } else {
                s.order.pop();
            }
        }
        compact(s);
        let mut pulled = Vec::new();
        while s.order.len() + pulled.len() < rows {
            let mut l = Line::new(0);
            let clusters = &mut self.clusters;
            let mut any = false;
            let Some(wrapped) = self.history.pop(&mut l.cells, &mut |c| {
                clusters.push(c);
                any = true;
                clusters.len() as u32 - 1
            }) else {
                break;
            };
            l.len = l.cells.len();
            l.wrapped = wrapped;
            l.clusters = any;
            pulled.push(l);
        }
        main_y += pulled.len();
        for l in pulled {
            // The newest came first and is right above the screen.
            s.order.insert(0, s.lines.len() as u16);
            s.lines.push(l);
        }
        // Alternate: the program draws it anew; the cursor's row stays.
        let alt = &mut self.screen[1];
        let mut alt_y = if self.alt == 1 { self.cy } else { 0 };
        while alt.order.len() > rows {
            if alt.order.len() - 1 > alt_y {
                alt.order.pop();
            } else {
                alt.order.remove(0);
                alt_y -= 1;
            }
        }
        compact(alt);
        self.stamp += 1;
        for s in &mut self.screen {
            while s.order.len() < rows {
                s.order.push(s.lines.len() as u16);
                s.lines.push(Line::new(cols));
            }
            for l in &mut s.lines {
                if l.cells.len() < cols {
                    l.cells.resize(cols, Cell::BLANK);
                }
                l.stamp = self.stamp;
            }
        }
        self.cols = cols;
        self.rows = rows;
        (self.top, self.bot) = (0, rows - 1);
        let y = if self.alt == 0 { main_y } else { alt_y };
        self.move_to(self.cx, y);
        self.main_row = main_y.min(rows - 1);
        self.saved[0].cy = (self.saved[0].cy + main_y).saturating_sub(old_y).min(rows - 1);
        self.cluster_limit = self.cluster_limit.max(self.clusters.len());
    }

    /// What must hold after any input; for the tests.
    pub fn check(&self) -> Result<(), String> {
        let bad = |s: &str| Err(s.to_string());
        if self.cx >= self.cols || self.cy >= self.rows || self.top > self.bot || self.bot >= self.rows {
            return Err(format!("cursor {},{} margins {},{} of {}x{}", self.cx, self.cy, self.top, self.bot, self.cols, self.rows));
        }
        for s in &self.screen {
            let mut seen = vec![false; s.lines.len()];
            if s.order.len() != self.rows || s.lines.len() != self.rows {
                return bad("number of lines");
            }
            for &i in &s.order {
                if std::mem::replace(&mut seen[i as usize], true) {
                    return bad("a line in two rows");
                }
            }
            for l in &s.lines {
                if l.cells.len() < self.cols || l.len > l.cells.len() {
                    return bad("line length");
                }
                if l.cells[l.len..].iter().any(|c| *c != Cell::BLANK) {
                    return bad("a cell behind the end");
                }
                for (x, c) in l.cells.iter().enumerate() {
                    let right = l.cells.get(x + 1).is_some_and(|n| n.width == 0);
                    if (c.width == 2) != right {
                        return Err(format!("half of a wide character at {x}"));
                    }
                    if c.cluster().is_some_and(|i| i >= self.clusters.len() || !l.clusters) {
                        return bad("cluster");
                    }
                }
                if l.cells[0].width == 0 {
                    return bad("right half in column 0");
                }
            }
        }
        Ok(())
    }
}

/// Lines that no row uses any more go.
fn compact(s: &mut Screen) {
    let mut old: Vec<Option<Line>> = std::mem::take(&mut s.lines).into_iter().map(Some).collect();
    s.lines = s.order.iter().filter_map(|&i| old[i as usize].take()).collect();
    s.order = (0..s.lines.len() as u16).collect();
}

pub fn clamp_size(cols: usize, rows: usize) -> (usize, usize) {
    (cols.clamp(2, MAX_COLS), rows.clamp(1, MAX_ROWS))
}

fn default_tabs() -> Vec<bool> {
    (0..MAX_COLS).map(|x| x % 8 == 0 && x != 0).collect()
}

fn line_drawing(b: u8) -> u32 {
    const MAP: &str = "◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·";
    match b {
        b'_' => ' ' as u32,
        b'`'..=b'~' => MAP.chars().nth((b - b'`') as usize).unwrap_or(' ') as u32,
        _ => b as u32,
    }
}

fn base64(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for &b in s.iter().take_while(|&&b| b != b'=') {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc & 0xffff) << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}
