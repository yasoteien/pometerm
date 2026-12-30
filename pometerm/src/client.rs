// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The UI process: between the session and whoever sits in front.

use crate::front::{Front, Input, View};
use crate::keylog::{KeyLog, Stage};
use crate::proto::{self, *};
use crate::server::poll_for;
use crate::shm::{Frame, FrameReader, HistoryReader};
use crate::sys::{self, POLLIN, POLLOUT};
use crate::text;
use crate::ui::{Outcome, Ui};
use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};
use term::keys::Mouse;
use term::Key;

/// Input that waits for the session (which always reads, unless it hangs).
const OUT_LIMIT: usize = 1024 * 1024;
/// How often input is read while a program does not take what it has.
const SLOW: Duration = Duration::from_millis(100);

pub struct Client {
    front: Box<dyn Front>,
    sock: OwnedFd,
    frames: FrameReader,
    ui: Ui,
    frame: Frame,
    view: View,
    /// The slot of a picture that has not been taken yet.
    pending: Option<u32>,
    draw: bool,
    out: VecDeque<Vec<u8>>,
    out_bytes: usize,
    next_read: Instant,
    clipboard: Vec<u8>,
    log: KeyLog,
    /// Why it is over, once it is.
    end: Option<String>,
}

impl Client {
    pub fn new(front: Box<dyn Front>, sock: OwnedFd, frames: FrameReader, ui: Ui) -> Client {
        Client {
            front,
            sock,
            frames,
            ui,
            frame: Frame::default(),
            view: View::default(),
            pending: None,
            draw: true,
            out: VecDeque::new(),
            out_bytes: 0,
            next_read: Instant::now(),
            clipboard: Vec::new(),
            log: KeyLog::new("client"),
            end: None,
        }
    }

    /// Runs until the session or the visit is over; returns what to tell.
    pub fn run(mut self) -> String {
        while self.end.is_none() {
            self.step();
        }
        let mut last = Vec::new();
        self.front.rest(&mut last);
        for i in last {
            self.input(i);
        }
        self.send(&ToServer::Bye);
        // What was typed still goes to the program.
        let until = Instant::now() + Duration::from_secs(2);
        while !self.out.is_empty() && Instant::now() < until {
            sys::poll(&mut [poll_for(&self.sock, POLLOUT)], Some(Duration::from_millis(100)));
            if !self.flush() {
                break;
            }
        }
        self.end.unwrap_or_default()
    }

    fn step(&mut self) {
        let now = Instant::now();
        let reading = match self.ui.flow {
            _ if self.out_bytes > OUT_LIMIT => false,
            Flow::Free => true,
            Flow::Slow => now >= self.next_read,
            Flow::Stop => false,
        };
        let mut fds = vec![poll_for(&self.sock, POLLIN | if self.out.is_empty() { 0 } else { POLLOUT })];
        self.front.poll(reading, &mut fds);
        let slow = (self.ui.flow == Flow::Slow && !reading).then_some(self.next_read);
        let next = self.front.deadline().into_iter().chain(self.ui.deadline()).chain(slow).min();
        sys::poll(&mut fds, next.map(|t| t.saturating_duration_since(now)));

        let late = self.front.deadline().is_some_and(|t| t <= Instant::now());
        // Not only what was asked for: a front that has gone away tells so too.
        if late || fds[1..].iter().any(|f| f.revents & !POLLOUT != 0) {
            let mut inputs = Vec::new();
            self.front.read(self.ui.taker(), &mut inputs);
            self.next_read = Instant::now() + SLOW;
            for i in inputs {
                self.input(i);
            }
        }
        // When the session is gone, its last message may tell why.
        if !self.flush() || fds[0].revents != 0 {
            self.messages();
        }
        self.draw |= self.ui.tick();
        if (self.draw || self.pending.is_some()) && self.front.ready() {
            self.show();
        }
    }

    fn send(&mut self, m: &ToServer) {
        let m = m.encode();
        self.out_bytes += m.len();
        self.out.push_back(m);
        self.flush();
    }

    /// False when the session is gone.
    fn flush(&mut self) -> bool {
        while let Some(m) = self.out.front() {
            match proto::send(&self.sock, m, None) {
                Ok(()) => {
                    self.out_bytes -= m.len();
                    self.out.pop_front();
                }
                Err(e) if sys::would_block(&e) || e.raw_os_error() == Some(libc::ENOBUFS) => return true,
                Err(_) => return false,
            }
        }
        true
    }

    fn pass(&mut self, k: Key) {
        self.log.note(Stage::Sent, k.seq);
        #[cfg(feature = "fault")]
        if std::env::var("POMETERM_LOSE").is_ok_and(|n| n == k.seq.to_string()) {
            return;
        }
        self.send(&ToServer::Key(k));
    }

