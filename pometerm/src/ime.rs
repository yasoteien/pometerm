// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Japanese input. The input method runs in a process of its own: it may
//! take long, stop, or not be there at all, and keys are never lost by that.
//! One key at a time goes there; the ones after it wait for the answer.

use crate::keyboard::{HENKAN, JAPANESE, KANA, MUHENKAN};
use crate::proto::{Get, Put, MESSAGE};
use crate::sys;
use crate::uim::{Uim, UimKey, ZENKAKU};
use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use term::keys::{self, ALT, CTRL, SHIFT};
use term::Key;

/// The argument that makes a process this one.
pub const ARGUMENT: &str = "--input-method";
/// An answer that takes longer does not come any more. (The first conversion
/// reads the dictionary, from a card that can be slow.)
const LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Candidates {
    /// The ones of the page shown.
    pub texts: Vec<String>,
    pub first: u32,
    pub count: u32,
    pub index: Option<u32>,
}

/// What is to be seen of the input method.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct State {
    /// "A": keys go to the program as they are.
    pub label: String,
    pub preedit: String,
    /// In bytes of the preedit; chosen: from and to.
    pub caret: usize,
    pub chosen: (usize, usize),
    pub candidates: Option<Candidates>,
}

impl State {
    pub fn on(&self) -> bool {
        self.label != "A"
    }
    pub fn composing(&self) -> bool {
        !self.preedit.is_empty() || self.candidates.is_some()
    }
}

fn encode(used: bool, commit: &str, s: &State) -> Vec<u8> {
    let mut p = Put::new(1).b(used).s(commit.as_bytes()).s(s.label.as_bytes()).s(s.preedit.as_bytes());
    p = p.n(s.caret as u32).n(s.chosen.0 as u32).n(s.chosen.1 as u32).b(s.candidates.is_some());
    if let Some(c) = &s.candidates {
        p = p.n(c.first).n(c.count).b(c.index.is_some()).n(c.index.unwrap_or(0)).n(c.texts.len() as u32);
        for t in &c.texts {
            p = p.s(t.as_bytes());
        }
    }
    p.0
}

fn decode(b: &[u8]) -> Option<(bool, String, State)> {
    let (1, rest) = b.split_first()? else { return None };
    let mut g = Get(rest);
    let (used, commit) = (g.b()?, g.text()?);
    let mut s = State { label: g.text()?, preedit: g.text()?, ..State::default() };
    // Inside the text, whatever was sent.
    let near = |s: &str, at: u32| (0..=(at as usize).min(s.len())).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0);
    s.caret = near(&s.preedit, g.n()?);
    s.chosen = (near(&s.preedit, g.n()?), near(&s.preedit, g.n()?));
    if g.b()? {
        let (first, count, has, index) = (g.n()?, g.n()?, g.b()?, g.n()?);
        let texts = (0..g.n()?.min(10)).map(|_| g.text()).collect::<Option<_>>()?;
        s.candidates = Some(Candidates { texts, first, count, index: has.then_some(index) });
    }
    Some((used, commit, s))
}

/// The process of the input method: descriptor 0 is the connection.
pub fn serve() -> i32 {
    let Ok(sock) = sys::take_stdin() else { return 1 };
    // Without this directory Mozc does not start, and uim waits for it.
    let _ = std::fs::create_dir_all(crate::config::directory("XDG_CONFIG_HOME", ".config"));
    let Some(mut uim) = Uim::open() else { return 1 };
    let mut answer = encode(false, "", &uim.state());
    let mut buf = [0; 64];
    loop {
        if sys::send(&sock, &answer, None).is_err() {
            return 0;
        }
        let n = match sys::receive(&sock, &mut buf) {
            Ok((n, _)) if n > 0 => n,
            Err(e) if sys::would_block(&e) => continue,
            _ => return 0,
        };
        let mut g = Get(&buf[..n]);
        let (Some(key), Some(mods)) = (g.n(), g.n()) else { return 1 };
        #[cfg(feature = "fault")]
        fault(key);
        let key = UimKey(key as i32, mods as i32);
        let (mut used, mut commit, mut state) = uim.key(key);
        if key == ZENKAKU {
            used = true;
        }
        if commit.len() + state.preedit.len() > MESSAGE / 2 {
            (commit, state.preedit) = (String::new(), String::new());
        }
        answer = encode(used, &commit, &state);
    }
}

