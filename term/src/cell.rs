// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The screen's cell and the clusters (a base character with combining ones).

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const MAX_COLS: usize = 512;
pub const MAX_ROWS: usize = 256;

/// Colours: 0 is the default, else a kind in the top byte.
pub const COLOR_INDEX: u32 = 0x0100_0000;
pub const COLOR_RGB: u32 = 0x0200_0000;
pub const COLOR_KIND: u32 = 0xff00_0000;

pub const BOLD: u16 = 1;
pub const DIM: u16 = 2;
pub const ITALIC: u16 = 4;
pub const UNDERLINE: u16 = 8;
pub const BLINK: u16 = 16;
pub const REVERSE: u16 = 32;
pub const HIDDEN: u16 = 64;
pub const STRIKE: u16 = 128;

/// `Cell::ch` with this bit is an index of a `Cluster`.
pub const CLUSTER: u32 = 0x8000_0000;

/// ch: a code point (0 = blank) or CLUSTER | index.
/// width: 1, 2 (left half), 0 (right half of the cell before).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub ch: u32,
    pub fg: u32,
    pub bg: u32,
    pub attr: u16,
    pub width: u8,
}

impl Cell {
    pub const BLANK: Cell = Cell { ch: 0, fg: 0, bg: 0, attr: 0, width: 1 };

    pub fn blank(bg: u32) -> Cell {
        Cell { bg, ..Cell::BLANK }
    }
    pub fn to_words(self) -> [u32; 4] {
        [self.ch, self.fg, self.bg, self.attr as u32 | (self.width as u32) << 16]
    }
    /// Any words give a usable cell.
    pub fn from_words(w: [u32; 4]) -> Cell {
        let width = (w[3] >> 16) as u8;
        Cell { ch: w[0], fg: w[1], bg: w[2], attr: w[3] as u16, width: if width > 2 { 1 } else { width } }
    }
    pub fn cluster(&self) -> Option<usize> {
        (self.ch & CLUSTER != 0).then_some((self.ch & !CLUSTER) as usize)
    }
}

pub const CLUSTER_MAX: usize = 15;
pub const CLUSTER_WORDS: usize = CLUSTER_MAX + 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cluster {
    n: u32,
    cp: [u32; CLUSTER_MAX],
}

impl Cluster {
    pub fn new(chars: &[u32]) -> Cluster {
        let mut c = Cluster { n: chars.len().min(CLUSTER_MAX) as u32, cp: [0; CLUSTER_MAX] };
        c.cp[..c.n as usize].copy_from_slice(&chars[..c.n as usize]);
        c
    }
    pub fn chars(&self) -> &[u32] {
        &self.cp[..self.n as usize]
    }
    pub fn to_words(self) -> [u32; CLUSTER_WORDS] {
        let mut w = [0; CLUSTER_WORDS];
        w[0] = self.n;
        w[1..].copy_from_slice(&self.cp);
        w
    }
    pub fn from_words(w: &[u32; CLUSTER_WORDS]) -> Cluster {
        Cluster::new(&w[1..1 + (w[0] as usize).min(CLUSTER_MAX)])
    }
}

/// Adds the text of a cell (nothing for a right half, a space for a blank).
pub fn push_text(out: &mut String, cell: &Cell, clusters: &[Cluster]) {
    let one = [cell.ch];
    let chars: &[u32] = match cell.cluster() {
        Some(i) => clusters.get(i).map_or(&[], |c| c.chars()),
        None => &one,
    };
    if cell.width == 0 {
        return;
    }
    if cell.ch == 0 || chars.is_empty() {
        out.push(' ');
        return;
    }
    out.extend(chars.iter().map(|&c| char::from_u32(c).unwrap_or('\u{fffd}')));
}

/// Columns of one character: 0 (combining), 1 or 2. Ambiguous ones are 1.
pub fn char_width(c: char) -> usize {
    match c as u32 {
        0x20..=0x7e => 1,
        0x3041..=0x3096 | 0x30a0..=0x30ff | 0x4e00..=0x9fff => 2,
        0xad => 1,
        // Hangul vowels and finals join the syllable before.
        0x1160..=0x11ff | 0xd7b0..=0xd7ff => 0,
        _ => c.width().unwrap_or(0).min(2),
    }
}

pub fn text_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// The width that a cluster has once `next` joined it, or None when `next`
/// is a character of its own.
pub fn join_width(have: &[u32], width: u8, next: char) -> Option<u8> {
    let last = *have.last()?;
    let n = next as u32;
    let regional = |c: u32| (0x1f1e6..=0x1f1ff).contains(&c);
    if regional(n) {
        return (have.len() == 1 && regional(have[0])).then_some(2);
    }
    let whole = || {
        let mut s: String = have.iter().filter_map(|&c| char::from_u32(c)).collect();
        s.push(next);
        s.width()
    };
    if (0x1f3fb..=0x1f3ff).contains(&n) || (last == 0x200d && char_width(next) > 0) {
        return (width == 2 && whole() == 2).then_some(2);
    }
    if char_width(next) != 0 {
        return None;
    }
    if n == 0xfe0f && width == 1 && have.len() == 1 && whole() == 2 {
        return Some(2);
    }
    Some(width)
}
