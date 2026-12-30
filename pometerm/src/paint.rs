// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Turns pictures of cells into pixels: ARGB for the upper plane, colours
//! not multiplied by alpha. Only cells that changed are drawn, and rows that
//! moved are copied. The lower plane shows through the ground.

use crate::font::Font;
use crate::front::{View, COMPOSED, SOLID};
use std::collections::HashMap;
use term::*;

const FG: u32 = 0xececf2;
/// Under the text; also what programs are told (vt.rs).
const GROUND: u32 = 0x0a0814;
const DARK: u32 = 0x101408;
const LIME: u32 = 0xb2e85c;
const BLUE: u32 = 0x7ebeff;
const OPAQUE: u32 = 0xff << 24;
/// Grounds with a colour of their own let little through.
const COLORED: u32 = 0xe0 << 24;

/// The first 16 colours: light ones for text, and darker ones for grounds,
/// on which both light and dark text can be read.
const TEXT: [u32; 16] = [
    0x4a485c, 0xff8080, 0xb2e85c, 0xf6d46e, 0x7ebeff, 0xf096d6, 0x78dcdc, 0xd4d4de, //
    0x9696a8, 0xffa6a6, 0xcdf58c, 0xffe696, 0xa5d2ff, 0xfab9e6, 0xa5eeee, 0xffffff,
];
const GROUNDS: [u32; 16] = [
    0x14121e, 0xb4323c, 0x288c46, 0x96741e, 0x325abe, 0x964696, 0x1e8291, 0xc8c8d2, //
    0x4a485c, 0xd2505a, 0x46aa5a, 0xb48c28, 0x4678dc, 0xb464b4, 0x32a0af, 0xffffff,
];

/// The most of a wallpaper that shows through a light ground, unless the user
/// wants more.
const ON_LIGHT: u8 = 20;

/// The ground that a program gave a cell.
fn own_ground(c: &Cell) -> Option<u32> {
    let ground = if c.attr & REVERSE != 0 { c.fg } else { c.bg };
    (c.attr & SOLID == 0 && ground != 0).then_some(ground)
}

/// Dark text is on it rather than light text.
fn light(rgb: u32) -> bool {
    (rgb >> 16 & 255) * 299 + (rgb >> 8 & 255) * 587 + (rgb & 255) * 114 > 128_000
}

/// A cell as it is drawn. Two equal ones have the same pixels.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    /// 0: nothing; a code point, or a number made from several with the top
    /// bit set.
    id: u64,
    fg: u32,
    /// With alpha.
    bg: u32,
    attr: u16,
    width: u8,
}

/// Rows of pixels that go to another place (struct pm_rows of rga.c).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rows {
    pub from: i32,
    pub to: i32,
    pub count: i32,
}

/// Look::attr also has these; the ones of term that change nothing are off.
const BAR: u16 = 1 << 12;
const LINE: u16 = 1 << 13;
const KEPT: u16 = BOLD | ITALIC | UNDERLINE | STRIKE | SOLID | COMPOSED;

pub struct Painter {
    pub width: usize,
    pub height: usize,
    pub font: Font,
    canvas: Vec<u32>,
    cols: usize,
    /// What the canvas shows, and a number for each row. Empty: nothing yet.
    shown: Vec<Look>,
    shown_rows: Vec<u64>,
    looks: Vec<Look>,
    rows: Vec<u64>,
    ground: u32,
    /// How much of the wallpaper is wanted, and whether by the user.
    brightness: (u8, bool),
    /// Whether a program's own ground is taken for the ground.
    pub tint: bool,
    /// The colour with which a program fills its window, by the number of the
    /// window; and how it is drawn in the one shown.
    tints: HashMap<u32, u32>,
    tinted: Option<(u32, u32)>,
    /// How often that changed.
    pub tint_changes: u32,
    /// The cells of the last picture, and the grounds in each row of it.
    cells: Vec<Cell>,
    grounds: Vec<Vec<(u32, usize)>>,
    mixes: Vec<Option<Box<Mix>>>,
    /// The columns of each row of pixels that changed.
    changed: Vec<(u32, u32)>,
    /// Rows of pixels that were moved for the last picture: from, to, count.
    pub moved: Vec<Rows>,
    /// Bytes filled since the last pause.
    filled: usize,
}

