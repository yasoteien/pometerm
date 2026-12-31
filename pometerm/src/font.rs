// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The shapes of characters as masks of whole cells, a byte per pixel. They
//! are kept, up to a limit. What does not fit its cells is cut, so that a
//! cell can always be drawn alone.

use crate::boxes;
use std::collections::HashMap;
use term::{BOLD, ITALIC};

/// The sizes to choose from: pixels per em. A cell is half as wide, and a
/// little higher.
pub const SIZES: [usize; 5] = [16, 18, 20, 22, 24];

/// The first one that has a character draws it. The number is that of the
/// face in the file; "Bold" is for the ones with a bold face of their own.
const FACES: [(&str, i32); 7] = [
    ("truetype/ricty-diminished/RictyDiminished-Regular.ttf", 0),
    ("truetype/vlgothic/VL-Gothic-Regular.ttf", 0),
    ("opentype/noto/NotoSansCJK-Regular.ttc", 5),
    ("truetype/dejavu/DejaVuSansMono.ttf", 0),
    ("opentype/unifont/unifont.otf", 0),
    ("opentype/unifont/unifont_upper.otf", 0),
    ("truetype/noto/NotoSansMono-Regular.ttf", 0),
];
const BOLD_FACE: &str = "truetype/ricty-diminished/RictyDiminished-Bold.ttf";
/// Bytes of masks that are kept.
const KEEP: usize = 3 * 1024 * 1024;

fn directory() -> std::path::PathBuf {
    // The tests bring their own fonts.
    let other = if cfg!(test) { std::env::var_os("POMETERM_TEST_FONTS") } else { None };
    other.map_or("/usr/share/fonts".into(), Into::into)
}

/// The layer over glyph.c.
#[allow(unsafe_code)]
mod ffi {
    use std::ffi::{c_char, c_int, CString};
    use std::path::Path;

    /// struct pm_font.
    #[repr(C)]
    struct Raw {
        _private: [u8; 0],
    }
    #[repr(C)]
    struct RawGlyph {
        map: *const u8,
        width: i32,
        rows: i32,
        pitch: i32,
        left: i32,
        top: i32,
        advance: i32,
    }
    extern "C" {
        fn pm_font_open(path: *const c_char, index: c_int) -> *mut Raw;
        fn pm_font_close(f: *mut Raw);
        fn pm_font_has(f: *mut Raw, c: u32) -> c_int;
        fn pm_font_draw(f: *mut Raw, c: u32, w: c_int, h: c_int, bold: c_int, slant: c_int, out: *mut RawGlyph) -> c_int;
    }

    pub struct Face(*mut Raw);
    pub struct Glyph<'a> {
        /// `width` bytes for each row.
        pub map: Vec<&'a [u8]>,
        pub left: i32,
        pub top: i32,
        pub width: usize,
        pub advance: i32,
    }

    impl Face {
        pub fn open(path: &Path, index: i32) -> Option<Face> {
            let path = CString::new(path.to_str()?).ok()?;
            // SAFETY: path is a C string that lives through the call.
            let f = unsafe { pm_font_open(path.as_ptr(), index) };
            // Not then_some: that makes, and drops, a Face of a null pointer.
            (!f.is_null()).then(|| Face(f))
        }
        pub fn has(&self, c: u32) -> bool {
            // SAFETY: self.0 is from pm_font_open and not closed yet.
            unsafe { pm_font_has(self.0, c) != 0 }
        }
        /// &mut: the next call overwrites the map.
        pub fn draw(&mut self, c: u32, w: usize, h: usize, bold: i32, slant: bool) -> Option<Glyph<'_>> {
            let mut g = RawGlyph { map: std::ptr::null(), width: 0, rows: 0, pitch: 0, left: 0, top: 0, advance: 0 };
            // SAFETY: self.0 is as above, and g has the layout of struct pm_glyph.
            if unsafe { pm_font_draw(self.0, c, w as c_int, h as c_int, bold, slant as c_int, &raw mut g) } != 0 {
                return None;
            }
            let (width, rows) = (g.width.max(0) as usize, g.rows.max(0) as usize);
            if g.map.is_null() || width == 0 || (g.pitch as usize) < width {
                return Some(Glyph { map: Vec::new(), left: 0, top: 0, width: 0, advance: g.advance });
            }
            // SAFETY: FreeType's bitmap has `rows` rows of `pitch` (not
            // negative, glyph.c looks) bytes, and stays until the next call,
            // which the borrow of self holds back.
            let map = (0..rows).map(|y| unsafe { std::slice::from_raw_parts(g.map.add(y * g.pitch as usize), width) });
            Some(Glyph { map: map.collect(), left: g.left, top: g.top, width, advance: g.advance })
        }
    }

    impl Drop for Face {
        fn drop(&mut self) {
            // SAFETY: nobody uses it any more.
            unsafe { pm_font_close(self.0) }
        }
    }
}
use ffi::Face;

