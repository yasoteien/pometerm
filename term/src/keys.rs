// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Key events and the bytes they become for a program: the legacy (xterm)
//! forms and the kitty keyboard protocol.

pub const SHIFT: u8 = 1;
pub const ALT: u8 = 2;
pub const CTRL: u8 = 4;
/// Caps Lock and Num Lock do not change what a key means.
const LOCKS: u8 = 64 | 128;

/// Codes above Unicode's private use area start: the ones of the kitty
/// protocol where it has them (57358...), and these for the keys that it
/// names by their old sequences.
pub const ESC: u32 = 27;
pub const ENTER: u32 = 13;
pub const TAB: u32 = 9;
pub const BACKSPACE: u32 = 127;
pub const UP: u32 = 0xf0001;
pub const DOWN: u32 = 0xf0002;
pub const RIGHT: u32 = 0xf0003;
pub const LEFT: u32 = 0xf0004;
pub const HOME: u32 = 0xf0005;
pub const END: u32 = 0xf0006;
pub const INSERT: u32 = 0xf0007;
pub const DELETE: u32 = 0xf0008;
pub const PAGE_UP: u32 = 0xf0009;
pub const PAGE_DOWN: u32 = 0xf000a;
/// F1..F12 are F1 + 0..11.
pub const F1: u32 = 0xf0011;

/// Flags of the kitty keyboard protocol.
pub const KITTY_DISAMBIGUATE: u8 = 1;
pub const KITTY_EVENTS: u8 = 2;
pub const KITTY_ALTERNATE: u8 = 4;
pub const KITTY_ALL: u8 = 8;
pub const KITTY_TEXT: u8 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Press,
    Repeat,
    Release,
}

/// One key event. `code` is the key without Shift (a code point or one of
/// the constants above); 0 for bytes that go through as they are (text of an
/// input method, a sequence that is not known). `text` is what the key types.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Key {
    /// Number of the key event, for the counters.
    pub seq: u32,
    pub code: u32,
    /// The code with Shift when the source tells it, else 0.
    pub shifted: u32,
    pub mods: u8,
    pub kind: Kind,
    pub text: Vec<u8>,
}

/// The modes of the program that decide the bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct KeyModes {
    pub kitty: u8,
    pub cursor_app: bool,
}

impl Key {
    pub fn new(code: u32, mods: u8) -> Key {
        Key { code, mods, ..Key::default() }
    }
    pub fn raw(bytes: &[u8]) -> Key {
        Key { text: bytes.to_vec(), ..Key::default() }
    }
    /// A key that types c.
    pub fn typed(c: char) -> Key {
        let mut b = [0; 4];
        let text = c.encode_utf8(&mut b).as_bytes().to_vec();
        if c.is_ascii_uppercase() {
            Key { code: c.to_ascii_lowercase() as u32, shifted: c as u32, mods: SHIFT, text, ..Key::default() }
        } else {
            Key { code: c as u32, text, ..Key::default() }
        }
    }
    /// The character of the key with Shift taken in.
    pub fn character(&self) -> Option<char> {
        if let Ok(s) = std::str::from_utf8(&self.text) {
            let mut it = s.chars();
            if let (Some(c), None) = (it.next(), it.next()) {
                return Some(c);
            }
        }
        let c = char::from_u32(self.code).filter(|_| self.code != 0 && !is_function(self.code))?;
        if self.mods & SHIFT == 0 {
            return Some(c);
        }
        char::from_u32(self.shifted).filter(|_| self.shifted != 0).or(Some(c.to_ascii_uppercase()))
    }
    /// The control character of this key with Ctrl, if there is one.
    pub fn control(&self) -> Option<u8> {
        if self.mods & CTRL == 0 {
            return None;
        }
        self.character().and_then(control_of).or_else(|| char::from_u32(self.code).and_then(control_of))
    }
}

/// Keys without a character of their own.
fn is_function(code: u32) -> bool {
    matches!(code, ESC | ENTER | TAB | BACKSPACE | 57344..=63743 | 0xf0000..=0xfffff)
}