/// The colours for every density of a mask.
struct Mix {
    fg: u32,
    bg: u32,
    colors: [u32; 256],
}

/// An opaque colour, c/255 of it, over one with alpha.
fn over(fg: u32, c: u32, bg: u32) -> u32 {
    let (upper, lower) = (255 * c, (bg >> 24) * (255 - c));
    let alpha = upper + lower; // of 255 * 255
    if alpha == 0 {
        return 0;
    }
    let part = |shift: u32| ((upper * (fg >> shift & 255) + lower * (bg >> shift & 255) + alpha / 2) / alpha) << shift;
    ((alpha + 127) / 255) << 24 | part(16) | part(8) | part(0)
}

fn color(c: u32, first: &[u32; 16]) -> u32 {
    if c & COLOR_KIND == COLOR_INDEX && c & 0xff_ffff < 16 {
        return first[(c & 15) as usize];
    }
    let [r, g, b] = crate::tty::rgb(c);
    r << 16 | g << 8 | b
}

/// Five parts of a, three of b.
fn dimmed(a: u32, b: u32) -> u32 {
    let part = |s: u32| (((a >> s & 255) * 5 + (b >> s & 255) * 3) / 8) << s;
    part(16) | part(8) | part(0)
}

/// A number that differs when the words do, but for bad luck.
fn number(words: impl Iterator<Item = u32>) -> u64 {
    words.fold(0x9e37_79b9_7f4a_7c15, |h, w| ((h ^ w as u64).wrapping_mul(0x2545_f491_4f6c_dd1d)).rotate_left(29))
}

impl Painter {
    pub fn new(width: usize, height: usize, font: Font) -> Painter {
        Painter {
            width,
            height,
            font,
            canvas: vec![0; width * height],
            cols: 0,
            shown: Vec::new(),
            shown_rows: Vec::new(),
            looks: Vec::new(),
            rows: Vec::new(),
            ground: OPAQUE | GROUND,
            brightness: (0, false),
            tint: true,
            tints: HashMap::new(),
            tinted: None,
            tint_changes: 0,
            cells: Vec::new(),
            grounds: Vec::new(),
            mixes: (0..64).map(|_| None).collect(),
            changed: vec![(0, 0); height],
            moved: Vec::new(),
            filled: 0,
        }
    }

    /// Columns and rows that fit.
    pub fn size(&self) -> (usize, usize) {
        let (w, h) = self.font.cell();
        (self.width / w, self.height / h)
    }
    /// 0 to 100: how much of the picture below comes through the ground.
    /// chosen: the user said so, and did not leave it to us.
    pub fn set_brightness(&mut self, percent: u8, chosen: bool) {
        if (percent, chosen) != self.brightness {
            self.brightness = (percent.min(100), chosen);
            self.mix_grounds();
        }
    }

    /// The grounds for the wallpaper and the window that are shown.
    fn mix_grounds(&mut self) {
        let (wanted, chosen) = self.brightness;
        let alpha = |percent: u8| ((255 * (100 - percent as u32) + 50) / 100) << 24;
        self.ground = alpha(wanted) | GROUND;
        self.tinted = self.tinted.map(|(c, _)| {
            let rgb = color(c, &GROUNDS);
            // Dark text on a light ground: a dark picture must not take the
            // light away.
            let percent = if light(rgb) && !chosen { wanted.min(ON_LIGHT) } else { wanted };
            (c, alpha(percent) | rgb)
        });
        self.redraw();
    }

    /// For the tests: the same look as another one.
    #[cfg(test)]
    pub fn like(&mut self, other: &Painter) {
        self.tints.clone_from(&other.tints);
        self.set_brightness(other.brightness.0, other.brightness.1);
    }
    #[cfg(test)]
    pub fn text_color_for_test(&self, view: &View, i: usize) -> u32 {
        self.look(view, i).fg
    }
    #[cfg(test)]
    pub fn tint_for_test(&self) -> Option<u32> {
        self.tinted.map(|t| t.0)
    }

