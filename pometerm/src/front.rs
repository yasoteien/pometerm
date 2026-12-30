// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! What a way to draw and to read keys has to offer. The rest of the UI
//! knows nothing about terminals, screens or keyboards.

use crate::sys::pollfd;
use std::time::Instant;
use term::keys::Mouse;
use term::{char_width, Cell, Cluster, Key};

/// Attributes besides those of term: a cell of the UI, whose ground lets
/// nothing through, and text that an input method has not finished.
pub const SOLID: u16 = 1 << 8;
pub const COMPOSED: u16 = 1 << 9;

/// Who gets the next key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Taker {
    Program,
    /// The UI, for a text such as a name.
    Text,
    /// The UI, for a command or an answer.
    Command,
}

/// What the UI wants to be changed in how it all looks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Adjust {
    Wallpaper,
    Brighter,
    Darker,
    Bigger,
    Smaller,
}

pub enum Input {
    Key(Key),
    /// The key for commands was pressed and let go: the next key is a
    /// command. seq is the number of the key event.
    Menu { seq: u32 },
    /// A key was pressed while the key for commands was held.
    WithMenu(Key),
    Paste { data: Vec<u8>, begin: bool, end: bool },
    /// In cells of the whole picture.
    Mouse(Mouse),
    Focus(bool),
    /// size() has changed.
    Resized,
    /// Something to tell the user.
    Say(String),
    /// Something changed that is not in the view.
    Redraw,
    /// There is nobody in front of it any more.
    Gone,
}

pub trait Front {
    /// The control character that begins a command, for a front without a
    /// key of its own for that: the commands are then on the keys of screen.
    fn prefix(&self) -> Option<u8>;
    /// Columns and rows of the whole picture, with the line of tabs.
    fn size(&self) -> (usize, usize);
    /// What to wait for. read: input is wanted.
    fn poll(&self, read: bool, fds: &mut Vec<pollfd>);
    /// When it wants to be called again without anything to read.
    fn deadline(&self) -> Option<Instant>;
    /// Takes input that is there: one key at a time when it is not for the
    /// program, so that what follows a command can stay with whoever reads
    /// next.
    fn read(&mut self, taker: Taker, out: &mut Vec<Input>);
    /// Input that is held back until more comes, when it is over.
    fn rest(&mut self, out: &mut Vec<Input>);
    /// The last picture is out; another one can be drawn.
    fn ready(&mut self) -> bool;
    fn draw(&mut self, view: &View);
    /// The next picture is drawn whole.
    fn redraw(&mut self);
    /// What the program shown asked for: flags of the kitty keyboard
    /// protocol, mode of the mouse.
    fn wishes(&mut self, kitty: u8, mouse: u16);
    fn clipboard(&mut self, text: &[u8]);
    fn bell(&mut self);
    /// The state of the input method, when it shows one.
    fn ime(&self) -> Option<&str> {
        None
    }
    /// Returns what to tell the user.
    fn adjust(&mut self, _what: Adjust) -> Option<String> {
        None
    }
    /// Gives the screen and the keyboard to another program. False: there is
    /// nothing to give, it can run as it is.
    fn lend(&mut self) -> bool {
        false
    }
    /// Takes them back.
    fn take_back(&mut self) {}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cursor {
    pub x: usize,
    pub y: usize,
    /// DECSCUSR.
    pub shape: u8,
}

/// The whole picture.
#[derive(Clone, Default)]
pub struct View {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub clusters: Vec<Cluster>,
    pub cursor: Option<Cursor>,
    /// Where text goes, also when the cursor is not shown.
    pub at: (usize, usize),
    /// Number and name of the window shown.
    pub window: (u32, String),
}

impl View {
    pub fn clear(&mut self, cols: usize, rows: usize) {
        (self.cols, self.rows) = (cols, rows);
        self.cells.clear();
        self.cells.resize(cols * rows, Cell::BLANK);
        self.clusters.clear();
        self.cursor = None;
        self.at = (0, 0);
    }
    pub fn row(&self, y: usize) -> &[Cell] {
        &self.cells[y * self.cols..(y + 1) * self.cols]
    }
    /// Puts cells of another picture at the left of row y.
    pub fn put_cells(&mut self, y: usize, cells: &[Cell], clusters: &[Cluster]) {
        if y >= self.rows {
            return;
        }
        for (x, c) in cells.iter().take(self.cols).enumerate() {
            let mut c = *c;
            if let Some(i) = c.cluster() {
                c.ch = match clusters.get(i) {
                    Some(k) => {
                        self.clusters.push(*k);
                        term::CLUSTER | (self.clusters.len() - 1) as u32
                    }
                    None => 0,
                };
            }
            if c.width == 2 && (x + 1 == self.cols || cells.get(x + 1).is_none_or(|n| n.width != 0)) {
                c = Cell::blank(c.bg);
            }
            self.cells[y * self.cols + x] = c;
        }
    }
    /// Before cells of row y are written over: a wide character that would
    /// lose one of its halves goes.
    pub fn mend(&mut self, y: usize, from: usize, to: usize) {
        for x in [from, to] {
            if y < self.rows && 0 < x && x < self.cols {
                let at = y * self.cols + x;
                if self.cells[at].width == 0 {
                    self.cells[at - 1] = Cell::blank(self.cells[at - 1].bg);
                    self.cells[at] = Cell::blank(self.cells[at].bg);
                }
            }
        }
    }
    /// Writes text from x on, cut at the edge; returns where it ended.
    pub fn text(&mut self, mut x: usize, y: usize, s: &str, style: Cell) -> usize {
        if y >= self.rows {
            return x;
        }
        for c in s.chars() {
            let w = char_width(c);
            if w == 0 || x + w > self.cols {
                continue;
            }
            let at = y * self.cols + x;
            self.cells[at] = Cell { ch: c as u32, width: w as u8, ..style };
            if w == 2 {
                self.cells[at + 1] = Cell { ch: 0, width: 0, ..style };
            }
            x += w;
        }
        x
    }
    pub fn fill(&mut self, y: usize, from: usize, to: usize, style: Cell) {
        if y < self.rows {
            for x in from..to.min(self.cols) {
                self.cells[y * self.cols + x] = Cell { ch: 0, width: 1, ..style };
            }
        }
    }
    pub fn chars<'a>(&'a self, c: &'a Cell) -> &'a [u32] {
        match c.cluster() {
            Some(i) => self.clusters.get(i).map_or(&[], |k| k.chars()),
            None => std::slice::from_ref(&c.ch),
        }
    }
    /// The same in both pictures (the numbers of clusters may differ).
    pub fn same(&self, other: &View, i: usize) -> bool {
        let (a, b) = (&self.cells[i], &other.cells[i]);
        if a.cluster().is_none() || b.cluster().is_none() {
            return a == b;
        }
        Cell { ch: 0, ..*a } == Cell { ch: 0, ..*b } && self.chars(a) == other.chars(b)
    }
}
