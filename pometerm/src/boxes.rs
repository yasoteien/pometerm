// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Lines, blocks and the arrows of the tabs, drawn to fill their cell: in a
//! font they would leave gaps. All of them are masks, a byte per pixel.

use std::f32::consts::FRAC_PI_2;

/// The right end of a tab, its left end, and the dot of a tab that calls.
pub const ARROW: char = '\u{e0b0}';
pub const NOTCH: char = '\u{e0d7}';
pub const DOT: char = '\u{e0e0}';

/// U+2500 to U+257F by their arms: left, right, up, down; 0 none, 1 light,
/// 2 heavy, 3 double. The dashes, arcs and diagonals (0000) come below.
#[rustfmt::skip]
const ARMS: [[u8; 4]; 128] = {
    const T: &[u8; 640] = b"\
1100 2200 0011 0022 0000 0000 0000 0000 0000 0000 0000 0000 0101 0201 0102 0202 \
1001 2001 1002 2002 0110 0210 0120 0220 1010 2010 1020 2020 0111 0211 0121 0112 \
0122 0221 0212 0222 1011 2011 1021 1012 1022 2021 2012 2022 1101 2101 1201 2201 \
1102 2102 1202 2202 1110 2110 1210 2210 1120 2120 1220 2220 1111 2111 1211 2211 \
1121 1112 1122 2121 1221 2112 1212 2221 2212 2122 1222 2222 0000 0000 0000 0000 \
3300 0033 0301 0103 0303 3001 1003 3003 0310 0130 0330 3010 1030 3030 0311 0133 \
0333 3011 1033 3033 3301 1103 3303 3310 1130 3330 3311 1133 3333 0000 0000 0000 \
0000 0000 0000 0000 1000 0010 0100 0001 2000 0020 0200 0002 1200 0012 2100 0021 ";
    let mut out = [[0; 4]; 128];
    let mut i = 0;
    while i < 512 {
        out[i / 4][i % 4] = T[i / 4 * 5 + i % 4] - b'0';
        i += 1;
    }
    out
};

struct Mask<'a> {
    w: i32,
    h: i32,
    px: &'a mut [u8],
}

impl Mask<'_> {
    fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, v: u8) {
        for y in y0.max(0)..y1.min(self.h) {
            for x in x0.max(0)..x1.min(self.w) {
                self.px[(y * self.w + x) as usize] = v;
            }
        }
    }
    /// Pixels get what `inside` says of their middle, from 0 to 1.
    fn shape(&mut self, inside: impl Fn(f32, f32) -> f32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let v = inside(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
                self.px[(y * self.w + x) as usize] = (v * 255.0 + 0.5) as u8;
            }
        }
    }
}

/// Draws c into a mask that is all 0. False: not one of these characters.
pub fn draw(c: u32, w: usize, h: usize, px: &mut [u8]) -> bool {
    const TAB: [u32; 3] = [ARROW as u32, NOTCH as u32, DOT as u32];
    let (fw, fh) = (w as f32, h as f32);
    let mut m = Mask { w: w as i32, h: h as i32, px };
    // How far the point of an arrow reaches at this height.
    let point = |y: f32| (fw - 1.0) * (1.0 - (2.0 * y / fh - 1.0).abs());
    match c {
        0x2500..=0x257f => lines(&mut m, c),
        0x2580..=0x259f => blocks(&mut m, c),
        _ if c == TAB[0] => m.shape(|x, y| point(y) - x + 1.0),
        _ if c == TAB[1] => m.shape(|x, y| x - point(y)),
        _ if c == TAB[2] => m.shape(|x, y| fw * 0.4 + 0.5 - (x - fw / 2.0).hypot(y - fh / 2.0)),
        _ => return false,
    }
    true
}

