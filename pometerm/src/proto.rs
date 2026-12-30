// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The messages between the UI and the server, and where the sockets are.
//! Everything goes over one SOCK_SEQPACKET socket, so keys and commands
//! arrive in the order in which they were made.

use crate::sys;
use crate::text;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::PathBuf;
use term::{keys::Mouse, Key, Kind};

pub const VERSION: u32 = 2;
const MAGIC: u32 = 0x504d_5452;
/// The longest message.
pub const MESSAGE: usize = 64 * 1024;
/// Longer data is sent in pieces of this size.
pub const PIECE: usize = 32 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Attach,
    /// For -ls and -r.
    About,
    Stats,
    /// A window with a command, from outside.
    Window,
    /// The screen and the keyboard, for as long as this connection lasts.
    Lend,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Command {
    New,
    /// The window with this number.
    Goto(u32),
    Next,
    Previous,
    Last,
    /// These name a window by its id: the list may have changed meanwhile.
    Select(u32),
    Close(u32),
    Rename(u32, String),
    Paste,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ToServer {
    Hello { version: u32, purpose: Purpose, take: bool, cols: u32, rows: u32, name: String, command: String },
    Key(Key),
    Paste { begin: bool, end: bool, data: Vec<u8> },
    Mouse(Mouse),
    Focus(bool),
    Size(u32, u32),
    Command(Command),
    /// The picture was taken; the next one may come.
    Taken,
    Copy { begin: bool, data: Vec<u8> },
    /// The answer to Lend: false when there is nothing to lend.
    Lent(bool),
    Bye,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WindowInfo {
    pub id: u32,
    pub number: u32,
    pub name: String,
    pub title: String,
    pub bell: bool,
}

/// How full the window's queue of input is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Flow {
    #[default]
    Free,
    Slow,
    Stop,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ToClient {
    /// With the descriptor of the pictures.
    Welcome { name: String },
    Refuse(String),
    State { current: u32, flow: Flow, windows: Vec<WindowInfo> },
    /// A picture is in this slot.
    Frame(u32),
    /// With the descriptor of this window's history.
    History(u32),
    Clipboard { begin: bool, end: bool, data: Vec<u8> },
    Bell,
    /// Give the screen and the keyboard away; take them back.
    Lend,
    TakeBack,
    /// The session, or this connection to it, is over.
    End(String),
    About { attached: bool, windows: u32 },
    Info(String),
}

/// Writes a message, and reads one.
pub struct Put(pub Vec<u8>);
impl Put {
    pub fn new(kind: u8) -> Put {
        Put(vec![kind])
    }
    pub fn n(mut self, v: u32) -> Put {
        self.0.extend(v.to_le_bytes());
        self
    }
    pub fn b(self, v: bool) -> Put {
        self.n(v as u32)
    }
    pub fn s(mut self, s: &[u8]) -> Put {
        self = self.n(s.len() as u32);
        self.0.extend(s);
        self
    }
}

pub struct Get<'a>(pub &'a [u8]);
impl Get<'_> {
    pub fn n(&mut self) -> Option<u32> {
        let (head, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*head))
    }
    pub fn b(&mut self) -> Option<bool> {
        Some(self.n()? != 0)
    }
    pub fn s(&mut self) -> Option<Vec<u8>> {
        let n = self.n()? as usize;
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head.to_vec())
    }
    pub fn text(&mut self) -> Option<String> {
        String::from_utf8(self.s()?).ok()
    }
}

// The first bytes of Hello and the form of Refuse stay the same in every
// version: that is how two versions tell each other that they differ.
const HELLO: u8 = 1;
const REFUSE: u8 = 65;

