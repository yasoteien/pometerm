// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Keys straight from the devices. A thread of its own reads them, so that
//! nothing else can make it late; what they mean is found out by whoever
//! takes them from the queue.

use crate::keylog::{KeyLog, Stage};
use crate::sys::{self, has_bit, set_bit, DeviceEvent, KeyBits, KEY_BYTES, POLLIN};
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use term::keys::{self, ALT, CTRL, SHIFT};
use term::{Key, Kind};

// Codes of evdev. The menu/help key of the Pomera is the left Windows key.
const MENU: u16 = 125;
/// The key beside "1": on the Pomera it is the one for Japanese, too.
const GRAVE: u16 = 41;
const ZENKAKU: u16 = 85;
const F1: u16 = 59;
const DIRECTORY: &str = "/dev/input";

/// Keys that no program can get, but the input method.
pub const JAPANESE: u32 = 0xf0101;
pub const HENKAN: u32 = 0xf0102;
pub const MUHENKAN: u32 = 0xf0103;
pub const KANA: u32 = 0xf0104;

/// As on the console.
const REPEAT_AFTER: Duration = Duration::from_millis(250);
const REPEAT_EVERY: Duration = Duration::from_millis(33);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Event {
    pub code: u16,
    pub down: bool,
    pub time: u64,
}

struct Shared {
    queue: Mutex<VecDeque<Event>>,
    ready: OwnedFd,
    stop: OwnedFd,
    /// How often the kernel threw events away.
    dropped: AtomicU32,
    /// A device has been opened at least once.
    found: AtomicBool,
}

