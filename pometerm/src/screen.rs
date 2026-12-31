// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! What is shown: three buffers for the text on the upper plane, two for the
//! wallpaper on the lower one. The newest picture goes out at the next vsync;
//! nothing waits in a line. Nothing changes: nothing is done.

use crate::paint::{Painter, Rows};
use crate::vpu::Frame;
use std::io;
use std::os::fd::RawFd;
use std::sync::Arc;

pub const BUFFERS: usize = 3;
/// A wallpaper.
#[derive(Debug)]
pub enum Image {
    /// RGB565, as large as the screen.
    Pixels(Vec<u16>),
    /// As it comes from the decoder of the chip.
    Frame(Frame),
}
pub type Picture = Arc<Image>;

/// The display.
pub trait Panel {
    /// The buffer is shown, or on its way there.
    fn busy(&self, buffer: usize) -> bool;
    fn write(&mut self, buffer: usize, x: usize, y: usize, pixels: &[u32]);
    /// Copies rows from one buffer into another by itself. False: it cannot.
    fn copy(&mut self, _from: usize, _to: usize, _rows: &[Rows]) -> bool {
        false
    }
    /// The wallpaper that comes with the next commit; None: black.
    fn wallpaper(&mut self, p: Option<&Picture>) -> io::Result<()>;
    /// Shows a buffer from the next vsync on.
    fn commit(&mut self, buffer: usize) -> io::Result<()>;
    /// The last commit is not shown yet.
    fn pending(&self) -> bool;
    /// Takes the news; the time of the vsync (CLOCK_MONOTONIC, microseconds)
    /// when a commit was shown.
    fn news(&mut self) -> io::Result<Option<i64>>;
    /// To be waited for while something is pending.
    fn fd(&self) -> RawFd;
    /// Gives the screen away, with the picture that was there before us.
    fn suspend(&mut self);
    fn resume(&mut self) -> io::Result<()>;
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub shown: u32,
    /// Finished, but a newer one came before the vsync.
    pub skipped: u32,
    pub failed: u32,
}

pub struct Screen<P: Panel> {
    pub panel: P,
    /// The columns of each row that are older than the canvas.
    stale: [Vec<(u32, u32)>; BUFFERS],
    /// Has the newest picture, and waits for the last commit.
    fresh: Option<usize>,
    /// The buffer that is as the canvas was before the last change.
    last: Option<usize>,
    /// The wallpaper that is wanted, when it is not the one shown.
    wallpaper: Option<Option<Picture>>,
    pub counts: Counts,
}

impl<P: Panel> Screen<P> {
    pub fn new(panel: P, width: usize, height: usize) -> Screen<P> {
        let all = vec![(0, width as u32); height];
        Screen { panel, stale: [all.clone(), all.clone(), all], fresh: None, last: None, wallpaper: None, counts: Counts::default() }
    }

    /// The wallpaper changes together with the next picture.
    pub fn set_wallpaper(&mut self, p: Option<Picture>) {
        self.wallpaper = Some(p);
    }

    /// Takes over what changed on the canvas, and shows it.
    pub fn show(&mut self, canvas: &mut Painter) {
        let (stale, mut changed) = (&mut self.stale, self.wallpaper.is_some());
        canvas.take_changed(|y, from, to| {
            changed = true;
            for s in stale.iter_mut().map(|b| &mut b[y]) {
                *s = if s.0 >= s.1 { (from, to) } else { (s.0.min(from), s.1.max(to)) };
            }
        });
        if !changed {
            return;
        }
        if self.fresh.is_some() {
            self.counts.skipped += 1;
        }
        // Two at most are busy.
        let Some(b) = self.fresh.or_else(|| (0..BUFFERS).find(|b| !self.panel.busy(*b))) else {
            self.last = None;
            return;
        };
        // Rows that only moved are in the buffer before, at another place.
        if let Some(last) = self.last.filter(|l| *l != b && !canvas.moved.is_empty()) {
            if self.panel.copy(last, b, &canvas.moved) {
                for r in &canvas.moved {
                    self.stale[b][r.to as usize..][..r.count as usize].fill((0, 0));
                }
            }
        }
        self.last = Some(b);
        for (y, s) in self.stale[b].iter_mut().enumerate().filter(|(_, s)| s.0 < s.1) {
            self.panel.write(b, s.0 as usize, y, &canvas.row(y)[s.0 as usize..s.1 as usize]);
            *s = (0, 0);
        }
        self.fresh = Some(b);
        self.go_on();
    }