fn lines(m: &mut Mask, n: u32) {
    let (w, h) = (m.w, m.h);
    let light = (h / 16).max(1);
    let (cx, cy) = ((w - light) / 2, (h - light) / 2);
    let half = light as f32 / 2.0;
    match n {
        0x2504..=0x250b | 0x254c..=0x254f => {
            let parts = match n {
                0x2504..=0x2507 => 3,
                0x2508..=0x250b => 4,
                _ => 2,
            };
            let more = if n & 1 == 0 { 0 } else { 1 };
            let upright = n & 2 != 0;
            let long = if upright { h } else { w };
            let gap = (long / parts / 3).max(1);
            for i in 0..parts {
                let (a, b) = (long * i / parts, long * (i + 1) / parts - gap);
                if upright {
                    m.fill(cx - more, a, cx + light + more, b, 255);
                } else {
                    m.fill(a, cy - more, b, cy + light + more, 255);
                }
            }
        }
        0x256d..=0x2570 => {
            // A quarter of a circle between two straight ends.
            let (right, down) = (matches!(n, 0x256d | 0x2570), matches!(n, 0x256d | 0x256e));
            let (mx, my) = (cx as f32 + half, cy as f32 + half);
            let r = mx.min(w as f32 - mx) - 0.5; // straight at the edge
            let (sx, sy) = (if right { 1.0 } else { -1.0 }, if down { 1.0 } else { -1.0 });
            m.shape(|x, y| {
                let (dx, dy) = ((x - mx) * sx, (y - my) * sy);
                let far = if dx < r && dy < r {
                    let angle = (r - dy).atan2(r - dx);
                    if (0.0..=FRAC_PI_2).contains(&angle) {
                        ((r - dx).hypot(r - dy) - r).abs()
                    } else {
                        f32::MAX
                    }
                } else if dy >= r {
                    dx.abs()
                } else {
                    dy.abs()
                };
                half + 0.5 - far
            });
        }
        0x2571..=0x2573 => {
            let (fw, fh) = (w as f32, h as f32);
            let long = fw.hypot(fh);
            m.shape(|x, y| {
                let up = (x * fh + y * fw - fw * fh).abs() / long;
                let down = (x * fh - y * fw).abs() / long;
                half + 0.5
                    - match n {
                        0x2571 => up,
                        0x2572 => down,
                        _ => up.min(down),
                    }
            });
        }
        _ => {
            let [l, r, u, d] = ARMS[(n - 0x2500) as usize];
            arms(m, (cx, w), cy, light, [l, r, u, d], false);
            arms(m, (cy, h), cx, light, [u, d, l, r], true);
        }
    }
}

/// The two arms along one axis: (middle, length) of it, and the middle of the
/// other one. The arms are: before, after, and the two across.
fn arms(m: &mut Mask, (mid, long): (i32, i32), other: i32, light: i32, [before, after, low, high]: [u8; 4], upright: bool) {
    let mut fill = |a: i32, b: i32, at: i32, t: i32| {
        if upright {
            m.fill(at, a, at + t, b, 255);
        } else {
            m.fill(a, at, b, at + t, 255);
        }
    };
    let across = low.max(high);
    // How far a line goes over the middle, to meet the lines across.
    let reach = |side: u8, there: u8| match (side, there) {
        (3, _) => -light,    // up to the nearer line of a double one
        (0, 3) => light,     // round the outer corner
        _ if across == 2 => 1, // up to the edge of a heavy one
        _ => 0,
    };
    for (arm, opposite, is_after) in [(before, after, false), (after, before, true)] {
        let mut line = |at: i32, t: i32, over: i32| {
            if is_after {
                fill(mid - over, long, at, t);
            } else {
                fill(0, mid + light + over, at, t);
            }
        };
        match arm {
            0 => {}
            3 => {
                line(other - light, light, reach(low, high));
                line(other + light, light, reach(high, low));
            }
            _ => {
                let more = if arm == 2 { 1 } else { 0 };
                // Against the side of a double line it ends; a cross it passes.
                let over = if (low, high, opposite) == (3, 3, 0) { -light } else { reach(0, across) };
                line(other - more, light + 2 * more, over);
            }
        }
    }
}

