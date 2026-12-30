// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! What a terminal sends when keys are pressed, back into events. A sequence
//! may arrive in pieces; one that is not known goes through as it is.

use crate::keys::*;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    Key(Key),
    Paste { data: Vec<u8>, begin: bool, end: bool },
    Mouse(Mouse),
    Focus(bool),
}

const PASTE_END: &[u8] = b"\x1b[201~";
/// Longer than any real sequence.
const MAX_SEQUENCE: usize = 256;

#[derive(Default)]
pub struct InputParser {
    buf: Vec<u8>,
    paste: bool,
    paste_began: bool,
}

enum Step {
    Done(usize, Option<Event>),
    Wait,
}

impl InputParser {
    /// Something is held back that only time can decide (a lone ESC, a
    /// sequence cut short). Not in a paste, whose end always comes.
    pub fn waiting(&self) -> bool {
        !self.paste && !self.buf.is_empty()
    }

    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Event>) {
        self.buf.extend_from_slice(bytes);
        self.run(false, out);
    }

    /// The rest did not come: what is held back is taken as it stands.
    pub fn timeout(&mut self, out: &mut Vec<Event>) {
        if self.waiting() {
            self.run(true, out);
        }
    }

    fn run(&mut self, late: bool, out: &mut Vec<Event>) {
        let buf = std::mem::take(&mut self.buf);
        let mut at = 0;
        while at < buf.len() {
            let rest = &buf[at..];
            if self.paste {
                let (n, end) = match find(rest, PASTE_END) {
                    Some(i) => (i, true),
                    None => (rest.len() - tail_match(rest, PASTE_END), false),
                };
                if n > 0 || end {
                    out.push(Event::Paste { data: rest[..n].to_vec(), begin: !self.paste_began, end });
                    self.paste_began = true;
                }
                at += n;
                if !end {
                    break;
                }
                at += PASTE_END.len();
                self.paste = false;
                continue;
            }
            if rest.starts_with(b"\x1b[200~") {
                self.paste = true;
                self.paste_began = false;
                at += 6;
                continue;
            }
            match step(rest, late) {
                Step::Done(n, event) => {
                    out.extend(event);
                    at += n;
                }
                Step::Wait => break,
            }
        }
        self.buf = buf[at..].to_vec();
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}
/// How much of the end of hay may be the start of needle.
fn tail_match(hay: &[u8], needle: &[u8]) -> usize {
    (1..needle.len()).rev().find(|&n| hay.ends_with(&needle[..n])).unwrap_or(0)
}

fn key(n: usize, k: Key) -> Step {
    Step::Done(n, Some(Event::Key(k)))
}

fn step(b: &[u8], late: bool) -> Step {
    if b[0] != 0x1b {
        return plain(b, late);
    }
    let Some(&second) = b.get(1) else {
        return if late { key(1, Key::new(ESC, 0)) } else { Step::Wait };
    };
    match second {
        b'[' => csi(b, late),
        b'O' => match b.get(2) {
            Some(&c) => match ss3(c) {
                Some(code) => key(3, Key::new(code, 0)),
                None => alt(b, late),
            },
            None if late => alt(b, late),
            None => Step::Wait,
        },
        0x1b => key(1, Key::new(ESC, 0)),
        _ => alt(b, late),
    }
}

fn alt(b: &[u8], late: bool) -> Step {
    match plain(&b[1..], late) {
        Step::Done(n, Some(Event::Key(k))) if k.code != 0 => key(n + 1, Key { mods: k.mods | ALT, ..k }),
        Step::Done(..) => key(1, Key::new(ESC, 0)),
        Step::Wait => Step::Wait,
    }
}

/// One control character or one character of UTF-8.
fn plain(b: &[u8], late: bool) -> Step {
    let c = b[0];
    match c {
        0 => return key(1, Key::new(' ' as u32, CTRL)),
        9 | 13 | 27 | 127 => return key(1, Key::new(c as u32, 0)),
        1..=26 => return key(1, Key::new(c as u32 + 0x60, CTRL)),
        28..=31 => return key(1, Key::new(b"\\]^_"[c as usize - 28] as u32, CTRL)),
        _ => {}
    }
    let len = match c {
        0..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return key(1, Key::raw(&b[..1])),
    };
    let have = b.len().min(len);
    match std::str::from_utf8(&b[..have]) {
        Ok(s) if have == len => key(len, Key::typed(s.chars().next().unwrap_or(' '))),
        Err(e) if e.error_len().is_none() && have < len => {
            if late {
                key(have, Key::raw(&b[..have]))
            } else {
                Step::Wait
            }
        }
        _ => key(1, Key::raw(&b[..1])),
    }
}