fn control_of(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' | 'A'..='Z' => c as u8 & 0x1f,
        ' ' | '@' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '7' | '/' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// The final byte and number of a function key's sequence.
fn function_form(code: u32) -> Option<(u32, u8)> {
    Some(match code {
        UP => (1, b'A'),
        DOWN => (1, b'B'),
        RIGHT => (1, b'C'),
        LEFT => (1, b'D'),
        HOME => (1, b'H'),
        END => (1, b'F'),
        INSERT => (2, b'~'),
        DELETE => (3, b'~'),
        PAGE_UP => (5, b'~'),
        PAGE_DOWN => (6, b'~'),
        c if (F1..F1 + 12).contains(&c) => match c - F1 {
            0 => (1, b'P'),
            1 => (1, b'Q'),
            2 => (1, b'R'),
            3 => (1, b'S'),
            4 => (15, b'~'),
            n @ 5..=9 => (17 + n - 5, b'~'),
            n => (23 + n - 10, b'~'),
        },
        _ => return None,
    })
}

/// Keypad keys (kitty's codes) as the keys they stand for.
fn keypad(code: u32) -> Option<u32> {
    Some(match code {
        57399..=57408 => code - 57399 + '0' as u32,
        57409 => '.' as u32,
        57410 => '/' as u32,
        57411 => '*' as u32,
        57412 => '-' as u32,
        57413 => '+' as u32,
        57414 => ENTER,
        57415 => '=' as u32,
        57416 => ',' as u32,
        57417 => LEFT,
        57418 => RIGHT,
        57419 => UP,
        57420 => DOWN,
        57421 => PAGE_UP,
        57422 => PAGE_DOWN,
        57423 => HOME,
        57424 => END,
        57425 => INSERT,
        57426 => DELETE,
        _ => return None,
    })
}

fn legacy(k: &Key, cursor_app: bool, out: &mut Vec<u8>) {
    let code = keypad(k.code).unwrap_or(k.code);
    let mods = k.mods & (SHIFT | ALT | CTRL);
    if let Some((num, last)) = function_form(code) {
        let mods = k.mods & !LOCKS;
        if mods != 0 {
            out.extend(format!("\x1b[{num};{}{}", mods + 1, last as char).bytes());
        } else if last == b'~' {
            out.extend(format!("\x1b[{num}~").bytes());
        } else if cursor_app || (b'P'..=b'S').contains(&last) {
            out.extend([0x1b, b'O', last]);
        } else {
            out.extend([0x1b, b'[', last]);
        }
        return;
    }
    let alt = |out: &mut Vec<u8>| {
        if mods & ALT != 0 {
            out.push(0x1b);
        }
    };
    match code {
        TAB if mods & SHIFT != 0 => {
            alt(out);
            out.extend(b"\x1b[Z");
        }
        ESC | ENTER | TAB => {
            alt(out);
            out.push(code as u8);
        }
        BACKSPACE => {
            alt(out);
            out.push(if mods & CTRL != 0 { 8 } else { 0x7f });
        }
        c if is_function(c) => {}
        _ => {
            let k = Key { code, text: if code == k.code { k.text.clone() } else { Vec::new() }, ..k.clone() };
            alt(out);
            if let Some(b) = k.control() {
                out.push(b);
            } else if !k.text.is_empty() {
                out.extend(&k.text);
            } else if let Some(c) = k.character() {
                out.extend(c.encode_utf8(&mut [0; 4]).bytes());
            }
        }
    }
}

/// The bytes of a key event for a program with these modes. Empty when the
/// program did not ask for the event (a release).
pub fn encode(k: &Key, m: KeyModes) -> Vec<u8> {
    let mut out = Vec::new();
    let flag = |f| m.kitty & f != 0;
    if k.kind == Kind::Release && !flag(KITTY_EVENTS) {
        return out;
    }
    if k.code == 0 {
        if k.kind != Kind::Release {
            out.extend(&k.text);
        }
        return out;
    }
    let event = if !flag(KITTY_EVENTS) || k.kind == Kind::Press { 1 } else { 1 + k.kind as u8 };
    if !flag(KITTY_DISAMBIGUATE | KITTY_ALL) && event == 1 {
        legacy(k, m.cursor_app, &mut out);
        return out;
    }
    let real = k.mods & !LOCKS;
    if !flag(KITTY_ALL) {
        if matches!(k.code, ENTER | TAB | BACKSPACE) && real == 0 {
            if k.kind != Kind::Release {
                out.push(k.code as u8);
            }
            return out;
        }
        if real & !SHIFT == 0 && k.kind != Kind::Release && !k.text.is_empty() && !is_function(k.code) {
            out.extend(&k.text);
            return out;
        }
    }
    let mods = if event != 1 {
        format!("{}:{event}", k.mods as u32 + 1)
    } else if k.mods != 0 {
        format!("{}", k.mods as u32 + 1)
    } else {
        String::new()
    };
    if let Some((num, last)) = function_form(k.code) {
        // F3 as CSI R would look like a cursor report.
        let (num, last) = if k.code == F1 + 2 { (13, b'~') } else { (num, last) };
        let num = if num == 1 && mods.is_empty() { String::new() } else { num.to_string() };
        let sep = if mods.is_empty() { "" } else { ";" };
        out.extend(format!("\x1b[{num}{sep}{mods}{}", last as char).bytes());
        return out;
    }
    let mut s = format!("\x1b[{}", k.code);
    if flag(KITTY_ALTERNATE) && k.mods & SHIFT != 0 && k.shifted != 0 {
        s += &format!(":{}", k.shifted);
    }
    let text = if flag(KITTY_TEXT) && k.kind != Kind::Release { std::str::from_utf8(&k.text).unwrap_or("") } else { "" };
    if !mods.is_empty() || !text.is_empty() {
        s += ";";
        s += &mods;
    }
    for (i, c) in text.chars().enumerate() {
        s += &format!("{}{}", if i == 0 { ';' } else { ':' }, c as u32);
    }
    s.push('u');
    out.extend(s.bytes());
    out
}

/// A mouse event, already in the coordinates of the program's screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mouse {
    /// xterm's button number with the modifier and motion bits.
    pub button: u16,
    pub x: u16,
    pub y: u16,
    pub release: bool,
}

/// mode: 0 or 9, 1000, 1002, 1003.
pub fn encode_mouse(e: &Mouse, mode: u16, sgr: bool) -> Vec<u8> {
    let motion = e.button & 32 != 0;
    let wanted = match mode {
        9 => !motion && !e.release && e.button < 3,
        1000 => !motion,
        1002 => !motion || e.button & 3 != 3,
        1003 => true,
        _ => false,
    };
    if !wanted {
        return Vec::new();
    }
    if sgr {
        return format!("\x1b[<{};{};{}{}", e.button, e.x + 1, e.y + 1, if e.release { 'm' } else { 'M' }).into_bytes();
    }
    let b = if e.release { e.button | 3 } else { e.button };
    let byte = |v: u16| (v.min(222) + 33) as u8;
    vec![0x1b, b'[', b'M', (b.min(222) + 32) as u8, byte(e.x), byte(e.y)]
}