enum Slot {
    NotTried,
    Missing,
    Open(Face),
}

pub struct Font {
    /// As in FACES, then the bold one.
    faces: Vec<Slot>,
    size: usize,
    masks: HashMap<(u64, u16), Box<[u8]>>,
    bytes: usize,
}

impl Font {
    /// None: there is no font at all.
    pub fn new(size: usize) -> Option<Font> {
        let faces = (0..=FACES.len()).map(|_| Slot::NotTried).collect();
        let mut f = Font { faces, size, masks: HashMap::new(), bytes: 0 };
        (0..FACES.len()).any(|i| f.face(i).is_some_and(|f| f.has('あ' as u32))).then_some(f)
    }
    pub fn set_size(&mut self, size: usize) {
        self.size = size;
        self.masks.clear();
        self.bytes = 0;
    }
    pub fn size(&self) -> usize {
        self.size
    }
    /// Width and height of a cell.
    pub fn cell(&self) -> (usize, usize) {
        (self.size / 2, self.size + 2)
    }

    fn face(&mut self, i: usize) -> Option<&mut Face> {
        if let Slot::NotTried = self.faces[i] {
            let (path, index) = FACES.get(i).copied().unwrap_or((BOLD_FACE, 0));
            self.faces[i] = Face::open(&directory().join(path), index).map_or(Slot::Missing, Slot::Open);
        }
        match &mut self.faces[i] {
            Slot::Open(f) => Some(f),
            _ => None,
        }
    }

    /// The mask of a character, or of one with others that join it. id: a
    /// number that stands for these characters. cells: 1 or 2.
    pub fn mask(&mut self, id: u64, chars: &[u32], attr: u16, cells: usize) -> &[u8] {
        let key = (id, attr & (BOLD | ITALIC) | (cells as u16) << 8);
        if !self.masks.contains_key(&key) {
            let mask = self.draw(chars, attr, cells);
            if self.bytes + mask.len() > KEEP {
                self.masks.clear();
                self.bytes = 0;
            }
            self.bytes += mask.len();
            self.masks.insert(key, mask);
        }
        &self.masks[&key]
    }

    fn draw(&mut self, chars: &[u32], attr: u16, cells: usize) -> Box<[u8]> {
        let (w, h) = (self.cell().0 * cells, self.cell().1);
        let mut out = vec![0; w * h].into_boxed_slice();
        let Some(&first) = chars.first() else { return out };
        if boxes::draw(first, w, h, &mut out) {
            return out;
        }
        if let [a @ 0x1f1e6..=0x1f1ff, b @ 0x1f1e6..=0x1f1ff] = chars {
            // A flag: its two letters.
            for (n, c) in [a, b].into_iter().enumerate() {
                self.add(c - 0x1f1e6 + 'A' as u32, attr, w, n * w / 2, w / 2, &mut out);
            }
            return out;
        }
        let whole = chars.get(1).and_then(|m| compose(first, *m)).filter(|c| self.which(*c).is_some());
        if !self.add(whole.unwrap_or(first), attr, w, 0, w, &mut out) {
            // Nobody has it: a frame.
            for y in 3..h - 3 {
                for x in 1..w - 1 {
                    if y == 3 || y == h - 4 || x == 1 || x == w - 2 {
                        out[y * w + x] = 160;
                    }
                }
            }
        }
        for &c in chars.iter().skip(1 + whole.is_some() as usize) {
            if c == 0x200d {
                break; // what an emoji is joined with
            }
            if !matches!(c, 0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0000..=0xeffff) {
                self.add(c, attr, w, 0, w, &mut out);
            }
        }
        out
    }

    fn which(&mut self, c: u32) -> Option<usize> {
        (0..FACES.len()).find(|&i| self.face(i).is_some_and(|f| f.has(c)))
    }

