// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Pictures from files, as large as the screen: cut in the middle so that
//! they cover it, turned as the camera was held, with 16 bits for a pixel.
//! They are read row by row; even a very large photograph takes little
//! memory.

use std::collections::VecDeque;

/// The layer over image.c.
#[allow(unsafe_code)]
mod ffi {
    use std::ffi::{c_char, c_int, CStr};
    use std::marker::PhantomData;

    /// struct pm_image.
    #[repr(C)]
    struct Raw {
        _private: [u8; 0],
    }
    extern "C" {
        fn pm_image_open(data: *const u8, size: usize, w: c_int, h: c_int, most: usize) -> *mut Raw;
        fn pm_image_error(m: *const Raw) -> *const c_char;
        fn pm_image_width(m: *const Raw) -> c_int;
        fn pm_image_height(m: *const Raw) -> c_int;
        fn pm_image_row(m: *mut Raw, to: *mut u8) -> c_int;
        fn pm_image_close(m: *mut Raw);
    }

    /// A picture that is being read.
    pub struct Rows<'a> {
        raw: *mut Raw,
        pub width: usize,
        pub height: usize,
        /// The decoder goes on reading the data.
        data: PhantomData<&'a [u8]>,
    }

    impl Rows<'_> {
        /// w, h: a JPEG that is larger may be given smaller, but not below.
        pub fn open(data: &[u8], w: usize, h: usize) -> Result<Rows<'_>, String> {
            // SAFETY: the pointer and the size are of one slice, which the
            // lifetime of the result keeps.
            let raw = unsafe { pm_image_open(data.as_ptr(), data.len(), w as c_int, h as c_int, super::most_memory()) };
            if raw.is_null() {
                return Err("out of memory".into());
            }
            let mut r = Rows { raw, width: 0, height: 0, data: PhantomData };
            r.error()?;
            // SAFETY: raw is open.
            (r.width, r.height) = unsafe { (pm_image_width(raw).max(0) as usize, pm_image_height(raw).max(0) as usize) };
            Ok(r)
        }
        fn error(&self) -> Result<(), String> {
            // SAFETY: raw is open; the text in it ends with 0 and is copied.
            let text = unsafe { CStr::from_ptr(pm_image_error(self.raw)) };
            if text.is_empty() {
                Ok(())
            } else {
                Err(text.to_string_lossy().into_owned())
            }
        }
        /// The next row: red, green, blue.
        pub fn next(&mut self, row: &mut [u8]) -> Result<(), String> {
            assert!(row.len() >= self.width * 3);
            // SAFETY: raw is open, and the row has the room for width pixels.
            match unsafe { pm_image_row(self.raw, row.as_mut_ptr()) } {
                0 => Ok(()),
                _ => self.error().and(Err("?".into())),
            }
        }
    }

    impl Drop for Rows<'_> {
        fn drop(&mut self) {
            // SAFETY: nobody uses it any more.
            unsafe { pm_image_close(self.raw) }
        }
    }
}
use ffi::Rows;

/// What a picture may take in memory while it is read.
fn most_memory() -> usize {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let free = info.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.trim().strip_suffix(" kB")?.parse::<usize>().ok());
    free.map_or(usize::MAX, |kb| (kb / 2).saturating_mul(1024)).min(160 << 20)
}

/// A picture as large as the screen, in RGB565.
pub fn read(data: &[u8], width: usize, height: usize) -> Result<Vec<u16>, String> {
    Ok(to_rgb565(&rgb(data, width, height)?, width))
}

/// The same with a byte each for red, green and blue.
pub fn rgb(data: &[u8], width: usize, height: usize) -> Result<Vec<u8>, String> {
    let turn = orientation(data);
    // From 5 on it lies on its side.
    let (w, h) = if turn >= 5 { (height, width) } else { (width, height) };
    let mut rows = Rows::open(data, w, h)?;
    let flat = fit(&mut rows, w, h)?;
    Ok(if turn == 1 { flat } else { turned(&flat, width, height, turn) })
}