/// For the tests: "#" kills this process, "%" makes it slow, "~" hangs.
#[cfg(feature = "fault")]
fn fault(key: u32) {
    match (key, std::env::var("POMETERM_IME_FAULT").is_ok()) {
        (0x23, true) => std::process::abort(),
        (0x25, true) => std::thread::sleep(Duration::from_secs(2)),
        (0x7e, true) => std::thread::sleep(Duration::from_secs(1000)),
        _ => {}
    }
}

/// A key as uim knows it, or None: it has no use for it.
fn for_uim(k: &Key) -> Option<UimKey> {
    let mods = [(SHIFT, 1), (CTRL, 2), (ALT, 4)].iter().map(|(ours, theirs)| if k.mods & ours != 0 { *theirs } else { 0 }).sum();
    let number = match k.code {
        JAPANESE => return Some(ZENKAKU),
        MUHENKAN => 277,
        HENKAN => 278,
        KANA => 282,
        keys::ESC => 256,
        keys::TAB => 257,
        keys::BACKSPACE => 258,
        keys::DELETE => 259,
        keys::INSERT => 260,
        keys::ENTER => 261,
        keys::LEFT => 262,
        keys::UP => 263,
        keys::RIGHT => 264,
        keys::DOWN => 265,
        keys::PAGE_UP => 266,
        keys::PAGE_DOWN => 267,
        keys::HOME => 268,
        keys::END => 269,
        c if (keys::F1..keys::F1 + 12).contains(&c) => 307 + (c - keys::F1) as i32,
        _ => match k.character()? {
            '¥' => 0xa5,
            c @ ' '..='~' => c as i32,
            _ => return None,
        },
    };
    Some(UimKey(number, mods))
}

/// What came of a key.
pub struct Outcome {
    /// Text for the program.
    pub commit: String,
    /// The key itself, when the input method did not use it.
    pub key: Option<Key>,
    /// The number of the key.
    pub seq: u32,
}

pub struct Ime {
    process: Option<(Child, OwnedFd)>,
    /// It has not said yet that it can work.
    starting: bool,
    /// The key that is there, and since when.
    asked: Option<(Key, Instant)>,
    pub state: State,
}

impl Ime {
    pub fn new() -> Ime {
        Ime { process: None, starting: false, asked: None, state: State { label: "A".into(), ..State::default() } }
    }

    pub fn start(&mut self) {
        if self.process.is_none() {
            self.process = Self::spawn().ok();
            self.starting = self.process.is_some();
        }
    }
    fn spawn() -> io::Result<(Child, OwnedFd)> {
        let (ours, theirs) = sys::pair()?;
        sys::set_nonblocking(&ours, true)?;
        let mut command = Command::new("/proc/self/exe"); // this one, even after an update
        command.arg(ARGUMENT).stdin(theirs).stdout(Stdio::null()).stderr(Stdio::null());
        sys::die_with_parent(&mut command);
        Ok((command.spawn()?, ours))
    }

    pub fn fd(&self) -> Option<&OwnedFd> {
        self.process.as_ref().map(|p| &p.1)
    }
    /// Keys have to wait.
    pub fn busy(&self) -> bool {
        self.asked.is_some()
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.asked.as_ref().map(|a| a.1 + LIMIT)
    }

    /// The key is for the input method. Not the ones with Ctrl or Alt and the
    /// ones without a character, unless there is unfinished text.
    pub fn wants(&self, k: &Key) -> bool {
        match k.code {
            JAPANESE => true,
            HENKAN | MUHENKAN | KANA => self.state.on(),
            _ if self.state.composing() => for_uim(k).is_some(),
            _ => self.state.on() && k.mods & (CTRL | ALT) == 0 && !k.text.is_empty() && (k.mods & SHIFT == 0 || k.text != b" ") && for_uim(k).is_some(),
        }
    }