    /// Draws c over what is in the mask, in the columns from x0 on, `room`
    /// wide. False when no font has it.
    fn add(&mut self, c: u32, attr: u16, w: usize, x0: usize, room: usize, out: &mut [u8]) -> bool {
        let size = self.size;
        let Some(mut i) = self.which(c) else { return false };
        let mut bold = 0;
        if attr & BOLD != 0 {
            if i == 0 && self.face(FACES.len()).is_some_and(|f| f.has(c)) {
                i = FACES.len();
            } else {
                bold = size as i32 * 64 / 20;
            }
        }
        let base = 1 + (size * 86 + 50) as i32 / 100;
        let Some(f) = self.face(i) else { return false };
        let slant = attr & ITALIC != 0;
        // Wider than its cells: made narrower, which reads better than cut.
        // Signs keep their form and get smaller.
        let across = match f.draw(c, size, size, bold, slant) {
            None => return false,
            Some(g) if g.advance > room as i32 + 1 => (size * room / g.advance as usize).max(1),
            Some(_) => size,
        };
        let down = if matches!(c, 0x23e9..=0x23fa | 0x25a0..=0x27bf) { across } else { size };
        let base = base - ((size - down) * 38 / 100) as i32;
        let Some(g) = f.draw(c, across, down, bold, slant) else { return false };
        let left = match g.advance {
            // Goes over the character before it.
            0 if g.left < 0 => g.left + room as i32,
            0 => (room as i32 - g.width as i32) / 2,
            a => g.left + (room as i32 - a) / 2,
        };
        for (row, y) in g.map.iter().zip(base - g.top..) {
            // Each column gets half of the one before it: on the LCD of the
            // Pomera a thin upright line alone turns purple.
            let before = std::iter::once(&0).chain(row.iter());
            for ((&a, &b), x) in before.zip(row.iter().chain([&0])).zip(left..) {
                let v = (a as u16 + b as u16).div_ceil(2) as u8;
                if (0..out.len() as i32 / w as i32).contains(&y) && (0..room as i32).contains(&x) {
                    let p = &mut out[y as usize * w + x0 + x as usize];
                    *p = (*p).max(v);
                }
            }
        }
        true
    }
}

/// Kana with a mark for voiced sounds that came as a character of its own.
fn compose(base: u32, mark: u32) -> Option<u32> {
    let hiragana = if base >= 0x30a1 { base - 0x60 } else { base };
    let voiced = match hiragana {
        0x3046 => 0x4e, // u, vu
        0x304b..=0x3062 if hiragana % 2 == 1 => 1,
        0x3064..=0x3069 if hiragana % 2 == 0 => 1,
        0x306f..=0x307d if hiragana % 3 == 0 => 1,
        _ => return None,
    };
    match mark {
        0x3099 => Some(base + voiced),
        0x309a if (0x306f..=0x307d).contains(&hiragana) => Some(base + 2),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not every machine has all of the fonts.
    #[test]
    fn fonts_that_are_not_there() {
        assert!(Face::open(std::path::Path::new("/nowhere/font.ttf"), 0).is_none());
        assert!(Face::open(std::path::Path::new("/dev/null"), 0).is_none());
        let faces = (0..=FACES.len()).map(|_| Slot::Missing).collect();
        let mut f = Font { faces, size: 18, masks: HashMap::new(), bytes: 0 };
        for attr in [0, BOLD, ITALIC, BOLD | ITALIC] {
            let mask = f.mask('あ' as u64, &['あ' as u32], attr, 2);
            assert_eq!(mask.len(), 18 * 20);
            assert!(mask.contains(&160), "a frame");
        }
    }

    #[test]
    fn voiced_kana() {
        let c = |a: char, b| compose(a as u32, b).and_then(char::from_u32);
        let from: Vec<char> = "うかきくけこさしすせそたちつてとはひふへほウカコサソタチツテトハホ".chars().collect();
        let to: Vec<char> = "ゔがぎぐげござじずぜぞだぢづでどばびぶべぼヴガゴザゾダヂヅデドバボ".chars().collect();
        for (a, b) in from.iter().zip(&to) {
            assert_eq!(c(*a, 0x3099), Some(*b));
        }
        for (a, b) in "はひふへほハヒフヘホ".chars().zip("ぱぴぷぺぽパピプペポ".chars()) {
            assert_eq!(c(a, 0x309a), Some(b));
        }
        for a in "あいなまんっばがa漢".chars() {
            assert_eq!(c(a, 0x3099), None, "{a}");
        }
        assert_eq!(c('か', 0x309a), None);
    }
}
