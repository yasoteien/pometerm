// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The memory that the server writes and the UI reads: the picture of the
//! window shown (two slots, each under a sequence number) and the lines that
//! left the top of a window (a ring with running numbers).
//!
//! The other process may write at any time, so there are no references into
//! the memory: every word goes through an atomic, and what is read is
//! checked before it is used as a size or an index.
#![allow(unsafe_code)]

use crate::sys;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{fence, AtomicU32, Ordering::*};
use term::*;

struct Map {
    base: *mut u32,
    words: usize,
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: base and words are those of the mapping, and self was the
        // only one to use it.
        unsafe { sys::unmap(self.base, self.words * 4) }
    }
}

impl Map {
    /// Behind the end there are only zeros.
    fn load(&self, i: usize) -> u32 {
        if i >= self.words {
            return 0;
        }
        // SAFETY: i is inside the mapping, which lives as long as self and
        // starts at a page, so the word is aligned. All access in both
        // processes is atomic. A Relaxed load of 4 bytes does not write, so
        // a read-only mapping is fine too.
        unsafe { AtomicU32::from_ptr(self.base.add(i)) }.load(Relaxed)
    }
}

pub struct Writer(Map);

impl Writer {
    /// New memory, and the descriptor for the readers.
    fn new(name: &str, words: usize) -> io::Result<(Writer, OwnedFd)> {
        let (fd, read_only) = sys::memfd(name, words * 4)?;
        let base = sys::map(&fd, words * 4, true)?;
        Ok((Writer(Map { base, words }), read_only))
    }
    fn store(&self, i: usize, v: u32) {
        assert!(i < self.0.words);
        // SAFETY: as in Map::load; this mapping is writable.
        unsafe { AtomicU32::from_ptr(self.0.base.add(i)) }.store(v, Relaxed);
    }
    fn store_cell(&self, i: usize, c: Cell) {
        for (k, w) in c.to_words().into_iter().enumerate() {
            self.store(i + k, w);
        }
    }
    fn store_cluster(&self, i: usize, c: &Cluster) {
        for (k, w) in c.to_words().into_iter().enumerate() {
            self.store(i + k, w);
        }
    }
}

struct Reader(Map);

impl Reader {
    fn new(fd: &OwnedFd, words: usize) -> io::Result<Reader> {
        let base = sys::map(fd, words * 4, false)?;
        Ok(Reader(Map { base, words }))
    }
    fn load(&self, i: usize) -> u32 {
        self.0.load(i)
    }
    fn cell(&self, i: usize) -> Cell {
        Cell::from_words(std::array::from_fn(|k| self.load(i + k)))
    }
    fn cluster(&self, i: usize) -> Cluster {
        Cluster::from_words(&std::array::from_fn(|k| self.load(i + k)))
    }
}

// ---- the picture

const F_SEQ: usize = 0;
const F_WINDOW: usize = 1;
const F_COLS: usize = 2;
const F_ROWS: usize = 3;
const F_CURSOR_X: usize = 4;
const F_CURSOR_Y: usize = 5;
const F_CURSOR: usize = 6;
const F_KITTY: usize = 7;
const F_MOUSE: usize = 8;
const F_HISTORY: usize = 9;
const F_CLUSTERS: usize = 10;
const F_WRAPPED: usize = 16;
const F_CELLS: usize = F_WRAPPED + MAX_ROWS;
const F_CLUSTER: usize = F_CELLS + MAX_ROWS * MAX_COLS * 4;
const FRAME_CLUSTERS: usize = 8192;
const FRAME_WORDS: usize = F_CLUSTER + FRAME_CLUSTERS * CLUSTER_WORDS;

/// A picture as the UI has it.
#[derive(Default, Clone)]
pub struct Frame {
    pub window: u32,
    pub cols: usize,
    pub rows: usize,
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub cursor_visible: bool,
    pub cursor_shape: u8,
    pub kitty: u8,
    pub mouse: u16,
    /// Number of the line in the first row: the history has the ones before.
    pub history: u32,
    pub wrapped: Vec<bool>,
    pub cells: Vec<Cell>,
    pub clusters: Vec<Cluster>,
}

pub struct FrameWriter {
    shm: Writer,
    /// What each slot has in its rows: window, line, stamp, columns.
    rows: [Vec<(u32, u32, u64, usize)>; 2],
}

impl FrameWriter {
    pub fn new() -> io::Result<(FrameWriter, OwnedFd)> {
        let (shm, fd) = Writer::new("pometerm-frame", FRAME_WORDS * 2)?;
        Ok((FrameWriter { shm, rows: [Vec::new(), Vec::new()] }, fd))
    }

