// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Splits the byte stream: text, controls, ESC, CSI, OSC and DCS.

pub const MAX_PARAMS: usize = 32;
const MAX_STRING: usize = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Ground,
    Escape,
    Csi,
    CsiIgnore,
    Osc,
    Dcs,
    Skip, // APC, PM, SOS
    StringEsc,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Param {
    pub value: u32,
    pub given: bool,
    /// After a ':' (belongs to the parameter before).
    pub sub: bool,
}

/// What the parser found. Text is handled by the caller (see `Vt::feed`).
pub enum Action {
    None,
    Control(u8),
    Esc { inter: u8, last: u8 },
    Csi(u8),
    Osc,
    Dcs,
}

pub struct Parser {
    state: State,
    string_kind: State,
    pub params: [Param; MAX_PARAMS],
    pub count: usize,
    /// '?', '>', '=', '<' or 0.
    pub prefix: u8,
    pub inter: u8,
    pub string: Vec<u8>,
    overflow: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Parser {
            state: State::Ground,
            string_kind: State::Skip,
            params: [Param::default(); MAX_PARAMS],
            count: 0,
            prefix: 0,
            inter: 0,
            string: Vec::new(),
            overflow: false,
        }
    }
}

impl Parser {
    pub fn ground(&self) -> bool {
        self.state == State::Ground
    }
    pub fn inter_byte(&self) -> u8 {
        self.inter
    }
    /// The parameter i, or `default` when it is missing or 0.
    pub fn arg(&self, i: usize, default: u32) -> u32 {
        match self.params.get(i) {
            Some(p) if i < self.count && p.value != 0 => p.value,
            _ => default,
        }
    }

    pub fn byte(&mut self, b: u8) -> Action {
        match self.state {
            State::Osc | State::Dcs | State::Skip => return self.string_byte(b),
            State::StringEsc => {
                if b == b'\\' {
                    self.state = State::Ground;
                    return self.finish_string();
                }
                // Another sequence begins: the string is given up.
                self.enter_escape();
            }
            _ => {}
        }
        match b {
            0x1b => {
                self.enter_escape();
                return Action::None;
            }
            0x18 | 0x1a => {
                self.state = State::Ground;
                return Action::None;
            }
            0..=0x1f => return Action::Control(b),
            0x7f => return Action::None,
            _ => {}
        }
        match self.state {
            State::Escape => self.escape_byte(b),
            State::Csi | State::CsiIgnore => self.csi_byte(b),
            _ => Action::None,
        }
    }

    fn enter_escape(&mut self) {
        self.state = State::Escape;
        self.inter = 0;
    }

    fn escape_byte(&mut self, b: u8) -> Action {
        let string = |p: &mut Parser, kind| {
            p.string.clear();
            p.overflow = false;
            p.string_kind = kind;
            p.state = kind;
            Action::None
        };
        match b {
            0x20..=0x2f => {
                self.inter = b;
                Action::None
            }
            b'[' if self.inter == 0 => {
                self.state = State::Csi;
                self.params = [Param::default(); MAX_PARAMS];
                self.count = 0;
                self.prefix = 0;
                Action::None
            }
            b']' if self.inter == 0 => string(self, State::Osc),
            b'P' if self.inter == 0 => string(self, State::Dcs),
            b'_' | b'^' | b'X' if self.inter == 0 => string(self, State::Skip),
            _ => {
                self.state = State::Ground;
                if b < 0x80 {
                    Action::Esc { inter: self.inter, last: b }
                } else {
                    Action::None
                }
            }
        }
    }

    fn csi_byte(&mut self, b: u8) -> Action {
        match b {
            b'0'..=b'9' => {
                if self.count == 0 {
                    self.count = 1;
                }
                if let Some(p) = self.params.get_mut(self.count - 1) {
                    p.value = (p.value * 10 + (b - b'0') as u32).min(65535);
                    p.given = true;
                }
            }
            b';' | b':' => {
                if self.count == 0 {
                    self.count = 1;
                }
                if self.count == MAX_PARAMS {
                    self.state = State::CsiIgnore;
                } else {
                    self.params[self.count].sub = b == b':';
                    self.count += 1;
                }
            }
            b'<'..=b'?' => {
                if self.count == 0 && self.prefix == 0 {
                    self.prefix = b;
                } else {
                    self.state = State::CsiIgnore;
                }
            }
            0x20..=0x2f => self.inter = b,
            0x40..=0x7e => {
                let ignore = self.state == State::CsiIgnore;
                self.state = State::Ground;
                if !ignore {
                    return Action::Csi(b);
                }
            }
            _ => self.state = State::Ground,
        }
        Action::None
    }

    fn string_byte(&mut self, b: u8) -> Action {
        match b {
            0x1b => self.state = State::StringEsc,
            0x18 | 0x1a => self.state = State::Ground,
            0x07 if self.state == State::Osc => {
                self.state = State::Ground;
                return self.finish_string();
            }
            _ if self.state == State::Skip => {}
            _ if self.string.len() >= MAX_STRING => self.overflow = true,
            _ => self.string.push(b),
        }
        Action::None
    }

    fn finish_string(&mut self) -> Action {
        match self.string_kind {
            _ if self.overflow => Action::None,
            State::Osc => Action::Osc,
            State::Dcs => Action::Dcs,
            _ => Action::None,
        }
    }
}
