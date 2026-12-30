// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! A JPEG through the decoder of the Pomera's chip. What comes out can be
//! shown as it is: the display scales it and cuts it.
#![allow(unsafe_code)]

use std::ffi::c_int;
use std::os::fd::{FromRawFd, OwnedFd};

/// struct pm_frame.
#[repr(C)]
struct Raw {
    dmabuf: i32,
    width: i32,
    height: i32,
    lines: i32,
    pitch: u32,
    fourcc: u32,
}
extern "C" {
    fn pm_vpu_jpeg(data: *const u8, size: usize, most: usize, out: *mut Raw) -> c_int;
}

/// A decoded picture: light, then colours, in contiguous memory.
#[derive(Debug)]
pub struct Frame {
    pub memory: OwnedFd,
    pub width: usize,
    pub height: usize,
    /// Rows of light before the colours begin.
    pub lines: usize,
    pub pitch: usize,
    pub fourcc: u32,
}

/// None: this one is for libjpeg, whatever the reason. most: bytes that the
/// picture may take.
pub fn decode(data: &[u8], most: usize) -> Option<Frame> {
    // The chip does not tell when the end is missing.
    let end = data.iter().rposition(|b| *b != 0)?;
    if !data[..=end].ends_with(b"\xff\xd9") {
        return None;
    }
    let mut r = Raw { dmabuf: -1, width: 0, height: 0, lines: 0, pitch: 0, fourcc: 0 };
    // SAFETY: the pointer and the size are of one slice, r has the layout of
    // struct pm_frame.
    if unsafe { pm_vpu_jpeg(data.as_ptr(), data.len(), most, &raw mut r) } != 0 {
        return None;
    }
    // SAFETY: it worked, so the descriptor is open and ours.
    let memory = unsafe { OwnedFd::from_raw_fd(r.dmabuf) };
    Some(Frame { memory, width: r.width as usize, height: r.height as usize, lines: r.lines as usize, pitch: r.pitch as usize, fourcc: r.fourcc })
}

impl Frame {
    /// The part in the middle with the form of the screen: x, y, width and
    /// height, all even.
    pub fn middle(&self, width: usize, height: usize) -> [usize; 4] {
        let (w, h) = (self.width, self.height);
        let (w, h) = if w * height > h * width { (h * width / height, h) } else { (w, w * height / width) };
        let (w, h) = ((w & !1).max(2), (h & !1).max(2));
        [((self.width - w) / 2) & !1, ((self.height - h) / 2) & !1, w, h]
    }
    pub fn bytes(&self) -> usize {
        self.pitch * self.lines * 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    fn frame(width: usize, height: usize) -> Frame {
        Frame { memory: std::fs::File::open("/dev/null").unwrap().into(), width, height, lines: height, pitch: width, fourcc: 0 }
    }

    #[test]
    fn the_middle() {
        assert_eq!(frame(1024, 600).middle(1024, 600), [0, 0, 1024, 600]);
        assert_eq!(frame(1920, 1080).middle(1024, 600), [38, 0, 1842, 1080]);
        assert_eq!(frame(600, 2000).middle(1024, 600), [0, 824, 600, 350]);
        for (w, h) in [(48, 48), (49, 8176), (8176, 51), (333, 777)] {
            let [x, y, mw, mh] = frame(w, h).middle(1024, 600);
            assert!(x + mw <= w && y + mh <= h && (x | y | mw | mh) % 2 == 0, "{w}x{h}");
        }
    }

    /// On a machine with the chip: the same picture as from libjpeg.
    /// POMETERM_TEST_JPEG: a file (1024 x 600).
    #[test]
    fn like_libjpeg() {
        let Some(path) = std::env::var_os("POMETERM_TEST_JPEG") else { return };
        let data = std::fs::read(path).unwrap();
        let f = decode(&data, 8 << 20).expect("no decoder, or not for it");
        let size = f.pitch * f.lines * 3 / 2;
        // SAFETY: a new mapping of the whole picture, only read, and left to
        // the end of the process.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ, libc::MAP_SHARED, f.memory.as_raw_fd(), 0) };
        assert_ne!(p, libc::MAP_FAILED);
        // SAFETY: as above.
        let yuv = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), size) }.to_vec();
        let rgb = crate::image::rgb(&data, f.width, f.height).unwrap();
        // What the display makes of it (BT.601, 0 to 255, as in JFIF), each
        // colour for four pixels. libjpeg smooths the colours: look at the
        // mean of the differences, too.
        let (mut worst, mut sum) = (0f32, 0f32);
        for y in 0..f.height {
            for x in 0..f.width {
                let l = yuv[y * f.pitch + x] as f32;
                let c = f.pitch * f.lines + y / 2 * f.pitch + x / 2 * 2;
                let (cb, cr) = (yuv[c] as f32 - 128.0, yuv[c + 1] as f32 - 128.0);
                let chip = [l + 1.402 * cr, l - 0.344136 * cb - 0.714136 * cr, l + 1.772 * cb];
                for (a, b) in chip.iter().zip(&rgb[(y * f.width + x) * 3..]) {
                    let d = (a.clamp(0.0, 255.0) - *b as f32).abs();
                    worst = worst.max(d);
                    sum += d;
                }
            }
        }
        let mean = sum / (f.width * f.height * 3) as f32;
        println!("largest difference {worst:.0}, mean {mean:.2} of 255");
        assert!(mean < 2.0);
    }
}