    /// Finds the colour with which the program fills its window. It has to
    /// cover half of it, and stays as long as it covers a good third, so that
    /// it does not come and go.
    fn find_tint(&mut self, view: &View) {
        let cols = view.cols;
        if self.cells.len() != view.cells.len() || self.grounds.len() != view.rows {
            self.cells.clear();
            self.grounds = vec![Vec::new(); view.rows];
        }
        for (y, counts) in self.grounds.iter_mut().enumerate() {
            let row = view.row(y);
            if self.cells.get(y * cols..(y + 1) * cols) == Some(row) {
                continue;
            }
            counts.clear();
            for part in row.chunk_by(|a, b| own_ground(a) == own_ground(b)) {
                let Some(c) = own_ground(&part[0]) else { continue };
                match counts.iter_mut().find(|n| n.0 == c) {
                    Some(n) => n.1 += part.len(),
                    None => counts.push((c, part.len())),
                }
            }
        }
        self.cells.clone_from(&view.cells);
        let mut all: Vec<(u32, usize)> = Vec::new();
        for (c, n) in self.grounds.iter().flatten() {
            match all.iter_mut().find(|a| a.0 == *c) {
                Some(a) => a.1 += n,
                None => all.push((*c, *n)),
            }
        }
        let cells = cols * view.rows.saturating_sub(1).max(1);
        let covers = |c: u32, percent: usize| all.iter().any(|a| a.0 == c && a.1 * 100 >= cells * percent);
        let window = view.window.0;
        let old = self.tints.get(&window).copied().filter(|c| covers(*c, 35));
        let tint = old.or_else(|| all.iter().map(|a| a.0).find(|c| covers(*c, 50))).filter(|_| self.tint);
        match tint {
            Some(c) => self.tints.insert(window, c),
            None => self.tints.remove(&window),
        };
        if tint != self.tinted.map(|t| t.0) {
            self.tinted = tint.map(|c| (c, 0));
            self.tint_changes += 1;
            self.mix_grounds();
        }
    }
    /// The next picture is drawn whole.
    pub fn redraw(&mut self) {
        self.shown.clear();
    }
    pub fn row(&self, y: usize) -> &[u32] {
        &self.canvas[y * self.width..(y + 1) * self.width]
    }
    /// The columns that changed since the last time, for each row of pixels.
    pub fn take_changed(&mut self, mut row: impl FnMut(usize, u32, u32)) {
        for (y, c) in self.changed.iter_mut().enumerate().filter(|(_, c)| c.0 < c.1) {
            row(y, c.0, c.1);
            *c = (0, 0);
        }
    }

    fn look(&self, view: &View, i: usize) -> Look {
        let c = &view.cells[i];
        let id = match view.chars(c) {
            _ if c.attr & HIDDEN != 0 || c.width == 0 => 0,
            [] | [0 | 0x20 | 0xa0 | 0x3000] => 0,
            [one] => *one as u64,
            more => number(more.iter().copied()) | 1 << 63,
        };
        let mut fg = match c.fg {
            0 => FG,
            // Black is a grey that can be seen, but not on a ground.
            f if f == COLOR_INDEX && c.bg != 0 => GROUNDS[0],
            f => color(f, &TEXT),
        };
        let mut bg = match c.bg {
            0 => self.ground,
            _ if c.attr & SOLID != 0 || !self.tint => OPAQUE | color(c.bg, &GROUNDS),
            _ => COLORED | color(c.bg, &GROUNDS),
        };
        if c.attr & REVERSE != 0 {
            (fg, bg) = (bg & 0xff_ffff, OPAQUE | fg);
        }
        if let Some((_, tinted)) = self.tinted.filter(|t| own_ground(c) == Some(t.0)) {
            bg = tinted;
        }
        if c.attr & DIM != 0 {
            fg = dimmed(fg, bg & 0xff_ffff);
        }
        let mut attr = c.attr & KEPT;
        if let Some(cur) = view.cursor {
            let at = cur.y * view.cols + cur.x;
            // Both halves of a wide character.
            if i == at || (c.width == 0 && i == at + 1) || (c.width == 2 && i + 1 == at) {
                match cur.shape {
                    3 | 4 => attr |= LINE,
                    5 | 6 if i <= at => attr |= BAR,
                    5 | 6 => {}
                    _ => (fg, bg) = (DARK, OPAQUE | LIME),
                }
            }
        }
        if id == 0 {
            attr &= !(BOLD | ITALIC);
            if attr & (UNDERLINE | STRIKE) == 0 {
                fg = 0; // nothing of it is seen
            }
        }
        Look { id, fg, bg, attr, width: c.width }
    }

