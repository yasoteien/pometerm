// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! One session: the windows with their programs, terminals and histories.
//! It has no screen of its own and never waits for one: a UI connects, is
//! told when there is a new picture, and may go away at any moment.

use crate::keylog::{KeyLog, Stage};
use crate::proto::{self, *};
use crate::shm::{FrameWriter, HistoryWriter};
use crate::sys::{self, pollfd, POLLIN, POLLOUT};
use crate::text;
use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::process::Command as Process;
use std::time::{Duration, Instant};
use term::{keys, Vt};

/// The time between two pictures, at least.
const FRAME: Duration = Duration::from_millis(16);
/// A program that does not end its synchronized update is not waited for.
const SYNC_LIMIT: Duration = Duration::from_secs(1);
/// Output taken from one window before the keys are looked at again.
const OUTPUT_PIECE: usize = 16 * 1024;
/// Input that waits for a program: above these the UI reads more slowly, or
/// not at all. Nothing that has arrived is thrown away.
const INPUT_SLOW: usize = 1024 * 1024;
const INPUT_STOP: usize = 4 * 1024 * 1024;
/// Answers of the terminal are given up when the program does not read them.
const REPLY_LIMIT: usize = 64 * 1024;
const COPY_LIMIT: usize = 1024 * 1024;
const MAX_WINDOWS: usize = 30;
/// The last output of a program may come a little after its end.
const LAST_OUTPUT: Duration = Duration::from_millis(200);

struct Window {
    id: u32,
    number: u32,
    name: String,
    /// Given by the user: does not follow the program any more.
    named: bool,
    pty: OwnedFd,
    pid: libc::pid_t,
    vt: Vt<HistoryWriter>,
    history: OwnedFd,
    input: VecDeque<u8>,
    /// Total of bytes put into and taken from input.
    put: u64,
    taken: u64,
    /// The keys in it: where their last byte is, and their number.
    keys: VecDeque<(u64, u32)>,
    /// A bracketed paste has begun and not ended.
    pasting: bool,
    bell: bool,
    /// Every program that had the terminal is gone.
    closed: bool,
    /// The first program ended.
    ended: Option<Instant>,
    sync_since: Option<Instant>,
}

struct Client {
    sock: OwnedFd,
    /// The UI has taken the last picture.
    ready: bool,
    slot: usize,
    history_sent: u32,
    focused: bool,
    /// Messages that did not fit into the socket.
    out: VecDeque<Vec<u8>>,
    /// It does not listen any more; what it sent is still to be read.
    deaf: bool,
}

/// A program that asked for the screen: it has it for as long as its
/// connection lasts.
struct Lease {
    sock: OwnedFd,
    /// The UI has answered.
    given: bool,
}

pub struct Server {
    name: String,
    dir: PathBuf,
    listener: OwnedFd,
    signals: OwnedFd,
    guests: Vec<(OwnedFd, Instant)>,
    client: Option<Client>,
    lease: Option<Lease>,
    /// Programs that need the whole screen.
    apps: Vec<String>,
    windows: Vec<Window>,
    current: u32,
    last: u32,
    next_id: u32,
    size: (usize, usize),
    frames: FrameWriter,
    frames_fd: OwnedFd,
    dirty: bool,
    /// Show it now, also in the middle of an update.
    force: bool,
    shown: Option<Instant>,
    state_sent: Vec<u8>,
    flow: Flow,
    names_due: Option<Instant>,
    copy: Vec<u8>,
    log: KeyLog,
    /// Keys that arrived for a window whose program had ended.
    late_keys: u64,
    failures: u32,
}