/// How the camera was held (EXIF, 1 to 8), 1 when nothing tells.
pub fn orientation(data: &[u8]) -> u8 {
    find_orientation(data).filter(|o| (1..=8).contains(o)).unwrap_or(1)
}
fn find_orientation(data: &[u8]) -> Option<u8> {
    let mut rest = data.strip_prefix(b"\xff\xd8")?;
    loop {
        let (head, after) = rest.split_first_chunk::<4>()?;
        let size = (head[2] as usize) << 8 | head[3] as usize;
        if head[0] != 0xff || head[1] == 0xda {
            return None; // the picture itself begins
        }
        let part = after.get(..size.checked_sub(2)?)?;
        if let Some(tiff) = part.strip_prefix(b"Exif\0\0").filter(|_| head[1] == 0xe1) {
            let little = tiff.starts_with(b"II");
            let number = |at: usize, n: usize| -> Option<usize> {
                let b = tiff.get(at..at.checked_add(n)?)?;
                let join = |v: usize, b: &u8| v << 8 | *b as usize;
                Some(if little { b.iter().rev().fold(0, join) } else { b.iter().fold(0, join) })
            };
            let entries = number(4, 4)?;
            let count = number(entries, 2)?;
            let tag = (0..count).map(|i| entries + 2 + i * 12).find(|e| number(*e, 2) == Some(0x0112))?;
            return number(tag + 8, 2).map(|v| v as u8);
        }
        rest = &after[size - 2..];
    }
}

/// The parts of the old pixels that each new one is made of: the first one,
/// and how much of it and of the next ones.
fn weights(from: usize, to: usize, scale: f32) -> Vec<(usize, Vec<f32>)> {
    let start = (from as f32 - to as f32 * scale) / 2.0;
    let reach = scale.max(1.0);
    let one = |i: usize| {
        let middle = start + (i as f32 + 0.5) * scale - 0.5;
        let last = ((middle + reach).floor().max(0.0) as usize).min(from - 1);
        let first = ((middle - reach).ceil().max(0.0) as usize).min(last);
        let w: Vec<f32> = (first..=last).map(|x| (1.0 - (x as f32 - middle).abs() / reach).max(1e-6)).collect();
        let sum: f32 = w.iter().sum();
        (first, w.into_iter().map(|w| w / sum).collect())
    };
    (0..to).map(one).collect()
}

/// Scales so that all of the new size is covered, and cuts the rest off
/// evenly.
fn fit(rows: &mut Rows, width: usize, height: usize) -> Result<Vec<u8>, String> {
    let (w, h) = (rows.width, rows.height);
    if w == 0 || h == 0 {
        return Err("0x0".into());
    }
    let scale = (w as f32 / width as f32).min(h as f32 / height as f32);
    let same = (w, h) == (width, height);
    let (columns, lines) = (weights(w, width, scale), weights(h, height, scale));
    let mut row = vec![0; w * 3];
    let mut out = Vec::with_capacity(width * height * 3);
    // Rows that are as wide as the new ones: the number of the first one,
    // and those that the next new row needs.
    let mut first_kept = 0;
    let mut kept: VecDeque<Vec<f32>> = VecDeque::new();
    let mut read = 0;
    for (first, parts) in &lines {
        while read < first + parts.len() {
            rows.next(&mut row)?;
            if same {
                out.extend_from_slice(&row);
            } else if read >= *first {
                let narrow = columns.iter().flat_map(|(x, ws)| {
                    let old = &row[x * 3..][..ws.len() * 3];
                    [0, 1, 2].map(|c| ws.iter().zip(old[c..].iter().step_by(3)).map(|(w, p)| w * *p as f32).sum::<f32>())
                });
                kept.push_back(narrow.collect());
            } else {
                first_kept = read + 1;
            }
            read += 1;
        }
        if same {
            continue;
        }
        while first_kept < *first && !kept.is_empty() {
            kept.pop_front();
            first_kept += 1;
        }
        let parts: Vec<(f32, &[f32])> = parts.iter().copied().zip(kept.iter().map(|k| &k[..])).collect();
        out.extend((0..width * 3).map(|i| (parts.iter().map(|(w, k)| w * k[i]).sum::<f32>() + 0.5) as u8));
    }
    Ok(out)
}