impl ToServer {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            ToServer::Hello { version, purpose, take, cols, rows, name, command } => Put::new(HELLO)
                .n(MAGIC)
                .n(*version)
                .n(*purpose as u32)
                .b(*take)
                .n(*cols)
                .n(*rows)
                .s(name.as_bytes())
                .s(command.as_bytes()),
            ToServer::Key(k) => Put::new(2).n(k.seq).n(k.code).n(k.shifted).n(k.mods as u32).n(k.kind as u32).s(&k.text),
            ToServer::Paste { begin, end, data } => Put::new(3).b(*begin).b(*end).s(data),
            ToServer::Mouse(m) => Put::new(4).n(m.button as u32).n(m.x as u32).n(m.y as u32).b(m.release),
            ToServer::Focus(on) => Put::new(5).b(*on),
            ToServer::Size(c, r) => Put::new(6).n(*c).n(*r),
            ToServer::Command(c) => {
                let p = Put::new(7);
                match c {
                    Command::New => p.n(0),
                    Command::Goto(n) => p.n(1).n(*n),
                    Command::Next => p.n(2),
                    Command::Previous => p.n(3),
                    Command::Last => p.n(4),
                    Command::Select(id) => p.n(5).n(*id),
                    Command::Close(id) => p.n(6).n(*id),
                    Command::Rename(id, s) => p.n(7).n(*id).s(s.as_bytes()),
                    Command::Paste => p.n(8),
                }
            }
            ToServer::Taken => Put::new(8),
            ToServer::Copy { begin, data } => Put::new(9).b(*begin).s(data),
            ToServer::Bye => Put::new(10),
            ToServer::Lent(ok) => Put::new(11).b(*ok),
        }
        .0
    }

    pub fn decode(b: &[u8]) -> Option<ToServer> {
        let (&kind, rest) = b.split_first()?;
        let mut g = Get(rest);
        Some(match kind {
            HELLO => {
                if g.n()? != MAGIC {
                    return None;
                }
                let version = g.n()?;
                if version != VERSION {
                    // The rest may look different.
                    let (name, command) = (String::new(), String::new());
                    return Some(ToServer::Hello { version, purpose: Purpose::About, take: false, cols: 0, rows: 0, name, command });
                }
                let purpose = match g.n()? {
                    0 => Purpose::Attach,
                    1 => Purpose::About,
                    2 => Purpose::Stats,
                    3 => Purpose::Window,
                    4 => Purpose::Lend,
                    _ => return None,
                };
                ToServer::Hello { version, purpose, take: g.b()?, cols: g.n()?, rows: g.n()?, name: g.text()?, command: g.text()? }
            }
            2 => ToServer::Key(Key {
                seq: g.n()?,
                code: g.n()?,
                shifted: g.n()?,
                mods: g.n()? as u8,
                kind: match g.n()? {
                    1 => Kind::Repeat,
                    2 => Kind::Release,
                    _ => Kind::Press,
                },
                text: g.s()?,
            }),
            3 => ToServer::Paste { begin: g.b()?, end: g.b()?, data: g.s()? },
            4 => ToServer::Mouse(Mouse { button: g.n()? as u16, x: g.n()? as u16, y: g.n()? as u16, release: g.b()? }),
            5 => ToServer::Focus(g.b()?),
            6 => ToServer::Size(g.n()?, g.n()?),
            7 => ToServer::Command(match g.n()? {
                0 => Command::New,
                1 => Command::Goto(g.n()?),
                2 => Command::Next,
                3 => Command::Previous,
                4 => Command::Last,
                5 => Command::Select(g.n()?),
                6 => Command::Close(g.n()?),
                7 => Command::Rename(g.n()?, g.text()?),
                8 => Command::Paste,
                _ => return None,
            }),
            8 => ToServer::Taken,
            9 => ToServer::Copy { begin: g.b()?, data: g.s()? },
            10 => ToServer::Bye,
            11 => ToServer::Lent(g.b()?),
            _ => return None,
        })
    }
}

impl ToClient {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            ToClient::Welcome { name } => Put::new(64).n(MAGIC).n(VERSION).s(name.as_bytes()),
            ToClient::Refuse(s) => Put::new(REFUSE).n(MAGIC).n(VERSION).s(s.as_bytes()),
            ToClient::State { current, flow, windows } => {
                let mut p = Put::new(66).n(*current).n(*flow as u32).n(windows.len() as u32);
                for w in windows {
                    p = p.n(w.id).n(w.number).b(w.bell).s(w.name.as_bytes()).s(w.title.as_bytes());
                }
                p
            }
            ToClient::Frame(slot) => Put::new(67).n(*slot),
            ToClient::History(id) => Put::new(68).n(*id),
            ToClient::Clipboard { begin, end, data } => Put::new(69).b(*begin).b(*end).s(data),
            ToClient::Bell => Put::new(70),
            ToClient::Lend => Put::new(74),
            ToClient::TakeBack => Put::new(75),
            ToClient::End(s) => Put::new(71).s(s.as_bytes()),
            ToClient::About { attached, windows } => Put::new(73).b(*attached).n(*windows),
            ToClient::Info(s) => Put::new(72).s(s.as_bytes()),
        }
        .0
    }

    pub fn decode(b: &[u8]) -> Option<ToClient> {
        let (&kind, rest) = b.split_first()?;
        let mut g = Get(rest);
        Some(match kind {
            64 => {
                if (g.n()?, g.n()?) != (MAGIC, VERSION) {
                    return None;
                }
                ToClient::Welcome { name: g.text()? }
            }
            REFUSE => {
                let _ = (g.n()?, g.n()?);
                ToClient::Refuse(g.text()?)
            }
            66 => {
                let current = g.n()?;
                let flow = match g.n()? {
                    0 => Flow::Free,
                    1 => Flow::Slow,
                    _ => Flow::Stop,
                };
                let mut windows = Vec::new();
                for _ in 0..g.n()? {
                    windows.push(WindowInfo { id: g.n()?, number: g.n()?, bell: g.b()?, name: g.text()?, title: g.text()? });
                }
                ToClient::State { current, flow, windows }
            }
            67 => ToClient::Frame(g.n()?),
            68 => ToClient::History(g.n()?),
            69 => ToClient::Clipboard { begin: g.b()?, end: g.b()?, data: g.s()? },
            70 => ToClient::Bell,
            74 => ToClient::Lend,
            75 => ToClient::TakeBack,
            71 => ToClient::End(g.text()?),
            73 => ToClient::About { attached: g.b()?, windows: g.n()? },
            72 => ToClient::Info(g.text()?),
            _ => return None,
        })
    }
}