/// The thread. While there is none, the devices are free for others.
pub struct Reader {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Reader {
    pub fn new() -> io::Result<Reader> {
        let shared = Shared {
            queue: Mutex::default(),
            ready: sys::event_fd()?,
            stop: sys::event_fd()?,
            dropped: AtomicU32::new(0),
            found: AtomicBool::new(false),
        };
        Ok(Reader { shared: Arc::new(shared), thread: None })
    }
    /// Returns when the devices that are there are open.
    pub fn start(&mut self) {
        self.stop();
        sys::lower(&self.shared.stop);
        let shared = self.shared.clone();
        let (tell, told) = std::sync::mpsc::channel();
        let run = move || {
            sys::place_thread(true);
            let mut devices = Devices::new(shared);
            devices.scan();
            let _ = tell.send(());
            devices.run();
        };
        self.thread = std::thread::Builder::new().name("keys".into()).spawn(run).ok();
        if self.thread.is_some() {
            let _ = told.recv();
        }
    }
    /// Closes the devices. What was read stays in the queue.
    pub fn stop(&mut self) {
        if let Some(t) = self.thread.take() {
            sys::raise(&self.shared.stop);
            let _ = t.join();
        }
    }
    pub fn fd(&self) -> &OwnedFd {
        &self.shared.ready
    }
    pub fn take(&self, out: &mut VecDeque<Event>) {
        sys::lower(&self.shared.ready);
        out.append(&mut self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner));
    }
    pub fn dropped(&self) -> u32 {
        self.shared.dropped.load(Relaxed)
    }
    pub fn found(&self) -> bool {
        self.shared.found.load(Relaxed)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Device {
    path: PathBuf,
    fd: OwnedFd,
    /// As told to the queue.
    down: KeyBits,
    /// It was down before we came: its end is not for us either.
    old: KeyBits,
    /// Only keyboards with letters are kept from others. The device with
    /// Alt and the right Shift of the Pomera also has the lid and the power
    /// key, which the system waits for.
    grab: Grab,
    /// Events were thrown away; the ones up to the next report are useless.
    skipping: bool,
}

#[derive(PartialEq, Eq)]
enum Grab {
    No,
    /// Once no modifier is down, or the console would think it still is.
    Wanted,
    Done,
}

struct Devices {
    shared: Arc<Shared>,
    watch: Option<OwnedFd>,
    devices: Vec<Device>,
    log: KeyLog,
    /// For the tests: only the devices with these names ("a,b").
    only: Option<String>,
}

fn is_modifier(code: u16) -> bool {
    matches!(code, 29 | 42 | 54 | 56 | 97 | 100 | 125 | 126)
}

impl Devices {
    fn new(shared: Arc<Shared>) -> Devices {
        Devices {
            shared,
            watch: sys::watch(Path::new(DIRECTORY)).ok(),
            devices: Vec::new(),
            log: KeyLog::new("keys"),
            only: std::env::var("POMETERM_KEYBOARD").ok(),
        }
    }

    fn scan(&mut self) {
        for entry in fs::read_dir(DIRECTORY).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_name().as_encoded_bytes().starts_with(b"event") && self.devices.iter().all(|d| d.path != path) {
                self.open(path);
                // Opening and closing takes a while; keys do not wait.
                self.read(|_| true);
            }
        }
    }

    /// Takes what the devices have that are ready.
    fn read(&mut self, ready: impl Fn(usize) -> bool) {
        let mut events = Vec::new();
        let mut devices = std::mem::take(&mut self.devices);
        let mut at = 0;
        devices.retain_mut(|d| {
            at += 1;
            if !ready(at - 1) {
                return true;
            }
            let end = loop {
                match sys::device_events(&d.fd, &mut events) {
                    Ok(()) => events.drain(..).for_each(|e| self.event(d, e)),
                    Err(e) => break !sys::would_block(&e),
                }
            };
            d.grab_if_wanted();
            if end {
                self.compare(d, &[0; KEY_BYTES]); // nothing is down any more
            }
            !end
        });
        self.devices = devices;
    }

    fn open(&mut self, path: PathBuf) {
        let Ok(file) = fs::File::options().read(true).custom_flags(libc::O_NONBLOCK).open(&path) else { return };
        let fd = OwnedFd::from(file);
        let Some(keys) = sys::device_keys(&fd) else { return };
        let letters = (30..=38).all(|c| has_bit(&keys, c));
        if !letters && ![54, 56, MENU].iter().any(|c| has_bit(&keys, *c)) {
            return;
        }
        if self.only.as_ref().is_some_and(|only| !only.split(',').any(|n| n == sys::device_name(&fd))) {
            return;
        }
        let mut d = Device {
            path,
            fd,
            down: [0; KEY_BYTES],
            old: [0; KEY_BYTES],
            grab: if letters { Grab::Wanted } else { Grab::No },
            skipping: false,
        };
        // Shift, Ctrl and Alt that are held count; other keys do not.
        let down = sys::device_down(&d.fd);
        for code in (0..KEY_BYTES as u16 * 8).filter(|c| has_bit(&down, *c)) {
            if is_modifier(code) && code != MENU {
                self.push(&mut d, code, true, 0);
            } else {
                set_bit(&mut d.old, code, true);
            }
        }
        d.grab_if_wanted();
        self.shared.found.store(true, Relaxed);
        self.devices.push(d);
    }

    fn push(&mut self, d: &mut Device, code: u16, down: bool, time: u64) {
        if has_bit(&d.old, code) {
            set_bit(&mut d.old, code, down);
            return;
        }
        if has_bit(&d.down, code) == down {
            return;
        }
        set_bit(&mut d.down, code, down);
        self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner).push_back(Event { code, down, time });
        sys::raise(&self.shared.ready);
    }

    /// Everything as the device has it now.
    fn compare(&mut self, d: &mut Device, now: &KeyBits) {
        for code in 0..KEY_BYTES as u16 * 8 {
            if has_bit(now, code) != (has_bit(&d.down, code) || has_bit(&d.old, code)) {
                self.push(d, code, has_bit(now, code), 0);
            }
        }
    }