    /// Commits the newest picture if that is possible now.
    pub fn go_on(&mut self) {
        if self.panel.pending() {
            return;
        }
        let Some(b) = self.fresh.take() else { return };
        let mut done = Ok(());
        if let Some(p) = self.wallpaper.take() {
            done = self.panel.wallpaper(p.as_ref());
        }
        match done.and_then(|()| self.panel.commit(b)) {
            Ok(()) => self.counts.shown += 1,
            Err(_) => {
                self.counts.failed += 1;
                self.fresh = Some(b); // with whatever comes next
            }
        }
    }

    /// Everything has to be drawn and sent again: the screen was away.
    pub fn forget(&mut self, width: usize) {
        (self.fresh, self.last) = (None, None);
        self.stale.iter_mut().flatten().for_each(|s| *s = (0, width as u32));
    }
}

/// The layer over vop.c.
#[allow(unsafe_code)]
mod ffi {
    use super::{Image, Panel, Picture, Rows, BUFFERS};
    use std::ffi::c_int;
    use std::io::{self, Error};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::ptr::null;
    use std::sync::Arc;

    /// struct vop.
    #[repr(C)]
    struct Raw {
        _private: [u8; 0],
    }
    /// struct vop_buf.
    #[repr(C)]
    struct Buffer {
        fb: u32,
        handle: u32,
        fourcc: u32,
        w: c_int,
        h: c_int,
        pitch: [u32; 2],
        offset: [u32; 2],
        size: u64,
        map: *mut u8,
        owned: c_int,
    }
    extern "C" {
        fn vop_open(out: *mut *mut Raw, fd: c_int) -> c_int;
        fn vop_close(v: *mut Raw);
        fn vop_restore(v: *mut Raw) -> c_int;
        fn vop_suspend(v: *mut Raw) -> c_int;
        fn vop_resume(v: *mut Raw) -> c_int;
        fn vop_fd(v: *const Raw) -> c_int;
        fn vop_width(v: *const Raw) -> c_int;
        fn vop_height(v: *const Raw) -> c_int;
        fn vop_buf_new(v: *mut Raw, w: c_int, h: c_int, fourcc: u32, b: *mut Buffer) -> c_int;
        fn vop_buf_import(v: *mut Raw, dmabuf: c_int, w: c_int, h: c_int, fourcc: u32, pitch: *const u32, offset: *const u32, b: *mut Buffer) -> c_int;
        fn vop_yuv(v: *mut Raw, bt709: c_int, full: c_int) -> c_int;
        fn vop_buf_free(v: *mut Raw, b: *mut Buffer);
        fn vop_buf_busy(v: *const Raw, b: *const Buffer) -> c_int;
        fn vop_plane(v: *mut Raw, plane: c_int, b: *const Buffer, src: *const [c_int; 4], dst: *const [c_int; 4]) -> c_int;
        fn vop_commit(v: *mut Raw) -> c_int;
        fn vop_pending(v: *const Raw) -> c_int;
        fn vop_dispatch(v: *mut Raw) -> c_int;
        fn pm_rga_open() -> c_int;
        fn pm_rga_import(rga: c_int, v: *mut Raw, b: *const Buffer) -> c_int;
        fn pm_rga_rows(rga: c_int, from: c_int, to: c_int, b: *const Buffer, rows: *const Rows, n: c_int) -> c_int;
        fn vop_last_flip(v: *const Raw, seq: *mut u32, us: *mut i64);
    }