    pub fn draw(&mut self, view: &View) {
        self.moved.clear();
        self.find_tint(view);
        let mut looks = std::mem::take(&mut self.looks);
        looks.clear();
        looks.extend((0..view.cells.len()).map(|i| self.look(view, i)));
        self.rows.clear();
        let words = |l: &Look| [l.id as u32, (l.id >> 32) as u32, l.fg, l.bg, l.attr as u32 | (l.width as u32) << 16];
        self.rows.extend(looks.chunks(view.cols).map(|row| number(row.iter().flat_map(words))));
        self.looks = looks;

        if self.shown.len() != self.looks.len() || self.cols != view.cols {
            for y in 0..view.rows {
                self.draw_row(view, y, true);
            }
            let used = view.rows * self.font.cell().1;
            self.fill(0, used, self.width, self.height - used, self.tinted.map_or(self.ground, |t| t.1));
        } else {
            let shift = self.shift(view.cols);
            // From the end that the rows come from: a row that is still to
            // be copied is not drawn over before.
            for i in 0..view.rows {
                let y = if shift < 0 { view.rows - 1 - i } else { i };
                if self.same_row(y, y, view.cols) {
                    continue;
                }
                match y.checked_add_signed(shift) {
                    Some(from) if shift != 0 && from < view.rows && self.same_row(y, from, view.cols) => self.move_row(from, y),
                    _ => self.draw_row(view, y, false),
                }
            }
        }
        self.cols = view.cols;
        std::mem::swap(&mut self.shown, &mut self.looks);
        std::mem::swap(&mut self.shown_rows, &mut self.rows);
    }

    /// Copies a row on the canvas, as much of it as is different there.
    fn move_row(&mut self, from: usize, to: usize) {
        let cols = self.cols;
        let differs = |x: &usize| self.looks[to * cols + x] != self.shown[to * cols + x];
        let (Some(first), Some(last)) = ((0..cols).find(differs), (0..cols).rfind(differs)) else { return };
        let (w, h) = self.font.cell();
        let left = (self.width - cols * w) / 2;
        // The ends of the row go on to the edge of the screen. (Half of a wide
        // character may differ alone.)
        let x = if first < 2 { 0 } else { left + (first - 1) * w };
        let end = if last + 2 >= cols { self.width } else { left + (last + 2) * w };
        for dy in 0..h {
            let start = (from * h + dy) * self.width;
            self.canvas.copy_within(start + x..start + end, (to * h + dy) * self.width + x);
        }
        self.touch(x, to * h, end - x, h);
        self.moved.push(Rows { from: (from * h) as i32, to: (to * h) as i32, count: h as i32 });
    }

    /// New row y is what the canvas has in row `old`.
    fn same_row(&self, y: usize, old: usize, cols: usize) -> bool {
        self.rows[y] == self.shown_rows[old] && self.looks[y * cols..][..cols] == self.shown[old * cols..][..cols]
    }

