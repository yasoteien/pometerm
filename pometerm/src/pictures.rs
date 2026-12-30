// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Tests of the finished picture: every pixel against another way to work
//! it out, and pictures as files to be looked at.

use crate::font::{Font, SIZES};
use crate::front::View;
use crate::gui::show_composing;
use crate::ime::{Candidates, State};
use crate::paint::Painter;
use crate::proto::WindowInfo;
use crate::screen::tests::Random;
use crate::screen::Image;
use crate::shm::Frame;
use crate::ui::Ui;
use crate::wall;
use term::*;

const W: usize = 1024;
const H: usize = 600;

/// What the display controller makes of both planes, as it is meant to be.
fn put_together(canvas: &Painter, wallpaper: Option<&[u16]>) -> Vec<[f64; 3]> {
    let below = |i: usize| match wallpaper {
        None => [0.0; 3],
        Some(p) => {
            let p = p[i] as u32;
            [(p >> 11) as f64 * 255.0 / 31.0, (p >> 5 & 63) as f64 * 255.0 / 63.0, (p & 31) as f64 * 255.0 / 31.0]
        }
    };
    let pixels = (0..canvas.height).flat_map(|y| canvas.row(y).iter().enumerate().map(move |(x, p)| (y * canvas.width + x, *p)));
    pixels
        .map(|(i, p)| {
            let a = (p >> 24) as f64 / 255.0;
            let b = below(i);
            std::array::from_fn(|k| (p >> (16 - 8 * k) & 255) as f64 * a + b[k] * (1.0 - a))
        })
        .collect()
}

/// Cells with all kinds of colours over a wallpaper: the light of each pixel
/// is text over its ground over the wallpaper, each by its own share.
#[test]
fn every_pixel_is_text_over_ground_over_wallpaper() {
    let (w, h) = (330, 200);
    let mut r = Random(7);
    let mut worst = 0.0f64;
    for size in SIZES {
        let mut canvas = Painter::new(w, h, Font::new(size).expect("fonts"));
        let mut masks = Font::new(size).expect("fonts");
        let (cw, ch) = masks.cell();
        for brightness in [0, 5, 30, 65, 100] {
            let wallpaper: Vec<u16> = (0..w * h).map(|_| r.below(65536) as u16).collect();
            canvas.set_brightness(brightness, false);
            let mut view = View::default();
            view.clear(canvas.size().0, canvas.size().1);
            for c in &mut view.cells {
                let (fg, bg) = (r.below(1 << 24) as u32, r.below(1 << 24) as u32);
                *c = Cell { ch: ['a', 'M', '─', '░', '%', 'é'][r.below(6)] as u32, fg: COLOR_RGB | fg, bg: [0, COLOR_RGB | bg][r.below(2)], attr: 0, width: 1 };
            }
            canvas.draw(&view);
            let got = put_together(&canvas, Some(&wallpaper));
            let left = (w - view.cols * cw) / 2;
            for (i, p) in got.iter().enumerate() {
                let (x, y) = (i % w, i / w);
                let cell = (x >= left && x < left + view.cols * cw && y < view.rows * ch).then(|| ((x - left) / cw, y / ch));
                let below = wallpaper[i] as u32;
                let below = [(below >> 11) as f64 / 31.0, (below >> 5 & 63) as f64 / 63.0, (below & 31) as f64 / 31.0];
                let (text, cover, ground, solid) = match cell {
                    None => (0, 0.0, 0x0a0814, 1.0 - brightness as f64 / 100.0),
                    Some((cx, cy)) => {
                        let c = view.cells[cy * view.cols + cx];
                        let mask = masks.mask(c.ch as u64, &[c.ch], 0, 1);
                        let cover = mask[(y % ch) * cw + (x - left) % cw] as f64 / 255.0;
                        let (ground, solid) = if c.bg == 0 { (0x0a0814, 1.0 - brightness as f64 / 100.0) } else { (c.bg & 0xffffff, 224.0 / 255.0) };
                        (c.fg & 0xffffff, cover, ground, solid)
                    }
                };
                for k in 0..3 {
                    let part = |c: u32| (c >> (16 - 8 * k) & 255) as f64;
                    let lower = part(ground) * solid + below[k] * 255.0 * (1.0 - solid);
                    let want = part(text) * cover + lower * (1.0 - cover);
                    worst = worst.max((want - p[k]).abs());
                }
            }
        }
    }
    println!("largest difference {worst:.2} of 255");
    assert!(worst < 1.6, "{worst}");
}