fn blocks(m: &mut Mask, n: u32) {
    let (w, h) = (m.w, m.h);
    let eighths = |long: i32, i: u32| (long * i as i32 + 4) / 8;
    let (hw, hh) = (eighths(w, 4), eighths(h, 4));
    match n {
        0x2580 => m.fill(0, 0, w, h - hh, 255),
        0x2581..=0x2588 => m.fill(0, h - eighths(h, n - 0x2580), w, h, 255),
        0x2589..=0x258f => m.fill(0, 0, eighths(w, 0x2590 - n), h, 255),
        0x2590 => m.fill(hw, 0, w, h, 255),
        0x2591..=0x2593 => m.fill(0, 0, w, h, ((n - 0x2590) * 64) as u8),
        0x2594 => m.fill(0, 0, w, eighths(h, 1), 255),
        0x2595 => m.fill(w - eighths(w, 1), 0, w, h, 255),
        _ => {
            // Quarters: upper left, upper right, lower left, lower right.
            const Q: [u8; 10] = [0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111];
            let q = Q[(n - 0x2596) as usize];
            let hh = h - hh;
            for (bit, x0, y0, x1, y1) in [(8, 0, 0, hw, hh), (4, hw, 0, w, hh), (2, 0, hh, hw, h), (1, hw, hh, w, h)] {
                if q & bit != 0 {
                    m.fill(x0, y0, x1, y1, 255);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const SIZES: [(usize, usize); 5] = [(8, 18), (9, 20), (10, 22), (11, 24), (12, 26)];

    fn mask(c: u32, w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0; w * h];
        assert!(draw(c, w, h, &mut px));
        px
    }

    /// Two cells that both have an arm at their common edge must have it at
    /// the same pixels, or lines would show a step.
    #[test]
    fn neighbours_meet() {
        for (w, h) in SIZES {
            let mut edges: [HashMap<u8, Vec<u8>>; 2] = Default::default();
            for (i, arms) in ARMS.iter().enumerate().filter(|(_, a)| a.iter().any(|v| *v != 0)) {
                let px = mask(0x2500 + i as u32, w, h);
                let column = |x: usize| (0..h).map(|y| px[y * w + x]).collect::<Vec<u8>>();
                let row = |y: usize| px[y * w..][..w].to_vec();
                for (axis, arm, edge) in [(0, arms[0], column(0)), (0, arms[1], column(w - 1)), (1, arms[2], row(0)), (1, arms[3], row(h - 1))] {
                    assert_eq!(edge.iter().any(|v| *v != 0), arm != 0, "{:x} {w}x{h}", 0x2500 + i);
                    if arm != 0 {
                        assert_eq!(edges[axis].entry(arm).or_insert(edge.clone()), &edge, "{:x} {w}x{h}", 0x2500 + i);
                    }
                }
            }
            for (c, right, down) in [(0x256d, true, true), (0x256e, false, true), (0x256f, false, false), (0x2570, true, false)] {
                let px = mask(c, w, h);
                let x = if right { w - 1 } else { 0 };
                let y = if down { h - 1 } else { 0 };
                assert_eq!((0..h).map(|y| px[y * w + x]).collect::<Vec<u8>>(), edges[0][&1], "{c:x} {w}x{h}");
                assert_eq!(px[y * w..][..w].to_vec(), edges[1][&1], "{c:x} {w}x{h}");
            }
        }
    }

    #[test]
    fn blocks_fill_the_cell() {
        for (w, h) in SIZES {
            assert!(mask(0x2588, w, h).iter().all(|v| *v == 255));
            for (a, b) in [(0x2580, 0x2584), (0x258c, 0x2590), (0x2598, 0x259f), (0x259a, 0x259e), (0x2596, 0x259c), (0x2597, 0x259b), (0x259d, 0x2599)] {
                let (a, b) = (mask(a, w, h), mask(b, w, h));
                assert!(a.iter().zip(&b).all(|(a, b)| *a as u32 + *b as u32 == 255), "{w}x{h}");
            }
        }
    }
}