    /// Gives it a key. Err: there is no input method.
    pub fn give(&mut self, k: Key) -> Result<(), Key> {
        let Some(key) = for_uim(&k) else { return Err(k) };
        self.start();
        let Some((_, sock)) = &self.process else { return Err(k) };
        let mut m = key.0.to_le_bytes().to_vec();
        m.extend(key.1.to_le_bytes());
        // Room there is: only one key at a time is on its way. If the other
        // end is gone, `answer` finds out.
        let _ = sys::send(sock, &m, None);
        self.asked = Some((k, Instant::now()));
        Ok(())
    }

    /// Looks for an answer. Err: the process is gone, with what was not
    /// finished.
    pub fn answer(&mut self) -> Result<Option<Outcome>, Outcome> {
        let Some((_, sock)) = &self.process else { return Ok(None) };
        let mut buf = vec![0; MESSAGE];
        let got = match sys::receive(sock, &mut buf) {
            Ok((n, _)) if n > 0 => decode(&buf[..n]),
            Err(e) if sys::would_block(&e) && self.deadline().is_none_or(|t| t > Instant::now()) => return Ok(None),
            _ => None,
        };
        let Some((used, commit, state)) = got else { return Err(self.end()) };
        self.state = state;
        if std::mem::take(&mut self.starting) {
            // This one is not about a key.
            return Ok(Some(Outcome { commit: String::new(), key: None, seq: 0 }));
        }
        let Some((key, _)) = self.asked.take() else { return Ok(None) };
        Ok(Some(Outcome { commit, seq: key.seq, key: (!used).then_some(key) }))
    }

    /// Ends the process. The text that was not finished is not lost.
    pub fn end(&mut self) -> Outcome {
        if let Some((mut child, _)) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let state = std::mem::take(&mut self.state);
        self.state.label = "A".into();
        let (key, seq) = self.asked.take().map_or((None, 0), |(k, _)| (Some(k.clone()), k.seq));
        Outcome { commit: state.preedit, key, seq }
    }
    /// It could not even begin.
    pub fn is_starting(&self) -> bool {
        self.starting
    }
}

impl Drop for Ime {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_come_back() {
        let list = Candidates { texts: vec!["場面".into(), "馬面".into()], first: 9, count: 11, index: Some(10) };
        let s = State { label: "あ".into(), preedit: "夜の場面".into(), caret: 6, chosen: (6, 12), candidates: Some(list) };
        for s in [s, State::default()] {
            let b = encode(true, "確定", &s);
            assert_eq!(decode(&b), Some((true, "確定".into(), s)));
            for n in 0..b.len() {
                assert_eq!(decode(&b[..n]), None);
            }
        }
        // Places that are none in the text.
        let s = State { preedit: "あ".into(), caret: 2, chosen: (1, 99), ..State::default() };
        assert_eq!(decode(&encode(false, "", &s)).map(|d| (d.2.caret, d.2.chosen)), Some((0, (0, 3))));
    }

    #[test]
    fn who_gets_a_key() {
        let mut ime = Ime::new();
        let with = |c, mods| Key { text: Vec::new(), ..Key::new(c as u32, mods) };
        let shift_space = Key { mods: SHIFT, ..Key::typed(' ') };
        let others = [with(' ', CTRL), with('x', ALT), with('a', CTRL), Key::new(keys::F1, 0), Key::new(keys::ENTER, 0), Key::new(keys::UP, 0), shift_space];
        for k in others.iter().chain([&Key::typed('a'), &Key::new(HENKAN, 0)]) {
            assert!(!ime.wants(k), "off: {k:?}");
        }
        assert!(ime.wants(&Key::new(JAPANESE, 0)));
        ime.state.label = "あ".into();
        assert!(others.iter().all(|k| !ime.wants(k)));
        assert!([Key::typed('a'), Key::typed('A'), Key::typed(' '), Key::new(HENKAN, 0)].iter().all(|k| ime.wants(k)));
        assert!(!ime.wants(&Key::typed('é')));
        ime.state.preedit = "あ".into();
        assert!(others.iter().all(|k| ime.wants(k)));
    }
}
