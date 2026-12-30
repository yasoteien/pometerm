// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Counts each key at the points it passes, to find where one gets lost.
//! With POMETERM_KEYLOG=<path>, every process also writes a line per key,
//! "stage number microseconds", to <path>.<process>.

use std::fs::File;
use std::io::Write;

/// The stage after these is the program in the window, which counts itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Read from the keyboard or the terminal.
    Read = 1,
    /// Given to the input method.
    Ime = 2,
    /// Sent to the server.
    Sent = 3,
    /// Written to the pseudo terminal, whole.
    Written = 4,
    /// Not a key: a picture was shown (its number), the kernel threw events
    /// of the keyboard away.
    Shown = 6,
    Dropped = 7,
    /// Used for a command of pometerm.
    Command = 9,
}

pub struct KeyLog {
    counts: [u64; 10],
    file: Option<File>,
}

impl KeyLog {
    pub fn new(process: &str) -> KeyLog {
        let file = std::env::var("POMETERM_KEYLOG").ok().and_then(|p| File::create(format!("{p}.{process}")).ok());
        KeyLog { counts: [0; 10], file }
    }
    pub fn note(&mut self, stage: Stage, number: u32) {
        self.note_at(stage, number, 0);
    }
    /// With the time when it happened (CLOCK_REALTIME, microseconds; 0: now).
    pub fn note_at(&mut self, stage: Stage, number: u32, time: u64) {
        self.counts[stage as usize] += 1;
        if let Some(f) = &mut self.file {
            let time = if time == 0 { now() } else { time as u128 };
            let _ = writeln!(f, "{} {number} {time}", stage as u32);
        }
    }
    pub fn remark(&mut self, text: &str) {
        if let Some(f) = &mut self.file {
            let _ = writeln!(f, "# {text}");
        }
    }
    pub fn count(&self, stage: Stage) -> u64 {
        self.counts[stage as usize]
    }
}

/// CLOCK_REALTIME: the same clock in every process.
fn now() -> u128 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_micros())
}