    fn event(&mut self, d: &mut Device, DeviceEvent(kind, code, value, time): DeviceEvent) {
        const SYN: u16 = 0;
        const KEY: u16 = 1;
        const REPORT: u16 = 0;
        const DROPPED: u16 = 3;
        match (kind, code) {
            (SYN, DROPPED) => {
                d.skipping = true;
                self.shared.dropped.fetch_add(1, Relaxed);
                self.log.note(Stage::Dropped, 0);
            }
            (SYN, REPORT) if d.skipping => {
                d.skipping = false;
                let now = sys::device_down(&d.fd);
                self.compare(d, &now);
            }
            // 2 is the repeat of the kernel. We make our own, which stops
            // when nobody takes the keys.
            (KEY, _) if !d.skipping && value != 2 => {
                // Until the device is ours alone, its keys also go to the
                // console, and we get them from there.
                if d.grab == Grab::Done || is_modifier(code) {
                    self.push(d, code, value != 0, time);
                }
            }
            _ => {}
        }
    }

    fn run(&mut self) {
        loop {
            let mut fds = vec![crate::server::poll_for(&self.shared.stop, POLLIN)];
            fds.extend(self.devices.iter().map(|d| crate::server::poll_for(&d.fd, POLLIN)));
            fds.extend(self.watch.iter().map(|w| crate::server::poll_for(w, POLLIN)));
            sys::poll(&mut fds, None);
            if fds[0].revents != 0 {
                return;
            }
            self.read(|i| fds[i + 1].revents != 0);
            if let Some(w) = self.watch.as_ref().filter(|_| fds.last().is_some_and(|f| f.revents != 0)) {
                while sys::read(w, &mut [0; 4096]).is_ok_and(|n| n > 0) {}
                self.scan();
            }
        }
    }
}

impl Device {
    fn grab_if_wanted(&mut self) {
        let held = |bits: &KeyBits| (0..KEY_BYTES as u16 * 8).any(|c| is_modifier(c) && has_bit(bits, c));
        if self.grab == Grab::Wanted && !held(&self.down) && !held(&self.old) {
            // Another program has it (keyd): then nothing comes from it.
            self.grab = if sys::grab(&self.fd) { Grab::Done } else { Grab::No };
        }
    }
}

// ---- what the keys mean

/// What a key does by the console's table.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Does {
    #[default]
    Nothing,
    Types(char),
    /// Types a letter, on which Caps Lock works.
    Letter(char),
    /// A key without a character.
    Is(u32),
    Holds(u8),
    AltGr,
    Caps,
    Num,
    /// On the number pad: with Num Lock, and without.
    Pad(char, u32),
}

/// For Shift (1) and AltGr (2), by evdev code.
pub struct Table(pub Vec<[Does; 4]>);

impl Table {
    pub fn of_console(fd: &OwnedFd) -> Table {
        let get = |code: u8, table: u8| sys::console_key(fd, table, code).map_or(Does::Nothing, does);
        Table((0..=255).map(|code| std::array::from_fn(|t| get(code, t as u8))).collect())
    }
}