    fn input(&mut self, i: Input) {
        let outcome = match i {
            Input::Key(k) if self.end.is_some() => Outcome::Pass(k), // read together with the last command
            Input::Key(k) => {
                let seq = k.seq;
                let o = self.ui.key(k, &self.frame);
                self.note_command(&o, seq);
                o
            }
            Input::WithMenu(k) => {
                self.log.note(Stage::Command, k.seq);
                self.ui.with_menu(k, &self.frame)
            }
            Input::Menu { seq } => {
                self.log.note(Stage::Command, seq);
                self.ui.menu()
            }
            Input::Paste { data, begin, end } => {
                if self.ui.busy() {
                    self.ui.text(&data);
                    self.draw = true;
                    return;
                }
                let pieces = data.len().div_ceil(PIECE).max(1);
                for n in 0..pieces {
                    let data = data[n * PIECE..data.len().min((n + 1) * PIECE)].to_vec();
                    self.send(&ToServer::Paste { begin: begin && n == 0, end: end && n + 1 == pieces, data });
                }
                return;
            }
            Input::Mouse(m) => {
                if m.y > 0 && !self.ui.busy() {
                    self.send(&ToServer::Mouse(Mouse { y: m.y - 1, ..m }));
                }
                return;
            }
            Input::Focus(on) => return self.send(&ToServer::Focus(on)),
            Input::Resized => {
                self.ui.leave_history();
                let (cols, rows) = self.front.size();
                self.draw = true;
                return self.send(&ToServer::Size(cols as u32, rows.saturating_sub(1) as u32));
            }
            Input::Say(s) => {
                self.ui.say(&s);
                self.draw = true;
                return;
            }
            Input::Redraw => {
                self.draw = true;
                return;
            }
            Input::Gone => {
                self.end.get_or_insert(String::new());
                return;
            }
        };
        match outcome {
            Outcome::Pass(k) => return self.pass(k),
            Outcome::Command(c) => self.send(&ToServer::Command(c)),
            Outcome::Copy(text) => {
                for (n, data) in text.chunks(PIECE).enumerate() {
                    self.send(&ToServer::Copy { begin: n == 0, data: data.to_vec() });
                }
                self.front.clipboard(&text);
            }
            Outcome::Detach => {
                self.end = Some(text::detached(&self.ui.session));
            }
            Outcome::Redraw => self.front.redraw(),
            Outcome::Adjust(what) => {
                let size = self.front.size();
                if let Some(s) = self.front.adjust(what) {
                    self.ui.say(&s);
                }
                if self.front.size() != size {
                    self.input(Input::Resized);
                }
            }
            Outcome::Nothing => {}
        }
        self.draw = true;
    }

    fn note_command(&mut self, o: &Outcome, seq: u32) {
        if !matches!(o, Outcome::Pass(_)) {
            self.log.note(Stage::Command, seq);
        }
    }

    fn messages(&mut self) {
        loop {
            let (m, fd) = match proto::receive(&self.sock) {
                Ok(Some(m)) => m,
                Err(e) if sys::would_block(&e) => return,
                _ => {
                    self.end.get_or_insert(text::LOST.into());
                    return;
                }
            };
            match ToClient::decode(&m) {
                Some(ToClient::State { current, flow, windows }) => {
                    self.draw |= (flow, current) != (self.ui.flow, self.ui.current) || windows != self.ui.windows;
                    (self.ui.current, self.ui.flow, self.ui.windows) = (current, flow, windows);
                }
                Some(ToClient::Frame(slot)) => self.pending = Some(slot),
                Some(ToClient::History(id)) => {
                    self.ui.leave_history();
                    self.ui.history = fd.and_then(|f| HistoryReader::new(&f).ok()).map(|h| (id, h));
                }
                Some(ToClient::Clipboard { begin, end, data }) => {
                    if begin {
                        self.clipboard.clear();
                    }
                    self.clipboard.extend(data);
                    if end {
                        let text = std::mem::take(&mut self.clipboard);
                        self.front.clipboard(&text);
                    }
                }
                Some(ToClient::Bell) => self.front.bell(),
                Some(ToClient::Lend) => {
                    let ok = self.front.lend();
                    self.send(&ToServer::Lent(ok));
                }
                Some(ToClient::TakeBack) => {
                    self.front.take_back();
                    self.draw = true;
                }
                Some(ToClient::End(s)) => {
                    self.end.get_or_insert(s);
                }
                _ => {}
            }
        }
    }

    fn show(&mut self) {
        if let Some(slot) = self.pending.take() {
            let mut f = std::mem::take(&mut self.frame);
            // The session does not touch the slot until it is told that the
            // picture was taken, so this only fails after a takeover.
            if self.frames.read(slot as usize, &mut f) {
                self.front.wishes(f.kitty, f.mouse);
            }
            self.frame = f;
            self.send(&ToServer::Taken);
        }
        self.draw = false;
        self.ui.compose(&mut self.view, &self.frame, self.front.size(), self.front.ime());
        self.front.draw(&self.view);
    }
}