    pub fn write(&mut self, slot: usize, window: u32, vt: &mut Vt<HistoryWriter>) {
        let at = slot * FRAME_WORDS;
        let put = |i: usize, v: u32| self.shm.store(at + i, v);
        let seq = self.shm.0.load(at + F_SEQ) | 1;
        put(F_SEQ, seq);
        fence(Release);
        let (cols, rows) = (vt.cols(), vt.rows());
        let c = vt.cursor();
        put(F_WINDOW, window);
        put(F_COLS, cols as u32);
        put(F_ROWS, rows as u32);
        put(F_CURSOR_X, c.x as u32);
        put(F_CURSOR_Y, c.y as u32);
        put(F_CURSOR, c.visible as u32 | (c.shape as u32) << 1);
        put(F_KITTY, vt.key_modes().kitty as u32);
        put(F_MOUSE, vt.mouse as u32);
        put(F_HISTORY, vt.history.total);
        let have = &mut self.rows[slot];
        have.resize(rows, (0, 0, 0, 0));
        let mut clusters = 0;
        for (r, have) in have.iter_mut().enumerate() {
            let line = vt.line(r);
            let tag = (window, vt.line_id(r), line.stamp(), cols);
            if *have == tag && !line.has_clusters() {
                continue;
            }
            *have = tag;
            put(F_WRAPPED + r, line.wrapped() as u32);
            let to = at + F_CELLS + r * MAX_COLS * 4;
            for (x, cell) in line.cells()[..cols].iter().enumerate() {
                let mut cell = *cell;
                if cell.width == 2 && x + 1 == cols {
                    cell = Cell::blank(cell.bg); // its other half is hidden
                } else if let Some(i) = cell.cluster() {
                    let cluster = vt.clusters()[i];
                    if clusters < FRAME_CLUSTERS {
                        self.shm.store_cluster(at + F_CLUSTER + clusters * CLUSTER_WORDS, &cluster);
                        cell.ch = CLUSTER | clusters as u32;
                        clusters += 1;
                    } else {
                        cell.ch = cluster.chars()[0];
                    }
                }
                self.shm.store_cell(to + x * 4, cell);
            }
        }
        put(F_CLUSTERS, clusters as u32);
        fence(Release);
        put(F_SEQ, seq.wrapping_add(1));
        vt.next_stamp();
    }
}

pub struct FrameReader(Reader);

impl FrameReader {
    pub fn new(fd: &OwnedFd) -> io::Result<FrameReader> {
        Ok(FrameReader(Reader::new(fd, FRAME_WORDS * 2)?))
    }

    /// False when the server was writing the slot: nothing can be used then.
    pub fn read(&self, slot: usize, f: &mut Frame) -> bool {
        let at = (slot & 1) * FRAME_WORDS;
        let get = |i: usize| self.0.load(at + i);
        let seq = get(F_SEQ);
        fence(Acquire);
        if seq & 1 != 0 {
            return false;
        }
        f.window = get(F_WINDOW);
        f.cols = (get(F_COLS) as usize).min(MAX_COLS);
        f.rows = (get(F_ROWS) as usize).min(MAX_ROWS);
        f.cursor_x = (get(F_CURSOR_X) as usize).min(f.cols.saturating_sub(1));
        f.cursor_y = (get(F_CURSOR_Y) as usize).min(f.rows.saturating_sub(1));
        let cursor = get(F_CURSOR);
        (f.cursor_visible, f.cursor_shape) = (cursor & 1 != 0, (cursor >> 1) as u8);
        f.kitty = get(F_KITTY) as u8;
        f.mouse = get(F_MOUSE) as u16;
        f.history = get(F_HISTORY);
        f.wrapped.clear();
        f.wrapped.extend((0..f.rows).map(|r| get(F_WRAPPED + r) != 0));
        f.cells.clear();
        for r in 0..f.rows {
            let from = at + F_CELLS + r * MAX_COLS * 4;
            f.cells.extend((0..f.cols).map(|x| self.0.cell(from + x * 4)));
        }
        let n = (get(F_CLUSTERS) as usize).min(FRAME_CLUSTERS);
        f.clusters.clear();
        f.clusters.extend((0..n).map(|i| self.0.cluster(at + F_CLUSTER + i * CLUSTER_WORDS)));
        fence(Acquire);
        get(F_SEQ) == seq
    }
}

// ---- the history

const HISTORY_LINES: u32 = 8192; // a power of two
const HISTORY_CELLS: u32 = 256 * 1024; // 4 MB
const H_FIRST: usize = 0;
const H_TOTAL: usize = 1;
const H_LINES: usize = 4;
const H_CELLS: usize = H_LINES + HISTORY_LINES as usize * 3;
const HISTORY_WORDS: usize = H_CELLS + HISTORY_CELLS as usize * 4;
const CLUSTER_CELLS: u32 = CLUSTER_WORDS as u32 / 4;