/// One entry of the console's table.
fn does(value: u16) -> Does {
    let (kind, v) = (value >> 8, value & 0xff);
    let typed = |c: char| match c as u32 {
        8 | 127 => Does::Is(keys::BACKSPACE),
        c @ (9 | 13 | 27) => Does::Is(c),
        0..=31 => Does::Nothing,
        _ => Does::Types(c),
    };
    match (kind, v) {
        (0, v) => char::from_u32(v as u32).map_or(Does::Nothing, typed),
        (11, v) => char::from_u32(v as u32).map_or(Does::Nothing, Does::Letter),
        (1, 0..=11) => Does::Is(keys::F1 + v as u32),
        (1, 20) => Does::Is(keys::HOME),
        (1, 21) => Does::Is(keys::INSERT),
        (1, 22) => Does::Is(keys::DELETE),
        (1, 23) => Does::Is(keys::END),
        (1, 24) => Does::Is(keys::PAGE_UP),
        (1, 25) => Does::Is(keys::PAGE_DOWN),
        (2, 1) => Does::Is(keys::ENTER),
        (2, 7) => Does::Caps,
        (2, 8 | 19) => Does::Num,
        (3, v @ 0..=9) => {
            const WITHOUT: [u32; 10] =
                [keys::INSERT, keys::END, keys::DOWN, keys::PAGE_DOWN, keys::LEFT, 0, keys::RIGHT, keys::HOME, keys::UP, keys::PAGE_UP];
            Does::Pad((b'0' + v as u8) as char, WITHOUT[v as usize])
        }
        (3, 10) => Does::Types('+'),
        (3, 11) => Does::Types('-'),
        (3, 12) => Does::Types('*'),
        (3, 13) => Does::Types('/'),
        (3, 14) => Does::Is(keys::ENTER),
        (3, 15) => Does::Types(','),
        (3, 16) => Does::Pad('.', keys::DELETE),
        (6, 0) => Does::Is(keys::DOWN),
        (6, 1) => Does::Is(keys::LEFT),
        (6, 2) => Does::Is(keys::RIGHT),
        (6, 3) => Does::Is(keys::UP),
        (7, 0 | 4 | 5) => Does::Holds(SHIFT),
        (7, 1) => Does::AltGr,
        (7, 2 | 6 | 7) => Does::Holds(CTRL),
        (7, 3) => Does::Holds(ALT),
        (0xf0.., _) => char::from_u32((value ^ 0xf000) as u32).map_or(Does::Nothing, typed),
        _ => Does::Nothing,
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Stroke {
    Key(Key),
    /// The menu key was pressed and let go alone.
    Menu(u32),
    WithMenu(Key),
    /// Ctrl+Alt+F1 and so on: show this console.
    Console(u32),
}

pub struct Keyboard {
    table: Table,
    /// Modifier keys that are down.
    held: Vec<(u16, Does)>,
    num: bool,
    caps: bool,
    /// The menu key is down; false once another key was pressed with it.
    menu: Option<bool>,
    /// Keys whose end the program is to be told.
    down: Vec<(u16, Key)>,
    repeat: Option<(u16, Stroke, Instant)>,
    /// The program wants to know when keys are let go.
    pub releases: bool,
    number: u32,
    log: KeyLog,
}

impl Keyboard {
    pub fn new(table: Table, (num, caps): (bool, bool)) -> Keyboard {
        Keyboard {
            table,
            held: Vec::new(),
            num,
            caps,
            menu: None,
            down: Vec::new(),
            repeat: None,
            releases: false,
            number: 0,
            log: KeyLog::new("front"),
        }
    }

    /// The devices were closed: nothing is down any more.
    pub fn forget(&mut self) {
        self.held.clear();
        self.down.clear();
        (self.menu, self.repeat) = (None, None);
    }

    fn next_number(&mut self, time: u64) -> u32 {
        self.number = self.number.wrapping_add(1);
        self.log.note_at(Stage::Read, self.number, time);
        self.number
    }

    pub fn event(&mut self, e: Event) -> Option<Stroke> {
        let none = [Does::Nothing; 4];
        let entry = *self.table.0.get(e.code as usize).unwrap_or(&none);
        if e.code == MENU {
            if e.down {
                self.menu = Some(true);
                self.repeat = None;
                return None;
            }
            return self.menu.take().filter(|alone| *alone).map(|_| Stroke::Menu(self.next_number(e.time)));
        }
        if let Does::Holds(_) | Does::AltGr = entry[0] {
            self.held.retain(|h| h.0 != e.code);
            if e.down {
                self.held.push((e.code, entry[0]));
            }
            return None;
        }
        if !e.down {
            self.repeat.take_if(|r| r.0 == e.code);
            let key = self.down.iter().position(|d| d.0 == e.code).map(|i| self.down.swap_remove(i).1)?;
            return self.releases.then(|| Stroke::Key(Key { kind: Kind::Release, seq: self.next_number(e.time), text: Vec::new(), ..key }));
        }
        match entry[0] {
            Does::Caps => {
                self.caps = !self.caps;
                return None;
            }
            Does::Num => {
                self.num = !self.num;
                return None;
            }
            _ => {}
        }
        let mut key = self.key(e.code, &entry)?;
        if key.mods == CTRL | ALT && (F1..F1 + 10).contains(&e.code) {
            return Some(Stroke::Console((e.code - F1 + 1) as u32));
        }
        key.seq = self.next_number(e.time);
        self.down.retain(|d| d.0 != e.code);
        let stroke = if let Some(alone) = &mut self.menu {
            *alone = false;
            Stroke::WithMenu(key)
        } else {
            if self.down.len() < 32 {
                self.down.push((e.code, key.clone()));
            }
            Stroke::Key(key)
        };
        let switches = matches!(&stroke, Stroke::Key(k) | Stroke::WithMenu(k) if (JAPANESE..=KANA).contains(&k.code));
        self.repeat = (!switches).then(|| (e.code, stroke.clone(), Instant::now() + REPEAT_AFTER));
        Some(stroke)
    }

    fn key(&self, code: u16, entry: &[Does; 4]) -> Option<Key> {
        let mut mods = self.held.iter().fold(0, |m, h| if let Does::Holds(bit) = h.1 { m | bit } else { m });
        let level = if self.held.iter().any(|h| h.1 == Does::AltGr) { 2 } else { 0 };
        let shift = mods & SHIFT != 0;
        // What a level does not have is as without it.
        let get = |shifted: bool| match (entry[level + shifted as usize], entry[shifted as usize]) {
            (Does::Nothing, other) => other,
            (d, _) => d,
        };
        let typed = |c: char| Key { code: c as u32, ..Key::default() };
        let mut key = match (code, get(false)) {
            (ZENKAKU, _) => Key::new(JAPANESE, 0),
            (GRAVE, d) if !matches!(d, Does::Types(_) | Does::Letter(_)) => Key::new(JAPANESE, 0),
            (92, Does::Nothing) => Key::new(HENKAN, 0),
            (94, Does::Nothing) => Key::new(MUHENKAN, 0),
            (93, Does::Nothing) => Key::new(KANA, 0),
            (_, Does::Is(c)) => Key::new(c, 0),
            (_, Does::Pad(c, _)) if self.num => typed(c),
            (_, Does::Pad(_, 0)) => return None,
            (_, Does::Pad(_, c)) => Key::new(c, 0),
            (_, Does::Types(c) | Does::Letter(c)) => typed(c),
            _ => match get(true) {
                Does::Types(c) | Does::Letter(c) if shift => typed(c),
                _ => return None,
            },
        };
        let lock = self.caps && matches!(get(false), Does::Letter(_));
        let c = match get(shift != lock) {
            Does::Types(c) | Does::Letter(c) => Some(c),
            Does::Pad(c, _) if self.num => Some(c),
            _ => None,
        };
        if let Some(c) = c.filter(|_| char::from_u32(key.code).is_some_and(|c| !c.is_control()) && key.code < 0xf0000) {
            if shift {
                key.shifted = c as u32;
            } else if lock {
                key.code = c as u32;
            }
            if mods & (CTRL | ALT) == 0 {
                key.text = c.encode_utf8(&mut [0; 4]).as_bytes().to_vec();
            }
        }
        if level != 0 {
            mods &= !ALT; // some tables have both on one key
        }
        key.mods = mods;
        Some(key)
    }

    /// When a key that is held comes again.
    pub fn deadline(&self) -> Option<Instant> {
        self.repeat.as_ref().map(|r| r.2)
    }
    /// The key that is held, if it is time. Only to be asked when all events
    /// were taken: its end may be among them.
    pub fn repeated(&mut self) -> Option<Stroke> {
        let now = Instant::now();
        let r = self.repeat.as_mut().filter(|r| r.2 <= now)?;
        // Not all at once after a delay.
        r.2 = now + REPEAT_EVERY;
        let mut stroke = r.1.clone();
        let number = self.next_number(0);
        if let Stroke::Key(k) | Stroke::WithMenu(k) = &mut stroke {
            (k.kind, k.seq) = (Kind::Repeat, number);
        }
        Some(stroke)
    }
    pub fn anything_down(&self) -> bool {
        !self.down.is_empty() || self.menu.is_some()
    }
}