fn frame_of(vt: &Vt<()>) -> Frame {
    let c = vt.cursor();
    Frame {
        window: 1,
        cols: vt.cols(),
        rows: vt.rows(),
        cursor_x: c.x,
        cursor_y: c.y,
        cursor_visible: c.visible,
        cursor_shape: c.shape,
        wrapped: vec![false; vt.rows()],
        cells: (0..vt.rows()).flat_map(|y| vt.line(y).cells().to_vec()).collect(),
        clusters: vt.clusters().to_vec(),
        ..Frame::default()
    }
}

#[derive(Clone, Copy)]
struct Scene<'a> {
    name: &'a str,
    size: usize,
    wallpaper: &'a str,
    /// None: the one that suits the wallpaper.
    brightness: Option<u8>,
    output: &'a str,
    composing: Option<&'a State>,
    menu: Option<char>,
    current: u32,
}

fn save(s: &Scene) {
    let Some(dir) = std::env::var_os("POMETERM_PICTURES") else { return };
    let mut canvas = Painter::new(W, H, Font::new(s.size).expect("fonts"));
    let (cols, rows) = canvas.size();
    let mut vt = Vt::new(cols, rows - 1, ());
    vt.feed(s.output.replace('\n', "\r\n").as_bytes());
    let mut ui = Ui::new("pomera".into(), None);
    for (i, name) in ["bash", "emacs", "claude"].iter().enumerate() {
        let id = i as u32 + 1;
        ui.windows.push(WindowInfo { id, number: id, name: name.to_string(), title: String::new(), bell: i == 2 && s.current != 3 });
    }
    ui.current = s.current;
    ui.show_time_for_test((22, 41), "82");
    let frame = frame_of(&vt);
    if let Some(c) = s.menu {
        ui.menu();
        if c != ' ' {
            ui.key(Key::typed(c), &frame);
        }
    }
    let mut view = View::default();
    ui.compose(&mut view, &frame, (cols, rows), Some(s.composing.map_or("A", |c| &c.label)));
    if let Some(c) = s.composing {
        show_composing(&mut view, c);
    }
    let (Ok(Image::Pixels(picture)), suits) = wall::read(s.wallpaper, W, H, 0) else { panic!("{}", s.wallpaper) };
    canvas.set_brightness(s.brightness.unwrap_or(suits), s.brightness.is_some());
    canvas.draw(&view);
    save_png(&std::path::Path::new(&dir).join(format!("{}.png", s.name)), &put_together(&canvas, Some(&picture)));
}

