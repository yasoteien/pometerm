// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Shows what the terminal makes of some output: vtdump COLS ROWS [--style] < bytes
use std::io::Read;
use term::*;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let size = |i: usize, d| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let style = args.iter().any(|a| a == "--style");
    let mut data = Vec::new();
    std::io::stdin().read_to_end(&mut data).expect("stdin");
    let mut vt = Vt::new(size(1, 80), size(2, 24), ());
    let start = std::time::Instant::now();
    let mut at = 0;
    while at < data.len() {
        at += vt.feed(&data[at..(at + 16384).min(data.len())]);
        vt.events = Default::default();
    }
    let took = start.elapsed();
    for r in 0..vt.rows() {
        if !style {
            println!("{}", vt.row_text(r).trim_end());
            continue;
        }
        // One run of equal style per item: fg/bg/attr:text
        let cells = &vt.line(r).cells()[..vt.cols()];
        let mut line = String::new();
        let mut x = 0;
        while x < cells.len() {
            let c = cells[x];
            let same = |d: &Cell| (d.fg, d.bg, d.attr) == (c.fg, c.bg, c.attr);
            let n = cells[x..].iter().take_while(|d| same(d)).count();
            let mut text = String::new();
            for d in &cells[x..x + n] {
                push_text(&mut text, d, vt.clusters());
            }
            if (c.bg, c.attr) != (0, 0) || !text.trim().is_empty() {
                line += &format!("[{x} {:x}/{:x}/{:x}]{}", c.fg, c.bg, c.attr, text.trim_end());
            }
            x += n;
        }
        println!("{line}");
    }
    let c = vt.cursor();
    eprintln!("cursor {} {} {}  {} bytes in {:?}", c.x, c.y, c.visible, data.len(), took);
}