/// pos: its first cell. size: with the clusters that follow the cells.
#[derive(Clone, Copy, Default)]
struct Entry {
    pos: u32,
    cells: u32,
    size: u32,
    wrapped: bool,
}

/// Lines first..total are kept. A line's number is made invalid before its
/// cells are used again, so a reader that finds the number still valid
/// afterwards has read the line itself.
pub struct HistoryWriter {
    shm: Writer,
    entries: Vec<Entry>,
    first: u32,
    pub total: u32,
    head: u32,
}

impl HistoryWriter {
    pub fn new() -> io::Result<(HistoryWriter, OwnedFd)> {
        let (shm, fd) = Writer::new("pometerm-history", HISTORY_WORDS)?;
        let entries = vec![Entry::default(); HISTORY_LINES as usize];
        Ok((HistoryWriter { shm, entries, first: 0, total: 0, head: 0 }, fd))
    }
    fn entry(&self, n: u32) -> Entry {
        self.entries[(n % HISTORY_LINES) as usize]
    }
    fn evict(&mut self) {
        self.first = self.first.wrapping_add(1);
        self.shm.store(H_FIRST, self.first);
    }
}

impl History for HistoryWriter {
    fn push(&mut self, line: &[Cell], wrapped: bool, clusters: &[Cluster]) {
        let cells = line.len() as u32;
        let size = cells + line.iter().filter(|c| c.cluster().is_some()).count() as u32 * CLUSTER_CELLS;
        if self.total.wrapping_sub(self.first) == HISTORY_LINES {
            self.evict();
        }
        let mut pos = self.head;
        if pos + size > HISTORY_CELLS {
            // The rest of the ring is left out; the lines there go first.
            while self.first != self.total && self.entry(self.first).pos >= pos {
                self.evict();
            }
            pos = 0;
        }
        while self.first != self.total {
            let old = self.entry(self.first);
            if old.pos >= pos + size || old.pos + old.size <= pos {
                break;
            }
            self.evict();
        }
        fence(Release); // H_FIRST is seen before the cells change
        let mut extra = cells;
        for (x, cell) in line.iter().enumerate() {
            let mut cell = *cell;
            if let Some(i) = cell.cluster() {
                self.shm.store_cluster(H_CELLS + (pos + extra) as usize * 4, &clusters[i]);
                cell.ch = CLUSTER | extra;
                extra += CLUSTER_CELLS;
            }
            self.shm.store_cell(H_CELLS + (pos as usize + x) * 4, cell);
        }
        let slot = (self.total % HISTORY_LINES) as usize;
        self.entries[slot] = Entry { pos, cells, size, wrapped };
        self.shm.store(H_LINES + slot * 3, pos);
        self.shm.store(H_LINES + slot * 3 + 1, cells | (wrapped as u32) << 31);
        self.shm.store(H_LINES + slot * 3 + 2, size);
        self.head = pos + size;
        self.total = self.total.wrapping_add(1);
        fence(Release); // the line is whole before its number is valid
        self.shm.store(H_TOTAL, self.total);
    }

    fn pop(&mut self, line: &mut Vec<Cell>, add: &mut dyn FnMut(Cluster) -> u32) -> Option<bool> {
        if self.first == self.total {
            return None;
        }
        let e = self.entry(self.total.wrapping_sub(1));
        read_line(&self.shm.0, e, line, add);
        self.total = self.total.wrapping_sub(1);
        self.head = e.pos;
        self.shm.store(H_TOTAL, self.total);
        Some(e.wrapped)
    }

    fn clear(&mut self) {
        self.first = self.total;
        self.shm.store(H_FIRST, self.first);
    }
}

fn read_line(map: &Map, e: Entry, line: &mut Vec<Cell>, add: &mut dyn FnMut(Cluster) -> u32) {
    let at = |i: u32| H_CELLS + (e.pos as usize + i as usize) * 4;
    line.clear();
    for x in 0..e.cells.min(MAX_COLS as u32) {
        let mut c = Cell::from_words(std::array::from_fn(|k| map.load(at(x) + k)));
        if let Some(i) = c.cluster() {
            c.ch = add(Cluster::from_words(&std::array::from_fn(|k| map.load(at(i as u32) + k)))) | CLUSTER;
        }
        line.push(c);
    }
}

pub struct HistoryReader(Reader);