/// Runs until the last window is closed. command: for the first window,
/// with its name, instead of the shell. apps: see lend.rs.
pub fn run(name: String, dir: PathBuf, listener: OwnedFd, size: (usize, usize), command: Option<(String, String)>, apps: Vec<String>) -> i32 {
    let mut s = match Server::new(name, dir, listener, size, apps) {
        Ok(s) => s,
        Err(_) => return 1,
    };
    let opened = match &command {
        Some((name, command)) => s.open_command(name, command),
        None => s.open_window(None),
    };
    if opened.is_err() {
        let _ = std::fs::remove_file(s.dir.join(&s.name));
        return 1;
    }
    let mut panics = 0;
    while !s.windows.is_empty() {
        // A mistake in here must not take all the windows along.
        match catch_unwind(AssertUnwindSafe(|| s.step())) {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => {
                panics += 1;
                s.failures += 1;
                if panics > 100 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    let _ = std::fs::remove_file(s.dir.join(&s.name));
    s.drop_client(text::SESSION_OVER);
    0
}

impl Server {
    fn new(name: String, dir: PathBuf, listener: OwnedFd, size: (usize, usize), apps: Vec<String>) -> io::Result<Server> {
        sys::ignore_signals(&[libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGPIPE]);
        let signals = sys::signal_fd(&[libc::SIGCHLD, libc::SIGTERM])?;
        let (frames, frames_fd) = FrameWriter::new()?;
        Ok(Server {
            name,
            dir,
            listener,
            signals,
            guests: Vec::new(),
            client: None,
            lease: None,
            apps,
            windows: Vec::new(),
            current: 0,
            last: 0,
            next_id: 1,
            size: term::vt::clamp_size(size.0, size.1),
            frames,
            frames_fd,
            dirty: false,
            force: false,
            shown: None,
            state_sent: Vec::new(),
            flow: Flow::Free,
            names_due: None,
            copy: Vec::new(),
            log: KeyLog::new("server"),
            late_keys: 0,
            failures: 0,
        })
    }

    fn find(&self, id: u32) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    /// One round: false when the session is to end.
    fn step(&mut self) -> bool {
        let mut fds = vec![poll_in(&self.listener), poll_in(&self.signals)];
        fds.extend(self.guests.iter().map(|(s, _)| poll_in(s)));
        let guests = self.guests.len();
        let client = fds.len();
        if let Some(c) = &self.client {
            fds.push(poll_for(&c.sock, POLLIN | if c.out.is_empty() { 0 } else { POLLOUT }));
        }
        let lease = fds.len();
        fds.extend(self.lease.iter().map(|l| poll_in(&l.sock)));
        let first_window = fds.len();
        let ids: Vec<u32> = self.windows.iter().map(|w| w.id).collect();
        for w in &self.windows {
            let mut f = poll_for(&w.pty, POLLIN | if w.input.is_empty() { 0 } else { POLLOUT });
            if w.closed {
                f.fd = -1;
            }
            fds.push(f);
        }
        sys::poll(&mut fds, self.timeout());

        if fds[1].revents != 0 && self.take_signals() {
            return false;
        }
        if client < lease && fds[client].revents != 0 {
            self.serve_client();
        }
        if lease < first_window && fds[lease].revents != 0 {
            // It has nothing more to say: this is its end.
            self.lease = None;
            self.tell(&ToClient::TakeBack);
        }
        for i in (0..guests).rev() {
            if fds[2 + i].revents != 0 {
                let (sock, _) = self.guests.remove(i);
                self.meet(sock);
            }
        }
        self.guests.retain(|(_, since)| since.elapsed() < Duration::from_secs(5));
        if fds[0].revents != 0 {
            while let Ok(s) = sys::accept(&self.listener) {
                if self.guests.len() < 16 {
                    self.guests.push((s, Instant::now()));
                }
            }
        }
        // By id: the messages may have opened and closed windows.
        for (id, f) in ids.iter().zip(&fds[first_window..]) {
            if f.revents == 0 {
                continue;
            }
            if let Some(i) = self.find(*id) {
                self.read_window(i);
                // Keys are not to wait for the output of all the windows.
                self.serve_client();
            }
        }
        for i in 0..self.windows.len() {
            self.write_input(i);
        }
        self.close_ended();
        self.update_names();
        if self.windows.is_empty() {
            return false;
        }
        self.publish();
        self.send_state();
        self.flush_client();
        if self.client.is_none() {
            self.keep_socket();
        }
        true
    }

    fn timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut at: Option<Instant> = self.names_due;
        let mut sooner = |t: Instant| at = Some(at.map_or(t, |a| a.min(t)));
        if self.dirty && self.client.as_ref().is_some_and(|c| c.ready && !c.deaf) {
            let due = self.shown.map_or(now, |t| t + FRAME);
            let sync = self.find(self.current).and_then(|i| self.windows[i].sync_since).map(|t| t + SYNC_LIMIT);
            sooner(if self.force { now } else { sync.map_or(due, |s| s.max(due)) });
        }
        for w in &self.windows {
            if let Some(t) = w.ended {
                sooner(t + LAST_OUTPUT);
            }
            if !w.input.is_empty() && !w.closed {
                // The kernel tells when there is room; this is for the case
                // that it does not.
                sooner(now + Duration::from_millis(100));
            }
        }
        if self.client.is_none() || !self.guests.is_empty() {
            sooner(now + Duration::from_secs(5));
        }
        at.map(|t| t.saturating_duration_since(now))
    }

    fn take_signals(&mut self) -> bool {
        let got = sys::signals(&self.signals);
        while let Some(pid) = sys::reap() {
            if let Some(w) = self.windows.iter_mut().find(|w| w.pid == pid) {
                w.ended = Some(Instant::now());
            }
        }
        got.contains(&libc::SIGTERM)
    }

    /// The socket goes when the login session's directory is cleaned up:
    /// without it nobody could come back.
    fn keep_socket(&mut self) {
        let path = self.dir.join(&self.name);
        if !path.exists() && proto::make_directory(&self.dir).is_ok() {
            if let Ok(l) = sys::listen(&path) {
                self.listener = l;
            }
        }
    }

    // ---- windows

    /// A window for one command. What went wrong stays on the screen until
    /// it is read.
    fn open_command(&mut self, name: &str, command: &str) -> io::Result<()> {
        const SCRIPT: &str = "sh -c \"$1\"; s=$?; [ $s = 0 ] || { printf \"\\n$2\" $s; read -r _; }";
        let mut p = Process::new("/bin/sh");
        p.args(["-c", SCRIPT, "pometerm", command, text::COMMAND_OVER]);
        self.open_window(Some(p))?;
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == self.current).filter(|_| !name.is_empty()) {
            w.name = name.into();
            w.named = true;
        }
        Ok(())
    }

    /// A window with this program or the shell.
    fn open_window(&mut self, program: Option<Process>) -> io::Result<()> {
        if self.windows.len() >= MAX_WINDOWS {
            return Err(io::Error::other(text::TOO_MANY_TABS));
        }
        let shell = || std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
        let mut p = program.unwrap_or_else(|| Process::new(shell()));
        if let Ok(path) = crate::lend::path_with_scripts(&self.apps) {
            p.env("PATH", path);
        }
        // The plain console of the Pomera cannot show Japanese, so its shell
        // has another language; this is the one that was put aside.
        if let Some(lang) = std::env::var_os("POMERA_LANG").filter(|l| !l.is_empty()) {
            p.env("LANG", lang);
        }
        p.env("TERM", "xterm-256color").env("COLORTERM", "truecolor").env("POMETERM", &self.name);
        for v in ["TERMCAP", "TMUX", "TMUX_PANE", "STY", "WINDOW", "LINES", "COLUMNS", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"] {
            p.env_remove(v);
        }
        let (history, fd) = HistoryWriter::new()?;
        let (pty, pid) = sys::spawn(p, self.size.0, self.size.1)?;
        let id = self.next_id;
        self.next_id += 1;
        let number = (1..).find(|n| self.windows.iter().all(|w| w.number != *n)).unwrap_or(1);
        self.windows.push(Window {
            id,
            number,
            name: String::new(),
            named: false,
            pty,
            pid,
            vt: Vt::new(self.size.0, self.size.1, history),
            history: fd,
            input: VecDeque::new(),
            put: 0,
            taken: 0,
            keys: VecDeque::new(),
            pasting: false,
            bell: false,
            closed: false,
            ended: None,
            sync_since: None,
        });
        self.windows.sort_by_key(|w| w.number);
        self.names_due = Some(Instant::now());
        self.show(id);
        Ok(())
    }

    fn show(&mut self, id: u32) {
        let Some(i) = self.find(id) else { return };
        if id != self.current {
            let focused = self.client.as_ref().is_some_and(|c| c.focused);
            if focused {
                self.report_focus(false);
            }
            self.last = self.current;
            self.current = id;
            if focused {
                self.report_focus(true);
            }
        }
        self.windows[i].bell = false;
        (self.dirty, self.force) = (true, true);
    }

    fn report_focus(&mut self, on: bool) {
        if let Some(i) = self.find(self.current).filter(|&i| self.windows[i].vt.focus) {
            self.queue(i, if on { b"\x1b[I" } else { b"\x1b[O" });
        }
    }

    fn close_ended(&mut self) {
        for i in (0..self.windows.len()).rev() {
            let w = &self.windows[i];
            // A program in the background that keeps the terminal does not
            // hold the window.
            if w.ended.is_some_and(|t| w.closed || t.elapsed() >= LAST_OUTPUT) {
                self.close_window(i);
            }
        }
    }

    fn close_window(&mut self, i: usize) {
        let w = self.windows.remove(i);
        self.late_keys += w.keys.len() as u64;
        if w.ended.is_none() {
            sys::hang_up(w.pid);
        }
        if w.id == self.current && !self.windows.is_empty() {
            let next = self.find(self.last).unwrap_or(i.min(self.windows.len() - 1));
            let id = self.windows[next].id;
            self.show(id);
        }
    }

    fn update_names(&mut self) {
        if self.names_due.is_none_or(|t| t > Instant::now()) {
            return;
        }
        self.names_due = None;
        for w in self.windows.iter_mut().filter(|w| !w.named) {
            let pid = sys::foreground(&w.pty).unwrap_or(w.pid);
            if let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
                w.name = s.trim_end().chars().filter(|c| !c.is_control()).collect();
            }
        }
    }

    fn read_window(&mut self, i: usize) {
        let mut buf = [0u8; OUTPUT_PIECE];
        let mut n = 0;
        while n < buf.len() {
            match sys::read(&self.windows[i].pty, &mut buf[n..]) {
                Ok(0) => self.windows[i].closed = true,
                Ok(got) => {
                    n += got;
                    continue;
                }
                Err(e) if sys::would_block(&e) => {}
                Err(_) => self.windows[i].closed = true,
            }
            break;
        }
        if n == 0 {
            return;
        }
        let current = self.windows[i].id == self.current;
        self.names_due = self.names_due.or(Some(Instant::now() + Duration::from_millis(300)));
        let mut at = 0;
        while at < n {
            at += self.feed(i, &buf[at..n]);
            if current {
                self.dirty = true;
                if at < n {
                    self.publish(); // a finished picture, and more to come
                }
            }
        }
        let w = &mut self.windows[i];
        let reply = std::mem::take(&mut w.vt.events.reply);
        if w.input.len() < REPLY_LIMIT {
            self.queue(i, &reply);
        }
        let w = &mut self.windows[i];
        let bell = std::mem::take(&mut w.vt.events.bell);
        let clipboard = w.vt.events.clipboard.take();
        if bell {
            if current && self.client.is_some() {
                self.tell(&ToClient::Bell);
            } else {
                w.bell = true;
            }
        }
        if let Some(text) = clipboard {
            self.offer_clipboard(&text);
            self.copy = text;
        }
    }

    /// Gives output to the terminal. If that fails, only this window loses
    /// its screen; the program goes on.
    fn feed(&mut self, i: usize, data: &[u8]) -> usize {
        let w = &mut self.windows[i];
        let result = catch_unwind(AssertUnwindSafe(|| {
            #[cfg(feature = "fault")]
            assert!(!data.windows(8).any(|s| s == b"\x1b]7777;\x07"), "asked for");
            w.vt.feed(data)
        }));
        let n = result.unwrap_or_else(|_| {
            self.renew_terminal(i);
            data.len()
        });
        let w = &mut self.windows[i];
        w.sync_since = if w.vt.sync { w.sync_since.or_else(|| Some(Instant::now())) } else { None };
        n
    }

    fn renew_terminal(&mut self, i: usize) {
        self.failures += 1;
        let w = &mut self.windows[i];
        if let Ok((history, fd)) = HistoryWriter::new() {
            w.vt = Vt::new(self.size.0, self.size.1, history);
            w.history = fd;
            w.vt.feed(text::RENEWED.as_bytes());
        }
        if let Some(c) = &mut self.client {
            c.history_sent = 0;
        }
        (self.dirty, self.force) = (true, true);
    }

    fn resize(&mut self, cols: usize, rows: usize) {
        let size = term::vt::clamp_size(cols, rows);
        if size == self.size {
            return;
        }
        self.size = size;
        for i in 0..self.windows.len() {
            let vt = &mut self.windows[i].vt;
            if catch_unwind(AssertUnwindSafe(|| vt.resize(size.0, size.1))).is_err() {
                self.renew_terminal(i);
            }
            sys::set_size(&self.windows[i].pty, size.0, size.1);
        }
        (self.dirty, self.force) = (true, true);
    }

    // ---- input

    fn queue(&mut self, i: usize, bytes: &[u8]) {
        let w = &mut self.windows[i];
        w.input.extend(bytes);
        w.put += bytes.len() as u64;
        self.write_input(i);
    }

    /// Writes what the program's side of the terminal takes now.
    fn write_input(&mut self, i: usize) {
        let w = &mut self.windows[i];
        while !w.input.is_empty() && !w.closed {
            let (head, _) = w.input.as_slices();
            match sys::write(&w.pty, head) {
                Ok(n) if n > 0 => {
                    w.input.drain(..n);
                    w.taken += n as u64;
                }
                _ => break,
            }
        }
        while let Some(&(_, number)) = w.keys.front().filter(|k| k.0 <= w.taken) {
            w.keys.pop_front();
            self.log.note(Stage::Written, number);
        }
    }

    fn paste(&mut self, i: usize, data: &[u8], begin: bool, end: bool) {
        if begin && self.windows[i].vt.paste {
            self.windows[i].pasting = true;
            self.queue(i, b"\x1b[200~");
        }
        self.queue(i, data);
        if end && std::mem::take(&mut self.windows[i].pasting) {
            self.queue(i, b"\x1b[201~");
        }
    }

    // ---- the UI

    /// A new connection said something.
    fn meet(&mut self, sock: OwnedFd) {
        let hello = proto::receive(&sock).ok().flatten().and_then(|(m, _)| ToServer::decode(&m));
        let Some(ToServer::Hello { version, purpose, take, cols, rows, name, command }) = hello else { return };
        let answer = |m: ToClient| {
            let _ = proto::send(&sock, &m.encode(), None);
        };
        if version != VERSION {
            answer(ToClient::Refuse(text::is_other_version(&self.name, VERSION, version)));
            return;
        }
        match purpose {
            Purpose::About => answer(ToClient::About { attached: self.client.is_some(), windows: self.windows.len() as u32 }),
            Purpose::Stats => answer(ToClient::Info(self.stats())),
            Purpose::Window => match self.open_command(&name, &command) {
                Ok(()) => answer(ToClient::Info(String::new())),
                Err(e) => answer(ToClient::Refuse(e.to_string())),
            },
            Purpose::Attach => {
                if self.client.is_some() && !take {
                    answer(ToClient::Refuse(text::is_attached(&self.name)));
                    return;
                }
                self.drop_client(text::TAKEN_OVER);
                if proto::send(&sock, &ToClient::Welcome { name: self.name.clone() }.encode(), Some(&self.frames_fd)).is_err() {
                    return;
                }
                self.client = Some(Client { sock, ready: true, slot: 0, history_sent: 0, focused: true, out: VecDeque::new(), deaf: false });
                self.state_sent.clear();
                self.resize(cols as usize, rows as usize);
                self.report_focus(true);
                if let Some(i) = self.find(self.current) {
                    self.windows[i].bell = false;
                }
                (self.dirty, self.force) = (true, true);
                if self.lease.as_ref().is_some_and(|l| l.given) {
                    self.tell(&ToClient::Lend);
                }
            }
            Purpose::Lend if self.lease.is_some() => answer(ToClient::Refuse(text::LENT_ALREADY.into())),
            Purpose::Lend if self.client.is_none() => answer(ToClient::Info(String::new())),
            Purpose::Lend => {
                self.lease = Some(Lease { sock, given: false });
                self.tell(&ToClient::Lend);
            }
        }
    }

    /// The UI has given the screen away, or has none.
    fn lent(&mut self, ok: bool) {
        let Some(l) = self.lease.as_mut().filter(|l| !l.given) else { return };
        let answer = if ok { ToClient::Lend } else { ToClient::Info(String::new()) };
        l.given = ok;
        // If it is gone, the socket tells so.
        let _ = proto::send(&l.sock, &answer.encode(), None);
        if !ok {
            self.lease = None;
        }
    }

    fn stats(&self) -> String {
        let waiting: usize = self.windows.iter().map(|w| w.keys.len()).sum();
        text::stats(self.log.count(Stage::Sent), self.log.count(Stage::Written), waiting, self.late_keys, self.failures)
    }

    fn drop_client(&mut self, reason: &str) {
        self.serve_client(); // its last keys
        if let Some(c) = &self.client {
            // It may not read any more: whether this arrives does not matter.
            let _ = proto::send(&c.sock, &ToClient::End(reason.into()).encode(), None);
            self.client_gone();
        }
    }

    fn client_gone(&mut self) {
        if self.client.take().is_some_and(|c| c.focused) {
            self.report_focus(false);
        }
        self.lent(false); // the program can run as it is
        // The rest of a paste will not come.
        for i in 0..self.windows.len() {
            self.paste(i, b"", false, true);
        }
    }

    /// Everything that the UI has sent so far.
    fn serve_client(&mut self) {
        for _ in 0..1000 {
            let Some(c) = &self.client else { return };
            match proto::receive(&c.sock) {
                Ok(Some((m, _))) => match ToServer::decode(&m) {
                    Some(ToServer::Bye) => return self.client_gone(),
                    Some(m) => self.message(m),
                    None => {}
                },
                Err(e) if sys::would_block(&e) => return,
                _ => return self.client_gone(),
            }
        }
    }

    fn message(&mut self, m: ToServer) {
        let Some(i) = self.find(self.current) else { return };
        match m {
            ToServer::Key(k) => {
                self.log.note(Stage::Sent, k.seq);
                let w = &mut self.windows[i];
                let bytes = keys::encode(&k, w.vt.key_modes());
                w.keys.push_back((w.put + bytes.len() as u64, k.seq));
                self.queue(i, &bytes);
            }
            ToServer::Paste { begin, end, data } => self.paste(i, &data, begin, end),
            ToServer::Mouse(m) => {
                let w = &self.windows[i];
                if (m.x as usize) < w.vt.cols() && (m.y as usize) < w.vt.rows() {
                    let bytes = keys::encode_mouse(&m, w.vt.mouse, w.vt.mouse_sgr);
                    self.queue(i, &bytes);
                }
            }
            ToServer::Focus(on) => {
                if let Some(c) = &mut self.client {
                    c.focused = on;
                }
                self.report_focus(on);
            }
            ToServer::Size(cols, rows) => self.resize(cols as usize, rows as usize),
            ToServer::Command(c) => self.command(c),
            ToServer::Taken => {
                if let Some(c) = &mut self.client {
                    c.ready = true;
                }
            }
            ToServer::Copy { begin, data } => {
                if begin {
                    self.copy.clear();
                }
                let room = COPY_LIMIT.saturating_sub(self.copy.len());
                self.copy.extend(&data[..data.len().min(room)]);
            }
            ToServer::Lent(ok) => self.lent(ok),
            ToServer::Hello { .. } | ToServer::Bye => {}
        }
    }

    fn command(&mut self, c: Command) {
        let Some(at) = self.find(self.current) else { return };
        let count = self.windows.len();
        match c {
            Command::New => {
                if let Err(e) = self.open_window(None) {
                    self.feed(at, text::no_tab(e).as_bytes());
                    self.dirty = true;
                }
            }
            Command::Goto(n) => {
                if let Some(w) = self.windows.iter().find(|w| w.number == n) {
                    self.show(w.id);
                }
            }
            Command::Next => self.show(self.windows[(at + 1) % count].id),
            Command::Previous => self.show(self.windows[(at + count - 1) % count].id),
            Command::Last => self.show(self.last),
            Command::Select(id) => self.show(id),
            Command::Close(id) => {
                if let Some(i) = self.find(id) {
                    self.close_window(i);
                }
            }
            Command::Rename(id, name) => {
                if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                    w.named = !name.is_empty();
                    w.name = name.chars().filter(|c| !c.is_control()).take(60).collect();
                    self.names_due = Some(Instant::now());
                }
            }
            Command::Paste => {
                // Lines end as with Enter; no ESC, which could end the paste.
                let text = self.copy.iter().filter(|&&b| b != 0x1b).map(|&b| if b == b'\n' { b'\r' } else { b });
                let text: Vec<u8> = text.collect();
                self.paste(at, &text, true, true);
            }
        }
    }

    // ---- to the UI

    /// Writes the picture when the UI can take one and it is time.
    fn publish(&mut self) {
        let Some(i) = self.find(self.current) else { return };
        let Some(c) = &mut self.client else { return };
        if !self.dirty || !c.ready || c.deaf || c.out.len() > 100 {
            return;
        }
        let w = &mut self.windows[i];
        if !self.force {
            if self.shown.is_some_and(|t| t.elapsed() < FRAME) {
                return;
            }
            if let Some(t) = w.sync_since {
                if t.elapsed() < SYNC_LIMIT {
                    return;
                }
                w.vt.sync = false;
                w.sync_since = None;
            }
        }
        if c.history_sent != w.id {
            // Before the picture that belongs to it.
            if !c.out.is_empty() || proto::send(&c.sock, &ToClient::History(w.id).encode(), Some(&w.history)).is_err() {
                return;
            }
            c.history_sent = w.id;
        }
        c.slot ^= 1;
        let (slot, frames) = (c.slot, &mut self.frames);
        if catch_unwind(AssertUnwindSafe(|| frames.write(slot, w.id, &mut w.vt))).is_err() {
            self.renew_terminal(i);
            return;
        }
        c.ready = false;
        (self.dirty, self.force) = (false, false);
        self.shown = Some(Instant::now());
        self.send_state(); // the tabs and the picture change together
        self.tell(&ToClient::Frame(slot as u32));
    }

    fn send_state(&mut self) {
        let Some(i) = self.find(self.current) else { return };
        let waiting = self.windows[i].input.len();
        self.flow = match self.flow {
            _ if waiting >= INPUT_STOP => Flow::Stop,
            Flow::Stop if waiting >= INPUT_STOP / 2 => Flow::Stop,
            Flow::Free if waiting < INPUT_SLOW => Flow::Free,
            _ if waiting < INPUT_SLOW / 2 => Flow::Free,
            _ => Flow::Slow,
        };
        if self.client.is_none() {
            return;
        }
        let list = self.windows.iter().map(|w| WindowInfo {
            id: w.id,
            number: w.number,
            name: w.name.clone(),
            title: w.vt.title.clone(),
            bell: w.bell,
        });
        let m = ToClient::State { current: self.current, flow: self.flow, windows: list.collect() }.encode();
        if m != self.state_sent {
            self.state_sent.clone_from(&m);
            self.tell_bytes(m);
        }
    }

    fn offer_clipboard(&mut self, text: &[u8]) {
        let pieces = text.chunks(PIECE).count();
        for (i, data) in text.chunks(PIECE).enumerate() {
            self.tell(&ToClient::Clipboard { begin: i == 0, end: i + 1 == pieces, data: data.to_vec() });
        }
    }

    fn tell(&mut self, m: &ToClient) {
        self.tell_bytes(m.encode());
    }

    fn tell_bytes(&mut self, m: Vec<u8>) {
        if let Some(c) = &mut self.client {
            if c.out.len() < 200 {
                c.out.push_back(m);
            } else {
                // The UI stands still. It gets the newest state later; bells
                // and clipboards beyond this are of no use to it.
                self.state_sent.clear();
            }
        }
        self.flush_client();
    }

    fn flush_client(&mut self) {
        while let Some(c) = &mut self.client {
            if c.deaf {
                c.out.clear();
            }
            let Some(m) = c.out.front() else { return };
            match proto::send(&c.sock, m, None) {
                Ok(()) => {
                    c.out.pop_front();
                }
                Err(e) if sys::would_block(&e) || e.raw_os_error() == Some(libc::ENOBUFS) => return,
                Err(_) => c.deaf = true,
            }
        }
    }
}

pub fn poll_for(fd: &OwnedFd, events: libc::c_short) -> pollfd {
    pollfd { fd: fd.as_raw_fd(), events, revents: 0 }
}
fn poll_in(fd: &OwnedFd) -> pollfd {
    poll_for(fd, POLLIN)
}