/// Receives one message. Ok(None) when the other end is gone and everything
/// it sent has been read.
pub fn receive(s: &OwnedFd) -> io::Result<Option<(Vec<u8>, Option<OwnedFd>)>> {
    let mut buf = vec![0; MESSAGE];
    let (n, fd) = match sys::receive(s, &mut buf) {
        // It left with messages unread. This is told once, and before what
        // it sent itself, which is still there.
        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => sys::receive(s, &mut buf)?,
        r => r?,
    };
    buf.truncate(n);
    Ok((n > 0).then_some((buf, fd)))
}

pub fn send(s: &OwnedFd, message: &[u8], pass: Option<&OwnedFd>) -> io::Result<()> {
    sys::send(s, message, pass.map(|f| f.as_raw_fd()))
}

/// The directory of the sockets: ours alone, or an error.
pub fn directory() -> io::Result<PathBuf> {
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d).join("pometerm"),
        _ => PathBuf::from(format!("/tmp/pometerm-{}", sys::uid())),
    };
    make_directory(&dir)?;
    Ok(dir)
}

pub fn make_directory(dir: &std::path::Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let m = fs::symlink_metadata(dir)?;
    if !m.is_dir() || m.uid() != sys::uid() || m.mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, text::not_ours(dir.display())));
    }
    Ok(())
}

/// A name that can be a file and be shown in a line.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 60 && !name.starts_with(['.', '-']) && !name.contains(|c: char| c == '/' || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_back() {
        let key = Key { seq: 9, code: 0x3042, shifted: 1, mods: 5, kind: Kind::Release, text: "あ".into() };
        for m in [
            ToServer::Hello { version: VERSION, purpose: Purpose::Window, take: true, cols: 80, rows: 24, name: "x".into(), command: "ls".into() },
            ToServer::Key(key),
            ToServer::Paste { begin: true, end: false, data: vec![0, 1, 255] },
            ToServer::Mouse(Mouse { button: 64, x: 1, y: 2, release: true }),
            ToServer::Focus(true),
            ToServer::Size(3, 4),
            ToServer::Taken,
            ToServer::Copy { begin: true, data: vec![7] },
            ToServer::Lent(true),
            ToServer::Bye,
        ] {
            assert_eq!(ToServer::decode(&m.encode()), Some(m));
        }
        for c in [
            Command::New,
            Command::Goto(10),
            Command::Next,
            Command::Previous,
            Command::Last,
            Command::Select(1),
            Command::Close(2),
            Command::Rename(3, "名".into()),
            Command::Paste,
        ] {
            let m = ToServer::Command(c);
            assert_eq!(ToServer::decode(&m.encode()), Some(m));
        }
        let w = WindowInfo { id: 1, number: 2, name: "bash".into(), title: "題".into(), bell: true };
        for m in [
            ToClient::Welcome { name: "s".into() },
            ToClient::Refuse("r".into()),
            ToClient::State { current: 1, flow: Flow::Stop, windows: vec![w.clone(), w] },
            ToClient::Frame(1),
            ToClient::History(1),
            ToClient::Clipboard { begin: true, end: true, data: vec![1] },
            ToClient::Bell,
            ToClient::Lend,
            ToClient::TakeBack,
            ToClient::End("e".into()),
            ToClient::Info("i".into()),
            ToClient::About { attached: true, windows: 3 },
        ] {
            let b = m.encode();
            for n in 0..b.len() {
                ToClient::decode(&b[..n]); // cut short: no panic
            }
            assert_eq!(ToClient::decode(&b), Some(m));
        }
        assert_eq!(ToServer::decode(&[]), None);
        assert_eq!(ToServer::decode(&[3, 1, 0, 0, 0, 1, 0, 0, 0, 255, 255, 255, 255]), None);
    }
}