fn ss3(c: u8) -> Option<u32> {
    Some(match c {
        b'A' => UP,
        b'B' => DOWN,
        b'C' => RIGHT,
        b'D' => LEFT,
        b'H' => HOME,
        b'F' => END,
        b'P'..=b'S' => F1 + (c - b'P') as u32,
        _ => return None,
    })
}

fn tilde(n: u32) -> Option<u32> {
    Some(match n {
        1 | 7 => HOME,
        2 => INSERT,
        3 => DELETE,
        4 | 8 => END,
        5 => PAGE_UP,
        6 => PAGE_DOWN,
        11..=15 => F1 + n - 11,
        17..=21 => F1 + n - 12,
        23 | 24 => F1 + n - 13,
        _ => return None,
    })
}

fn csi(b: &[u8], late: bool) -> Step {
    // The Linux console's F1 to F5: ESC [ [ A to E.
    if b.get(2) == Some(&b'[') {
        return match b.get(3) {
            Some(c @ b'A'..=b'E') => key(4, Key::new(F1 + (c - b'A') as u32, 0)),
            Some(_) => key(3, Key::raw(&b[..3])),
            None if late => key(3, Key::raw(b)),
            None => Step::Wait,
        };
    }
    let body = &b[2..];
    let Some(n) = body.iter().position(|c| !(0x20..=0x3f).contains(c)) else {
        return if body.is_empty() && late {
            key(2, Key::new('[' as u32, ALT))
        } else if late || b.len() > MAX_SEQUENCE {
            key(b.len(), Key::raw(b))
        } else {
            Step::Wait
        };
    };
    let (args, last, len) = (&body[..n], body[n], n + 3);
    if !(0x40..=0x7e).contains(&last) {
        // Broken off by another character: that one is still to be read.
        return key(len - 1, Key::raw(&b[..len - 1]));
    }
    let through = || key(len, Key::raw(&b[..len]));
    let Ok(args) = std::str::from_utf8(args) else { return through() };
    match args.as_bytes().first() {
        Some(b'?') => return Step::Done(len, None), // an answer to a question
        Some(b'<') => {
            let v: Vec<u16> = args[1..].split(';').filter_map(|s| s.parse().ok()).collect();
            return match (&v[..], last) {
                (&[button, x, y], b'M' | b'm') => {
                    let e = Mouse { button, x: x.saturating_sub(1), y: y.saturating_sub(1), release: last == b'm' };
                    Step::Done(len, Some(Event::Mouse(e)))
                }
                _ => Step::Done(len, None),
            };
        }
        _ => {}
    }
    // field[i][j]: the i-th by ';', the j-th by ':'.
    let field = |i: usize, j: usize| -> u32 {
        args.split(';').nth(i).and_then(|f| f.split(':').nth(j)).and_then(|s| s.parse().ok()).unwrap_or(0)
    };
    let mods = field(1, 0).saturating_sub(1).min(255) as u8;
    let kind = match field(1, 1) {
        2 => Kind::Repeat,
        3 => Kind::Release,
        _ => Kind::Press,
    };
    let code = match last {
        b'I' | b'O' if args.is_empty() => return Step::Done(len, Some(Event::Focus(last == b'I'))),
        b'Z' if args.is_empty() => return key(len, Key::new(TAB, SHIFT)),
        b'~' if field(0, 0) == 27 && field(2, 0) != 0 => return key(len, character_key(field(2, 0), 0, mods, kind, "")),
        b'~' => tilde(field(0, 0)),
        b'u' if field(0, 0) != 0 => {
            let text = args.split(';').nth(2).unwrap_or("");
            return key(len, character_key(field(0, 0), field(0, 1), mods, kind, text));
        }
        _ if args.is_empty() || field(0, 0) == 1 => ss3(last),
        _ => None,
    };
    match code {
        Some(code) => key(len, Key { code, mods, kind, ..Key::default() }),
        None => through(),
    }
}

/// A key that came with its code point (kitty, or xterm's modifyOtherKeys).
fn character_key(code: u32, shifted: u32, mods: u8, kind: Kind, text: &str) -> Key {
    let mut k = Key { code, shifted, mods, kind, ..Key::default() };
    let given: String = text.split(':').filter_map(|s| s.parse().ok().and_then(char::from_u32)).collect();
    if !given.is_empty() {
        k.text = given.into_bytes();
    } else if mods & (ALT | CTRL) == 0 {
        if let Some(c) = k.character() {
            k.text = c.to_string().into_bytes();
        }
    }
    k
}