    /// How many rows further down most of the rows that changed were: the
    /// screen was scrolled. 0: it was not.
    fn shift(&self, cols: usize) -> isize {
        let rows = self.rows.len();
        let mut votes = vec![0u16; rows * 2];
        for y in 0..rows {
            if self.rows[y] == self.shown_rows[y] || self.looks[y * cols..][..cols].iter().all(|l| l.id == 0) {
                continue; // blank rows are everywhere
            }
            for (old, _) in self.shown_rows.iter().enumerate().filter(|(_, h)| **h == self.rows[y]) {
                votes[old + rows - y] += 1;
            }
        }
        match votes.iter().enumerate().max_by_key(|v| v.1) {
            Some((at, n)) if *n >= 2 => at as isize - rows as isize,
            _ => 0,
        }
    }

    fn draw_row(&mut self, view: &View, y: usize, all: bool) {
        let cols = view.cols;
        let (w, h) = self.font.cell();
        let left = (self.width - cols * w) / 2;
        let (top, row) = (y * h, y * cols);
        let mut x = 0;
        while x < cols {
            let l = self.looks[row + x];
            let n = if l.width == 2 && x + 1 < cols { 2 } else { 1 };
            if !all && self.looks[row + x..][..n] == self.shown[row + x..][..n] {
                x += n;
                continue;
            }
            // The ends of the row go on to the edge of the screen.
            let edge = match self.tinted {
                _ if l.attr & SOLID != 0 => l.bg,
                Some((_, tinted)) => tinted,
                None => self.ground,
            };
            if x == 0 {
                self.fill(0, top, left, h, edge);
            }
            if x + n == cols {
                let end = left + cols * w;
                self.fill(end, top, self.width - end, h, edge);
            }
            self.draw_cell(view, l, row + x, n, left + x * w, top);
            x += n;
        }
    }

    fn draw_cell(&mut self, view: &View, l: Look, i: usize, n: usize, x: usize, y: usize) {
        let (w, h) = (self.font.cell().0 * n, self.font.cell().1);
        if l.id == 0 {
            self.fill(x, y, w, h, l.bg);
        } else {
            let slot = &mut self.mixes[number([l.fg, l.bg].into_iter()) as usize % 64];
            if slot.as_ref().is_none_or(|m| (m.fg, m.bg) != (l.fg, l.bg)) {
                *slot = None;
            }
            let mix = slot.get_or_insert_with(|| Box::new(Mix { fg: l.fg, bg: l.bg, colors: std::array::from_fn(|c| over(l.fg, c as u32, l.bg)) }));
            let mask = self.font.mask(l.id, view.chars(&view.cells[i]), l.attr, n);
            for (row, y) in mask.chunks(w).zip(y..) {
                let to = &mut self.canvas[y * self.width + x..][..w];
                for (p, c) in to.iter_mut().zip(row) {
                    *p = mix.colors[*c as usize];
                }
            }
            self.touch(x, y, w, h);
        }
        let mut line = |attr: u16, dy: usize, h: usize, color: u32| {
            if l.attr & attr != 0 {
                self.fill(x, y + dy, w, h, OPAQUE | color);
            }
        };
        line(UNDERLINE, h - 2, 1, l.fg);
        line(COMPOSED, h - 2, 1, BLUE);
        line(STRIKE, h / 2, 1, l.fg);
        line(LINE, h - 3, 3, LIME);
        if l.attr & BAR != 0 {
            self.fill(x, y, 2, h, OPAQUE | LIME);
        }
    }

    fn touch(&mut self, x: usize, y: usize, w: usize, h: usize) {
        let (from, to) = (x as u32, (x + w) as u32);
        for c in &mut self.changed[y..y + h] {
            *c = if c.0 >= c.1 { (from, to) } else { (c.0.min(from), c.1.max(to)) };
        }
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32) {
        if w == 0 || h == 0 {
            return;
        }
        for y in y..y + h {
            self.canvas[y * self.width + x..][..w].fill(color);
            self.filled += w * 4;
            if self.filled >= 4096 {
                pause();
                self.filled = 0;
            }
        }
        self.touch(x, y, w, h);
    }
}

/// About a microsecond. Memory that is filled at full speed keeps the display
/// controller from reading its lines, and the picture jumps for a moment.
pub fn pause() {
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    for _ in 0..300 {
        std::hint::spin_loop();
    }
}