    impl Buffer {
        fn none() -> Buffer {
            let map = std::ptr::null_mut();
            Buffer { fb: 0, handle: 0, fourcc: 0, w: 0, h: 0, pitch: [0; 2], offset: [0; 2], size: 0, map, owned: 0 }
        }
    }

    const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
    const RGB565: u32 = u32::from_le_bytes(*b"RG16");

    fn check(r: c_int) -> io::Result<()> {
        if r < 0 {
            Err(Error::from_raw_os_error(-r))
        } else {
            Ok(())
        }
    }

    /// The Rockchip VOP. Only used in the thread that opened it (the pointers
    /// keep it from being sent to another).
    pub struct Vop {
        raw: *mut Raw,
        /// BUFFERS for the text, two for the wallpaper. They do not move
        /// while vop.c looks at them: it keeps no address of them.
        buffers: Vec<Buffer>,
        pub width: usize,
        pub height: usize,
        /// The buffer with the wallpaper.
        wallpaper: usize,
        /// Or a picture of the chip's decoder, and its middle: the one shown
        /// is the last one, the others are on their way out.
        frames: Vec<(Picture, Buffer, [c_int; 4])>,
        frame_shown: bool,
        /// The display shows the colours of a JPEG as they are meant.
        pub takes_frames: bool,
        /// The 2D copier, and its numbers for the buffers of the text.
        copier: Option<(OwnedFd, [c_int; BUFFERS])>,
        away: bool,
    }

    impl Vop {
        pub fn open() -> io::Result<Vop> {
            let mut raw = std::ptr::null_mut();
            // SAFETY: raw has the room for the pointer; -1: vop.c opens the
            // device itself.
            check(unsafe { vop_open(&raw mut raw, -1) })?;
            // SAFETY: raw is open.
            let (width, height) = unsafe { (vop_width(raw) as usize, vop_height(raw) as usize) };
            // SAFETY: as above. Only pictures of the chip's decoder are YUV.
            let takes_frames = unsafe { vop_yuv(raw, 0, 1) } == 0;
            let buffers = Vec::new();
            let frames = Vec::new();
            let mut v = Vop { raw, buffers, width, height, wallpaper: BUFFERS, frames, frame_shown: false, takes_frames, copier: None, away: false };
            for i in 0..BUFFERS + 2 {
                let mut b = Buffer::none();
                let format = if i < BUFFERS { ARGB8888 } else { RGB565 };
                // SAFETY: raw is open, b has the layout of struct vop_buf.
                // On an error Drop frees the ones before.
                check(unsafe { vop_buf_new(raw, width as c_int, height as c_int, format, &raw mut b) })?;
                v.buffers.push(b);
            }
            v.copier = v.open_copier();
            Ok(v)
        }

        fn open_copier(&self) -> Option<(OwnedFd, [c_int; BUFFERS])> {
            if std::env::var_os("POMETERM_RGA").is_none_or(|v| v != "1") {
                return None;
            }
            // SAFETY: no arguments.
            let fd = unsafe { pm_rga_open() };
            if fd < 0 {
                return None;
            }
            // SAFETY: it was opened just now; nobody else has it.
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            let mut numbers = [0; BUFFERS];
            for (n, b) in numbers.iter_mut().zip(&self.buffers) {
                // SAFETY: both are open, b is a buffer of raw.
                *n = unsafe { pm_rga_import(fd.as_raw_fd(), self.raw, b) };
                if *n < 0 {
                    return None;
                }
            }
            Some((fd, numbers))
        }