/// With POMETERM_PICTURES=<directory>: writes what the screen looks like.
#[test]
fn pictures_to_look_at() {
    let p = "\x1b[1;32muser@pomera\x1b[m:\x1b[1;34m~/Documents\x1b[m$ ";
    let shell = format!(
        "{p}ls -l\n合計 148\n\
         \x1b[90mdrwxr-xr-x\x1b[m user   4096 12月 28 21:10 \x1b[1;34m日記\x1b[m\n\
         \x1b[90m-rw-r--r--\x1b[m user  38214 12月 29 23:52 第6章_王都の夜.md\n\
         \x1b[90m-rw-r--r--\x1b[m user  91022 12月 30 08:15 シナリオ構想.md\n\
         \x1b[90m-rw-r--r--\x1b[m user   2210 12月 30 19:40 買い物メモ.txt\n\
         {p}grep -n \"月\" 第6章_王都の夜.md | head -4\n\
         \x1b[32m12\x1b[90m:\x1b[m赤い\x1b[1;31m月\x1b[mが、王都の塔の先にかかっていた。\n\
         \x1b[32m31\x1b[90m:\x1b[m「今夜は\x1b[1;31m月\x1b[mが近いのね」と、女神は笑った。\n\
         \x1b[32m58\x1b[90m:\x1b[m雲の切れ間から\x1b[1;31m月\x1b[mの光が差し、橋が白く浮かぶ。\n\
         \x1b[32m77\x1b[90m:\x1b[m\x1b[1;31m月\x1b[mの沈むころ、三人は門の前に立っていた。\n\n"
    );
    let typing = format!("{shell}{p}git commit -m \"");
    let claude = "\x1b[90m> \x1b[mfdtp の一覧で、日付の新しい順に並べるキーを足して\n\n● 並べ替えの処理を確かめて、キーを割り当てます。\n\n\
         \x1b[32m● \x1b[m\x1b[1mUpdate\x1b[m(fdtp/src/dirlist.c)\n\x1b[90m  └ \x1b[m2 行を追加、1 行を削除\n\
         \x1b[90m      212 \x1b[m  static int by_date(const void *a, const void *b)\n\x1b[90m      213 \x1b[m  {\n\
         \x1b[48;2;110;34;48m      214 -    return x->mtime < y->mtime ? -1 : 1;                                     \x1b[m\n\
         \x1b[48;2;32;88;48m      214 +    if (x->mtime != y->mtime) return x->mtime > y->mtime ? -1 : 1;           \x1b[m\n\
         \x1b[48;2;32;88;48m      215 +    return strcmp(x->name, y->name);                                         \x1b[m\n\
         \x1b[90m      216 \x1b[m  }\n\n● 同じ日時の時は、名前の順に並びます。試験は 42 件すべて通りました。\n\n\
         \x1b[90m╭──────────────────────────────────────────────────────────────────────────╮\n│ \x1b[m> 次は、一覧の下に合計の大きさも出して                                   \x1b[90m│\n\
         ╰──────────────────────────────────────────────────────────────────────────╯\n\x1b[2m  Shift+Enter で改行\x1b[m\x1b[2A\x1b[8C";
    let mut kinds = String::from("┌─┬─┐ ┏━┳━┓ ╔═╦═╗ ╭─┬─╮ ╒═╤═╕ ╓─╥─╖ ┍━┯━┑ ┄┄┄ ┅┅┅ ┈┈┈ ╌╌╌ ▁▂▃▄▅▆▇█ ░▒▓█\n│a│b│ ┃a┃b┃ ║a║b║ │a│b│ │a│b│ ║a║b║ │a│b│ ╲╱╳ ▏▎▍▌▋▊▉█ ▖▗▘▙▚▛▜▝▞▟ ▀▄▌▐\n├─┼─┤ ┣━╋━┫ ╠═╬═╣ ├─┼─┤ ╞═╪═╡ ╟─╫─╢ ┝━┿━┥ ╱╲╳\n└─┴─┘ ┗━┻━┛ ╚═╩═╝ ╰─┴─╯ ╘═╧═╛ ╙─╨─╜ ┕━┷━┙\n");
    for i in 0..16 {
        kinds += &format!("\x1b[38;5;{i}m色{i:2}\x1b[m \x1b[1;38;5;{i}m太字\x1b[m \x1b[30;48;5;{i}m 黒 \x1b[37;48;5;{i}m 白 \x1b[m{}", if i % 4 == 3 { "\n" } else { "  " });
    }
    kinds += "\x1b[1m太字 Bold gjpqy\x1b[m \x1b[2m薄い dim\x1b[m \x1b[3m斜体 Italic\x1b[m \x1b[4m下線 underline\x1b[m \x1b[7m反転 reverse\x1b[m \x1b[9m取り消し\x1b[m \x1b[1;3;4m全部 All\x1b[m\n\
              ①②③ ※ → ⇒ ■□▲▽●○★ … ‥ α β Ω § ± × ÷ 〜 ー ― － ｶﾞ ｱｲｳ か\u{3099}は\u{309a} é e\u{301} Å ß ñ\n\
              😀 🎉 👨\u{200d}👩 🇯🇵 ⚠\u{fe0f} ❤ ☃ ✓ ✗ ⏺ ⎿ ⠋⠙⠹ ㈱ ㎏ ㌔ 髙﨑 𠮟る 葛󠄀 한국어 中文 العربية ไทย\n\
              鬱 驫 龍 龜 薔薇 檸檬 0O1lI|!:; {}[]()<> \"'`~^@#$%&*+=-_/\\?\n\
              \x1b[42;30m PID USER      PRI \x1b[46;30m CPU% \x1b[44;37m white on blue \x1b[41;97m error \x1b[43;30m warn \x1b[m ";
    let state = |preedit: &str, caret, chosen, texts: &[&str], index| State {
        label: "あ".into(),
        preedit: preedit.into(),
        caret,
        chosen,
        candidates: (!texts.is_empty()).then(|| Candidates { texts: texts.iter().map(|t| t.to_string()).collect(), first: 0, count: 14, index: Some(index) }),
    };
    let words = ["場面", "馬面", "ばめん", "バメン", "罵面", "場めん", "バ面", "ばメン", "BAMEN"];
    let composing = state("夜の場面を直す", 21, (6, 12), &words, 0);
    let base = Scene { name: "", size: 18, wallpaper: "fantasy", brightness: None, output: &typing, composing: None, menu: None, current: 1 };
    save(&Scene { name: "1_composing", composing: Some(&composing), ..base });
    let prompt = format!("{shell}{p}");
    save(&Scene { name: "2_menu", output: &prompt, menu: Some(' '), ..base });
    save(&Scene { name: "3_claude", output: claude, wallpaper: "study", current: 3, ..base });
    save(&Scene { name: "4_keys", output: &prompt, wallpaper: "study", menu: Some('?'), ..base });
    save(&Scene { name: "5_kinds", output: &kinds, wallpaper: "study", ..base });
    let low = format!("{}{}", "\n".repeat(40), "漢字 ".repeat(20));
    save(&Scene { name: "6_below", output: &low, composing: Some(&state("画面の下の端で変換している長い文章です", 57, (0, 6), &words, 3)), wallpaper: "japan", ..base });
    for size in SIZES {
        let name = format!("size_{size}");
        save(&Scene { name: &name, size, wallpaper: "study", composing: Some(&composing), ..base });
        let name = format!("size_{size}_menu");
        save(&Scene { name: &name, size, wallpaper: "study", output: &kinds, menu: Some(' '), ..base });
    }
    for wallpaper in ["study", "fantasy", "japan", "castle", "forest", "sky"] {
        let name = format!("wall_{wallpaper}");
        save(&Scene { name: &name, wallpaper, composing: Some(&composing), ..base });
    }
    save(&Scene { name: "sky_100", wallpaper: "sky", brightness: Some(100), output: "", ..base });
}