impl HistoryReader {
    pub fn new(fd: &OwnedFd) -> io::Result<HistoryReader> {
        Ok(HistoryReader(Reader::new(fd, HISTORY_WORDS)?))
    }
    /// The number of the oldest line that is kept.
    pub fn first(&self) -> u32 {
        self.0.load(H_FIRST)
    }
    /// Line number n: its cells and whether it goes on in the next one.
    pub fn read(&self, n: u32, line: &mut Vec<Cell>, clusters: &mut Vec<Cluster>) -> Option<bool> {
        let get = |i: usize| self.0.load(i);
        let kept = || n.wrapping_sub(get(H_FIRST)) < get(H_TOTAL).wrapping_sub(get(H_FIRST));
        let known = kept();
        fence(Acquire);
        let at = H_LINES + (n % HISTORY_LINES) as usize * 3;
        let cells = get(at + 1);
        let e = Entry { pos: get(at), cells: cells & 0xffff, size: 0, wrapped: cells >> 31 != 0 };
        let before = clusters.len();
        if known {
            read_line(&self.0 .0, e, line, &mut |c| {
                clusters.push(c);
                clusters.len() as u32 - 1
            });
        }
        fence(Acquire);
        if known && kept() {
            return Some(e.wrapped);
        }
        clusters.truncate(before);
        line.clear();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &[Cell], clusters: &[Cluster]) -> String {
        let mut s = String::new();
        line.iter().for_each(|c| push_text(&mut s, c, clusters));
        s
    }

    #[test]
    fn history_ring() {
        let (h, fd) = HistoryWriter::new().unwrap();
        let r = HistoryReader::new(&fd).unwrap();
        let mut vt = Vt::new(200, 2, h);
        let name = |i: u32| format!("{i} か\u{3099}{}", "x".repeat((i as usize * 37) % 180));
        let count = 40000;
        for i in 0..count {
            vt.feed(format!("{}\r\n", name(i)).as_bytes());
        }
        let total = vt.history.total;
        assert_eq!(total, count - 1);
        let (mut line, mut clusters) = (Vec::new(), Vec::new());
        let first = r.first();
        assert!(total - first > 1000 && total - first <= HISTORY_LINES, "{first}..{total}");
        for n in first..total {
            clusters.clear();
            assert!(r.read(n, &mut line, &mut clusters).is_some());
            assert_eq!(text(&line, &clusters), name(n), "line {n}");
        }
        for n in [first - 1, total, total + 5, u32::MAX] {
            assert!(r.read(n, &mut line, &mut clusters).is_none());
        }
        // Lines come back when the screen gets taller, and go again.
        vt.resize(200, 30);
        assert_eq!(vt.history.total, total - 28);
        assert_eq!(vt.row_text(0).trim_end(), name(total - 28));
        vt.resize(200, 2);
        assert_eq!(vt.history.total, total);
        clusters.clear();
        assert!(r.read(total - 1, &mut line, &mut clusters).is_some());
        assert_eq!(text(&line, &clusters), name(total - 1));
        vt.feed(b"\x1b[3J");
        assert!(r.read(total - 1, &mut line, &mut clusters).is_none());
    }

    /// A reader next to a writer, with pauses about as long as a reading:
    /// whatever is taken as whole must be whole.
    #[test]
    fn frames_are_whole() {
        let (h, _hfd) = HistoryWriter::new().unwrap();
        let (mut w, fd) = FrameWriter::new().unwrap();
        let r = FrameReader::new(&fd).unwrap();
        let mut vt = Vt::new(80, 24, h);
        let stop = std::sync::atomic::AtomicBool::new(false);
        let mut f = Frame::default();
        w.write(0, 7, &mut vt);
        assert!(r.read(0, &mut f) && f.window == 7 && f.cells.len() == 80 * 24);
        struct Send(FrameReader);
        // SAFETY: the reader only loads atomics from memory that outlives
        // the thread's scope.
        unsafe impl std::marker::Send for Send {}
        let r = Send(r);
        std::thread::scope(|s| {
            let stop = &stop;
            s.spawn(move || {
                let r = r;
                let (mut good, mut torn) = (0u32, 0u32);
                let mut f = Frame::default();
                while !stop.load(Relaxed) || good == 0 {
                    if r.0.read(0, &mut f) {
                        good += 1;
                        assert!(f.cells.iter().all(|c| c.ch == f.cells[0].ch), "a torn picture");
                    } else {
                        torn += 1;
                    }
                }
                println!("{good} whole, {torn} turned down");
                assert!(good > 100 && torn > 100);
            });
            for i in 0..20000u32 {
                let c = b'a' + (i % 26) as u8;
                vt.feed(b"\x1b[H");
                vt.feed(&[c; 80 * 24]);
                w.write(0, 7, &mut vt);
                let until = std::time::Instant::now() + std::time::Duration::from_micros(i as u64 * 7 % 400);
                while std::time::Instant::now() < until {
                    std::hint::spin_loop();
                }
            }
            stop.store(true, Relaxed);
        });
    }
}