        /// Copies a row into a buffer, cut at its edges.
        fn put<T: Copy>(&mut self, i: usize, x: usize, y: usize, pixels: &[T]) {
            let Some(b) = self.buffers.get(i) else { return };
            let size = size_of::<T>();
            let n = pixels.len().min((b.pitch[0] as usize / size).saturating_sub(x));
            let start = y * b.pitch[0] as usize + x * size;
            if b.map.is_null() || (start + n * size) as u64 > b.size {
                return;
            }
            // SAFETY: the mapping has b.size bytes and stays until Drop; the
            // range was just looked at. It is ordinary memory to the kernel
            // and to us, and nobody has a reference into it.
            unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr().cast::<u8>(), b.map.add(start), n * size) };
        }

        fn is_busy(&self, i: usize) -> bool {
            // SAFETY: raw is open and the buffer is one of it.
            self.buffers.get(i).is_none_or(|b| unsafe { vop_buf_busy(self.raw, b) != 0 })
        }

        /// Makes a picture of the chip's decoder the wallpaper.
        fn show_frame(&mut self, p: &Picture) -> io::Result<()> {
            let Image::Frame(f) = &**p else { return Err(Error::from(io::ErrorKind::InvalidInput)) };
            if let Some(i) = self.frames.iter().position(|x| Arc::ptr_eq(&x.0, p)) {
                let used = self.frames.remove(i);
                self.frames.push(used);
                return Ok(());
            }
            let mut b = Buffer::none();
            let pitch = [f.pitch as u32; 2];
            let offset = [0, (f.pitch * f.lines) as u32];
            // SAFETY: raw is open, the arrays have the two numbers that are
            // read, b has the layout of struct vop_buf.
            check(unsafe {
                vop_buf_import(self.raw, f.memory.as_raw_fd(), f.width as c_int & !1, f.height as c_int & !1, f.fourcc, pitch.as_ptr(), offset.as_ptr(), &raw mut b)
            })?;
            self.frames.push((p.clone(), b, f.middle(self.width, self.height).map(|v| v as c_int)));
            Ok(())
        }

        /// Gives back the pictures that are not to be seen any more.
        fn drop_frames(&mut self, keep_last: bool) {
            let raw = self.raw;
            let last = self.frames.len().wrapping_sub(1);
            let mut i = 0;
            self.frames.retain_mut(|(_, b, _)| {
                i += 1;
                // SAFETY: raw is open and b is one of it; after it is freed
                // nobody uses it.
                let keep = (keep_last && i - 1 == last) || unsafe { vop_buf_busy(raw, b) != 0 };
                if !keep {
                    // SAFETY: as above.
                    unsafe { vop_buf_free(raw, b) };
                }
                keep
            });
        }

        fn plane(&mut self, plane: c_int, i: usize) -> io::Result<()> {
            let Some(b) = self.buffers.get(i) else { return Err(Error::from(io::ErrorKind::InvalidInput)) };
            // SAFETY: as in is_busy; no rectangles: all of the buffer.
            check(unsafe { vop_plane(self.raw, plane, b, null(), null()) })
        }
    }

    impl Panel for Vop {
        fn busy(&self, buffer: usize) -> bool {
            self.is_busy(buffer)
        }
        fn write(&mut self, buffer: usize, x: usize, y: usize, pixels: &[u32]) {
            self.put(buffer, x, y, pixels);
        }
        fn copy(&mut self, from: usize, to: usize, rows: &[Rows]) -> bool {
            let Some((fd, numbers)) = &self.copier else { return false };
            // SAFETY: the numbers belong to buffers of this size, the rows
            // are inside them (paint.rs), and rga.c looks at their count. It
            // returns when the copier is done.
            let r = unsafe { pm_rga_rows(fd.as_raw_fd(), numbers[from], numbers[to], &self.buffers[to], rows.as_ptr(), rows.len() as c_int) };
            r == 0
        }
        fn wallpaper(&mut self, p: Option<&Picture>) -> io::Result<()> {
            self.frame_shown = p.is_some_and(|p| matches!(**p, Image::Frame(_)));
            if let Some(p) = p.filter(|_| self.frame_shown) {
                self.show_frame(p).inspect_err(|_| self.frame_shown = false)?;
                self.drop_frames(true);
                return Ok(());
            }
            self.drop_frames(false);
            let pixels = p.and_then(|p| if let Image::Pixels(p) = &**p { Some(p) } else { None });
            // Called while nothing is pending: one of the two is free.
            let Some(i) = (BUFFERS..BUFFERS + 2).find(|i| !self.is_busy(*i)) else {
                return Err(Error::from(io::ErrorKind::ResourceBusy));
            };
            let black = vec![0; self.width];
            for y in 0..self.height {
                match pixels.and_then(|p| p.chunks(self.width).nth(y)) {
                    Some(row) => self.put(i, 0, y, row),
                    None => {
                        self.put(i, 0, y, &black);
                        crate::paint::pause();
                    }
                }
            }
            self.wallpaper = i;
            Ok(())
        }
        fn commit(&mut self, buffer: usize) -> io::Result<()> {
            // Both, for the first one after a resume.
            match self.frames.last().filter(|_| self.frame_shown) {
                // SAFETY: raw is open, the buffer is one of it, and the part
                // of it lives through the call; all of the screen.
                Some((_, b, part)) => check(unsafe { vop_plane(self.raw, 0, b, part, null()) })?,
                None => self.plane(0, self.wallpaper)?,
            }
            self.plane(1, buffer)?;
            // SAFETY: raw is open.
            check(unsafe { vop_commit(self.raw) })
        }
        fn pending(&self) -> bool {
            // SAFETY: raw is open.
            unsafe { vop_pending(self.raw) != 0 }
        }
        fn news(&mut self) -> io::Result<Option<i64>> {
            // SAFETY: raw is open.
            let n = unsafe { vop_dispatch(self.raw) };
            check(n)?;
            let mut us = 0;
            // SAFETY: us has the room; the number is not wanted.
            unsafe { vop_last_flip(self.raw, std::ptr::null_mut(), &raw mut us) };
            Ok((n > 0).then_some(us))
        }
        fn fd(&self) -> RawFd {
            // SAFETY: raw is open.
            unsafe { vop_fd(self.raw) }
        }
        fn suspend(&mut self) {
            if !self.away {
                // SAFETY: raw is open. An error means that the screen is
                // gone already.
                unsafe { vop_suspend(self.raw) };
                self.away = true;
                // Contiguous memory is scarce, and others need it.
                self.frame_shown = false;
                self.drop_frames(false);
            }
        }
        fn resume(&mut self) -> io::Result<()> {
            if self.away {
                // SAFETY: raw is open.
                check(unsafe { vop_resume(self.raw) })?;
                self.away = false;
            }
            Ok(())
        }
    }

    impl Drop for Vop {
        fn drop(&mut self) {
            // SAFETY: raw is open until vop_close, which comes last; the old
            // picture comes first, so that the screen never goes black.
            unsafe {
                if !self.away {
                    vop_restore(self.raw);
                }
                for b in self.buffers.iter_mut().chain(self.frames.iter_mut().map(|f| &mut f.1)) {
                    vop_buf_free(self.raw, b);
                }
                vop_close(self.raw);
            }
        }
    }
}
pub use ffi::Vop;

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::font::{Font, SIZES};
    use crate::front::{Cursor, View, COMPOSED, SOLID};
    use term::*;

    /// A display in memory; a vsync comes when it is told to.
    pub struct Memory {
        pub buffers: Vec<Vec<u32>>,
        pub wallpaper: Option<Picture>,
        pub width: usize,
        now: Option<usize>,
        next: Option<(usize, Option<Picture>)>,
        staged: Option<Picture>,
        pub copies: usize,
    }
    impl Memory {
        pub fn new(width: usize, height: usize) -> Memory {
            let buffers = vec![vec![0xdead_beef; width * height]; BUFFERS];
            Memory { buffers, wallpaper: None, width, now: None, next: None, staged: None, copies: 0 }
        }
        pub fn vsync(&mut self) {
            if let Some((b, w)) = self.next.take() {
                (self.now, self.wallpaper) = (Some(b), w);
            }
        }
        pub fn shown(&self) -> &[u32] {
            &self.buffers[self.now.unwrap()]
        }
    }
    impl Panel for Memory {
        fn busy(&self, b: usize) -> bool {
            self.now == Some(b) || self.next.as_ref().is_some_and(|n| n.0 == b)
        }
        fn write(&mut self, b: usize, x: usize, y: usize, pixels: &[u32]) {
            assert!(!self.busy(b), "drawn on while it is shown");
            self.buffers[b][y * self.width + x..][..pixels.len()].copy_from_slice(pixels);
        }
        fn copy(&mut self, from: usize, to: usize, rows: &[Rows]) -> bool {
            assert!(from != to && !self.busy(to), "drawn on while it is shown");
            // Not always, so that both ways are taken.
            self.copies += 1;
            if self.copies.is_multiple_of(4) {
                return false;
            }
            for r in rows {
                let part = |y: i32| y as usize * self.width..(y + r.count) as usize * self.width;
                let old = self.buffers[from][part(r.from)].to_vec();
                self.buffers[to][part(r.to)].copy_from_slice(&old);
            }
            true
        }
        fn wallpaper(&mut self, p: Option<&Picture>) -> io::Result<()> {
            self.staged = p.cloned();
            Ok(())
        }
        fn commit(&mut self, b: usize) -> io::Result<()> {
            assert!(self.next.is_none(), "two at once");
            self.next = Some((b, self.staged.clone()));
            Ok(())
        }
        fn pending(&self) -> bool {
            self.next.is_some()
        }
        fn news(&mut self) -> io::Result<Option<i64>> {
            Ok(None)
        }
        fn fd(&self) -> RawFd {
            -1
        }
        fn suspend(&mut self) {}
        fn resume(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub struct Random(pub u64);
    impl Random {
        pub fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % n
        }
    }

    fn random_cell(r: &mut Random, view: &mut View) -> Cell {
        const CHARS: [char; 16] = ['a', 'g', '日', '本', '語', '─', '█', '▒', '①', 'é', ' ', '\u{3000}', 'W', '😀', '\u{e0b0}', 'ｶ'];
        let c = CHARS[r.below(16)];
        let colors = [0, 0, 0, COLOR_INDEX | 1, COLOR_INDEX | 12, COLOR_INDEX | 200, COLOR_RGB | 0x123456, COLOR_RGB | 0xffffff];
        let attr = [0, 0, 0, BOLD, ITALIC, UNDERLINE, REVERSE, DIM, STRIKE, HIDDEN, SOLID, COMPOSED, BOLD | REVERSE][r.below(13)];
        let mut cell = Cell { ch: c as u32, fg: colors[r.below(8)], bg: colors[r.below(8)], attr, width: char_width(c) as u8 };
        if r.below(12) == 0 && cell.width == 2 {
            view.clusters.push(Cluster::new(&['か' as u32, [0x3099, 0x301, 0x200d][r.below(3)]]));
            cell.ch = CLUSTER | (view.clusters.len() - 1) as u32;
        }
        cell
    }

    fn put(view: &mut View, x: usize, y: usize, c: Cell) {
        let (cols, at) = (view.cols, y * view.cols + x);
        if c.width == 2 && x + 1 == cols {
            return;
        }
        // As the terminal does: half of a wide character cannot stay.
        for i in [at, at + c.width as usize - 1] {
            match view.cells[i].width {
                0 => view.cells[i - 1] = Cell::BLANK,
                2 => view.cells[i + 1] = Cell::BLANK,
                _ => {}
            }
        }
        view.cells[at] = c;
        if c.width == 2 {
            view.cells[at + 1] = Cell { ch: 0, width: 0, ..c };
        }
    }

    /// Random changes, scrolling, sizes and vsyncs: what is on the screen in
    /// the end is what drawing it all anew gives.
    #[test]
    fn parts_give_the_whole() {
        let (w, h) = (331, 177);
        let mut pictures = 0;
        for seed in 1..=6 {
            let mut r = Random(seed);
            let mut canvas = Painter::new(w, h, Font::new(SIZES[seed as usize % 5]).expect("fonts"));
            let mut screen = Screen::new(Memory::new(w, h), w, h);
            let mut view = View::default();
            view.clear(canvas.size().0, canvas.size().1);
            for round in 0..700 {
                let (cols, rows) = (view.cols, view.rows);
                match r.below(14) {
                    0 => {
                        let (n, top, down) = (1 + r.below(3), r.below(rows - 3), r.below(2) == 0);
                        let blank = vec![Cell::BLANK; cols * n];
                        let part = &mut view.cells[top * cols..];
                        if down {
                            part.rotate_right(n * cols);
                            part[..n * cols].copy_from_slice(&blank);
                        } else {
                            part.rotate_left(n * cols);
                            let end = part.len();
                            part[end - n * cols..].copy_from_slice(&blank);
                        }
                    }
                    1 if r.below(4) == 0 => {
                        let mut font = Font::new(SIZES[r.below(5)]).expect("fonts");
                        std::mem::swap(&mut canvas.font, &mut font);
                        view.clear(canvas.size().0, canvas.size().1);
                        canvas.redraw();
                    }
                    2 if r.below(3) == 0 => canvas.set_brightness(r.below(101) as u8, r.below(2) == 0),
                    3 => {
                        let shape = r.below(7) as u8;
                        view.cursor = (r.below(5) > 0).then(|| Cursor { x: r.below(cols), y: r.below(rows), shape });
                    }
                    4 => screen.set_wallpaper((r.below(3) > 0).then(|| Arc::new(Image::Pixels(vec![round; w * h])))),
                    _ => {
                        for _ in 0..r.below(20) {
                            let c = random_cell(&mut r, &mut view);
                            put(&mut view, r.below(cols), r.below(rows), c);
                        }
                    }
                }
                if view.cursor.is_some_and(|c| c.x >= view.cols || c.y >= view.rows) {
                    view.cursor = None;
                }
                canvas.draw(&view);
                screen.show(&mut canvas);
                if r.below(3) > 0 {
                    screen.panel.vsync();
                    screen.go_on();
                }
                if r.below(5) == 0 {
                    // Everything arrives.
                    screen.panel.vsync();
                    screen.go_on();
                    screen.panel.vsync();
                    let mut whole = Painter::new(w, h, Font::new(canvas.font.size()).expect("fonts"));
                    whole.like(&canvas);
                    whole.draw(&view);
                    for y in 0..h {
                        assert_eq!(screen.panel.shown()[y * w..][..w], *whole.row(y), "seed {seed}, round {round}, row {y}");
                    }
                    pictures += 1;
                }
            }
            let c = &screen.counts;
            assert!(c.failed == 0 && c.skipped > 20 && c.shown > 300 && screen.panel.copies > 10, "{c:?} {}", screen.panel.copies);
        }
        assert!(pictures > 700, "{pictures}");
    }

    /// The bar at the top while the battery and the input method change: each
    /// buffer is as if it had been drawn anew.
    #[test]
    fn the_bar_in_every_buffer() {
        let (w, h) = (1024, 600);
        let font = || Font::new(18).expect("fonts");
        let mut canvas = Painter::new(w, h, font());
        let mut screen = Screen::new(Memory::new(w, h), w, h);
        let (cols, rows) = canvas.size();
        let mut ui = crate::ui::Ui::new("pomera".into(), None);
        let (mut view, frame) = (View::default(), crate::shm::Frame::default());
        for n in (0..=100).rev() {
            ui.show_time_for_test((10, n as u32 % 60), &n.to_string());
            for ime in ["A", "あ", "A"] {
                ui.compose(&mut view, &frame, (cols, rows), Some(ime));
                canvas.draw(&view);
                screen.show(&mut canvas);
                screen.panel.vsync();
                screen.go_on();
                screen.panel.vsync();
                let mut whole = Painter::new(w, h, font());
                whole.like(&canvas);
                whole.draw(&view);
                for y in 0..22 {
                    assert_eq!(screen.panel.shown()[y * w..][..w], *whole.row(y), "{n} {ime} row {y}");
                }
            }
        }
        if let Some(path) = std::env::var_os("POMETERM_BAR") {
            let text: Vec<String> = (0..20).map(|y| canvas.row(y).iter().map(|p| format!("{p:08x}")).collect::<Vec<_>>().join(" ")).collect();
            std::fs::write(path, text.join("\n")).unwrap();
        }
    }
}