/// How light a colour is, as WCAG has it.
fn luminance(c: [f64; 3]) -> f64 {
    let part = |v: f64| {
        let v = v / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(c[0]) + 0.7152 * part(c[1]) + 0.0722 * part(c[2])
}

/// Screens of real programs over wallpapers: POMETERM_SCREENS is a directory
/// with what they wrote (tests/record.py). Writes a picture of each beside
/// it, and tells how well the text stands out from its ground.
#[test]
fn programs_with_grounds_of_their_own() {
    let Some(dir) = std::env::var_os("POMETERM_SCREENS").map(std::path::PathBuf::from) else { return };
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "vt")).collect();
    files.sort();
    println!("{:30} {:8} {:>8} | contrast of the text: least, 5 %, middle; below 4.5 | the same without a wallpaper", "program", "picture", "ground");
    for (file, wallpaper) in files.iter().flat_map(|f| ["study", "sky"].map(|w| (f, w))) {
        let mut canvas = Painter::new(W, H, Font::new(18).expect("fonts"));
        let (cols, rows) = canvas.size();
        let mut vt = Vt::new(cols, rows - 1, ());
        let data = std::fs::read(file).unwrap();
        let mut at = 0;
        while at < data.len() {
            at += vt.feed(&data[at..]);
        }
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        let mut ui = Ui::new("pomera".into(), None);
        ui.windows.push(WindowInfo { id: 1, number: 1, name: name.clone(), title: String::new(), bell: false });
        ui.current = 1;
        ui.show_time_for_test((22, 41), "82");
        let mut view = View::default();
        ui.compose(&mut view, &frame_of(&vt), (cols, rows), Some("A"));
        view.cursor = None;
        let (Ok(Image::Pixels(picture)), suits) = wall::read(wallpaper, W, H, 0) else { panic!() };
        // The same twice: with all the text away, what is left is the ground.
        let mut show = |brightness: u8, text: bool| {
            let mut v = view.clone();
            if !text {
                v.cells.iter_mut().for_each(|c| c.ch = 0);
            }
            canvas.redraw();
            canvas.set_brightness(brightness, false);
            canvas.draw(&v);
            put_together(&canvas, Some(&picture))
        };
        let (with, ground, flat) = (show(suits, true), show(suits, false), show(0, false));
        let (cw, ch) = (9, 20);
        let left = (W - cols * cw) / 2;
        let mean = |p: &[[f64; 3]], x: usize, y: usize| {
            let mut m = [0.0; 3];
            for dy in 0..ch {
                for dx in 0..cw {
                    let c = p[(y * ch + dy) * W + left + x * cw + dx];
                    (0..3).for_each(|k| m[k] += c[k] / (cw * ch) as f64);
                }
            }
            m
        };
        let contrast = |a: [f64; 3], b: [f64; 3]| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let (mut seen, mut plain) = (Vec::new(), Vec::new());
        for y in 1..rows {
            for x in 0..cols {
                let c = view.cells[y * cols + x];
                if c.width == 0 || matches!(c.ch, 0 | 0x20) || (0x2500..0x25a0).contains(&c.ch) {
                    continue;
                }
                let text = canvas.text_color_for_test(&view, y * cols + x);
                let text = [16, 8, 0].map(|s| (text >> s & 255) as f64);
                seen.push(contrast(text, mean(&ground, x, y)));
                plain.push(contrast(text, mean(&flat, x, y)));
            }
        }
        let show = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            let low = v.iter().filter(|c| **c < 4.5).count() * 100 / v.len().max(1);
            format!("{:4.1} {:4.1} {:4.1}  {low:2} %", v[0], v[v.len() / 20], v[v.len() / 2])
        };
        let tint = canvas.tint_for_test().map_or("-".into(), |t| format!("{:06x}", t & 0xffffff));
        println!("{name:30} {wallpaper:8} {tint:>8} | {} | {}", show(&mut seen), show(&mut plain));
        save_png(&dir.join(format!("{name}_{wallpaper}.png")), &with);
    }
}