/// Turns a picture by its orientation; width and height are the new ones.
fn turned(old: &[u8], width: usize, height: usize, turn: u8) -> Vec<u8> {
    let old_width = if turn >= 5 { height } else { width };
    let mut out = Vec::with_capacity(old.len());
    for y in 0..height {
        for x in 0..width {
            let (right, down) = (width - 1 - x, height - 1 - y);
            let (ox, oy) = match turn {
                2 => (right, y),
                3 => (right, down),
                4 => (x, down),
                5 => (y, x),
                6 => (y, right),
                7 => (down, right),
                8 => (down, x),
                _ => (x, y),
            };
            out.extend_from_slice(&old[(oy * old_width + ox) * 3..][..3]);
        }
    }
    out
}

/// With a fine pattern in place of the lower bits, so that a smooth sky has
/// no steps.
fn to_rgb565(rgb: &[u8], width: usize) -> Vec<u16> {
    const PATTERN: [[u16; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let pixel = |(i, p): (usize, &[u8; 3])| {
        let at = PATTERN[i / width % 4][i % width % 4] as u32;
        let part = |c: u8, bits: u32| {
            let max = (1 << bits) - 1;
            ((c as u32 * max * 16 / 255 + at) / 16).min(max) as u16
        };
        part(p[0], 5) << 11 | part(p[1], 6) << 5 | part(p[2], 5)
    };
    rgb.as_chunks::<3>().0.iter().enumerate().map(pixel).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_file(w: usize, h: usize, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
        e.set_color(color);
        e.write_header().unwrap().write_image_data(data).unwrap();
        out
    }
    fn red(p: u16) -> f32 {
        (p >> 11) as f32 / 31.0
    }

    #[test]
    fn any_size_covers_the_screen() {
        for (w, h) in [(64, 48), (10, 7), (33, 200), (1, 1), (3000, 2), (2, 3000), (32, 18), (31, 18), (300, 169)] {
            // A ramp to the right, the same in every row.
            let rgb: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 255 / w.max(2)) as u8, 200, 7]).collect();
            let data = png_file(w, h, png::ColorType::Rgb, &rgb);
            let out = fit(&mut Rows::open(&data, 32, 18).unwrap(), 32, 18).unwrap();
            assert_eq!(out.len(), 32 * 18 * 3);
            assert!(out.chunks(3).all(|p| p[1] == 200 && p[2] == 7), "{w}x{h}");
            let mean = |v: &[u8]| v.chunks(3).map(|p| p[0] as f32).sum::<f32>() / (v.len() / 3) as f32;
            assert!((mean(&rgb) - mean(&out)).abs() < 5.0, "{w}x{h}: {} {}", mean(&rgb), mean(&out));
            assert!(out[..32 * 3].chunks(3).map(|p| p[0]).is_sorted());
        }
    }

    #[test]
    fn kinds_of_png() {
        use png::ColorType::*;
        for (color, data) in [
            (Rgba, vec![255, 0, 0, 255, 0, 255, 0, 0]),
            (Grayscale, vec![255, 0]),
            (GrayscaleAlpha, vec![255, 255, 255, 0]),
            (Rgb, vec![255, 0, 0, 0, 0, 0]),
        ] {
            let p = read(&png_file(2, 1, color, &data), 2, 1).unwrap();
            assert_eq!((p[0] >> 11, p[1]), (31, 0), "{color:?}");
        }
    }

    /// Each orientation shows the same picture when it was turned the other
    /// way before: dark on the left, light on the right, a mark at the top.
    #[test]
    fn turning() {
        let (w, h) = (6, 4);
        let want: Vec<u8> = (0..h * w).flat_map(|i| [(i % w * 40) as u8, (i / w * 60) as u8, 0]).collect();
        // The place in the file of the first row and the first column, as
        // the standard names them.
        let file_of = |turn: u8| -> Vec<u8> {
            let (fw, fh) = if turn >= 5 { (h, w) } else { (w, h) };
            let mut f = vec![0; w * h * 3];
            for fy in 0..fh {
                for fx in 0..fw {
                    let (x, y) = match turn {
                        1 => (fx, fy),                 // row 0 at the top, column 0 at the left
                        2 => (w - 1 - fx, fy),         // top, right
                        3 => (w - 1 - fx, h - 1 - fy), // bottom, right
                        4 => (fx, h - 1 - fy),         // bottom, left
                        5 => (fy, fx),                 // left, top
                        6 => (w - 1 - fy, fx),         // right, top
                        7 => (w - 1 - fy, h - 1 - fx), // right, bottom
                        _ => (fy, h - 1 - fx),         // left, bottom
                    };
                    f[(fy * fw + fx) * 3..][..3].copy_from_slice(&want[(y * w + x) * 3..][..3]);
                }
            }
            f
        };
        for turn in 1..=8 {
            assert_eq!(turned(&file_of(turn), w, h, turn), want, "{turn}");
        }
    }

    #[test]
    fn camera_notes() {
        let file = |big: bool, value: u16| {
            let n = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
            let mut t = if big { b"MM\0*\0\0\0\x08".to_vec() } else { b"II*\0\x08\0\0\0".to_vec() };
            t.extend(n(2));
            for (tag, v) in [(0x010fu16, 7u16), (0x0112, value)] {
                t.extend(n(tag));
                t.extend(n(3));
                t.extend(if big { [0, 0, 0, 1] } else { [1, 0, 0, 0] });
                t.extend(n(v));
                t.extend([0, 0]);
            }
            let mut f = b"\xff\xd8\xff\xe0\0\x04xx\xff\xe1".to_vec();
            f.extend((t.len() as u16 + 8).to_be_bytes());
            f.extend(b"Exif\0\0");
            f.extend(t);
            f.extend(b"\xff\xda\0\0");
            f
        };
        for (big, v, want) in [(true, 6, 6), (false, 8, 8), (true, 0, 1), (false, 99, 1)] {
            let f = file(big, v);
            assert_eq!(orientation(&f), want);
            for n in 0..f.len() {
                orientation(&f[..n]); // cut anywhere: no panic
            }
        }
        for bad in [&b""[..], b"\xff\xd8", b"\xff\xd8\xff\xe1\0\0", b"\xff\xd8\xff\xe1\0\x01x", b"\xff\xd8\xff\xe1\0\x10Exif\0\0II*\0\xff\xff\xff\xff"] {
            assert_eq!(orientation(bad), 1);
        }
    }

    #[test]
    fn few_colors_without_steps() {
        // The mean of 4 x 4 pixels is the colour that was asked for.
        for v in 0..=255u8 {
            let out = to_rgb565(&[v; 16 * 3], 4);
            let mean = |shift: u32, max: u32| out.iter().map(|p| (*p as u32 >> shift & max) as f32 * 255.0 / max as f32).sum::<f32>() / 16.0;
            for m in [mean(11, 31), mean(5, 63), mean(0, 31)] {
                assert!((m - v as f32).abs() <= 1.0, "{v} {m}");
            }
        }
    }

    /// Whatever is in a file, there is a picture or a reason.
    #[test]
    fn damaged_files() {
        let good = [include_bytes!("../../wallpapers/sky.jpg").to_vec(), png_file(40, 30, png::ColorType::Rgb, &[9; 3600])];
        let mut r = crate::screen::tests::Random(3);
        for g in &good {
            assert_eq!(read(g, 64, 36).unwrap().len(), 64 * 36);
            for n in [0, 1, 2, 3, 7, 8, 20, 33, g.len() / 2, g.len() - 20] {
                assert!(read(&g[..n], 64, 36).is_err(), "cut at {n}");
            }
            for _ in 0..200 {
                let mut bad = g.clone();
                for _ in 0..1 + r.below(8) {
                    let at = r.below(bad.len().min(4000));
                    bad[at] = r.below(256) as u8;
                }
                let _ = read(&bad, 64, 36);
            }
        }
        for bad in [&b"text"[..], b"\x89PNG\r\n\x1a\nxxxxxxxxxxxx", b"\xff\xd8\xff", b"GIF89a"] {
            assert!(!read(bad, 2, 1).unwrap_err().is_empty());
        }
        assert!(red(read(&good[0], 1, 1).unwrap()[0]) > 0.0);
    }
}