fn save_png(path: &std::path::Path, pixels: &[[f64; 3]]) {
    let bytes: Vec<u8> = pixels.iter().flatten().map(|v| (v + 0.5) as u8).collect();
    let mut e = png::Encoder::new(std::fs::File::create(path).unwrap(), W as u32, H as u32);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&bytes).unwrap();
}

/// How long pictures take, from the card and from memory, by the chip and by
/// the processor. POMETERM_TIMES: files with a ":" between them.
#[test]
fn how_long_pictures_take() {
    use std::time::Instant;
    let Ok(files) = std::env::var("POMETERM_TIMES") else { return };
    let middle = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[0], v[v.len() - 1])
    };
    println!("{:28} {:>7}  {:>22}  {:>22}  {:>30}  {:>30}", "file", "KB", "read from the card", "read from memory", "chip: ms (CPU ms)", "processor: ms (CPU ms)");
    for path in files.split(':') {
        let (mut cold, mut warm, mut chip, mut chip_cpu, mut own, mut own_cpu) = (vec![], vec![], vec![], vec![], vec![], vec![]);
        let mut size = 0;
        for _ in 0..5 {
            for (times, away) in [(&mut cold, true), (&mut warm, false)] {
                if away {
                    crate::sys::forget_file(&std::fs::File::open(path).unwrap().into());
                }
                let begun = Instant::now();
                size = std::fs::read(path).unwrap().len();
                times.push(begun.elapsed().as_secs_f64() * 1000.0);
            }
            let data = std::fs::read(path).unwrap();
            let (begun, cpu) = (Instant::now(), crate::sys::cpu_time());
            if crate::vpu::decode(&data, 8 << 20).is_some() {
                chip.push(begun.elapsed().as_secs_f64() * 1000.0);
                chip_cpu.push((crate::sys::cpu_time() - cpu).as_secs_f64() * 1000.0);
            }
            let (begun, cpu) = (Instant::now(), crate::sys::cpu_time());
            crate::image::read(&data, W, H).unwrap();
            own.push(begun.elapsed().as_secs_f64() * 1000.0);
            own_cpu.push((crate::sys::cpu_time() - cpu).as_secs_f64() * 1000.0);
        }
        let show = |v: Vec<f64>| {
            let (m, a, b) = middle(v);
            format!("{m:.1} ({a:.1} to {b:.1})")
        };
        let both = |t: Vec<f64>, c: Vec<f64>| if t.is_empty() { "-".into() } else { format!("{} [{:.1}]", show(t), middle(c).0) };
        let name = path.rsplit('/').next().unwrap_or(path);
        println!("{name:28} {:>7}  {:>22}  {:>22}  {:>30}  {:>30}", size / 1024, show(cold), show(warm), both(chip, chip_cpu), both(own, own_cpu));
    }
}
