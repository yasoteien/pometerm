// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Programs that draw on the whole screen of the Pomera by themselves need
//! the display and the keyboard, which the UI has. "pometerm run <program>"
//! borrows them; scripts with the names of such programs, first in the PATH
//! of the windows, call it, so that nobody has to know.

use crate::proto::{self, Purpose, ToClient};
use crate::sys;
use crate::text;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Set for a program that has the screen, and for what it starts.
const LENT: &str = "POMETERM_LENT";

fn scripts() -> io::Result<PathBuf> {
    Ok(proto::directory()?.join(".bin"))
}

/// The program that a name means, without looking at our scripts.
fn find(name: &OsStr) -> Option<PathBuf> {
    let runs = |p: &Path| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.as_encoded_bytes().contains(&b'/') {
        return Some(PathBuf::from(name)).filter(|p| runs(p));
    }
    let ours = scripts().ok();
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).filter(|d| Some(d) != ours.as_ref()).map(|d| d.join(name)).find(|p| runs(p))
}

/// Writes the scripts for the programs that are installed; returns a PATH
/// that begins with them.
pub fn path_with_scripts(apps: &[String]) -> io::Result<OsString> {
    let dir = scripts()?;
    proto::make_directory(&dir)?;
    let us = std::env::current_exe()?.to_string_lossy().into_owned();
    // An update has replaced the file of this process: the new one is there.
    let quoted = us.strip_suffix(" (deleted)").unwrap_or(&us).replace('\'', "'\\''");
    for name in apps.iter().filter(|n| proto::valid_name(n)) {
        let (to, new) = (dir.join(name), dir.join(format!(".{name}")));
        if find(OsStr::new(name)).is_none() {
            let _ = fs::remove_file(to);
            continue;
        }
        let script = format!("#!/bin/sh\nexec '{quoted}' run {name} \"$@\"\n");
        if fs::read(&to).is_ok_and(|have| have == script.as_bytes()) {
            continue;
        }
        fs::write(&new, script)?;
        fs::set_permissions(&new, fs::Permissions::from_mode(0o700))?;
        fs::rename(&new, &to)?;
    }
    let old = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    let rest = std::env::split_paths(&old).filter(|d| *d != dir).collect::<Vec<_>>();
    std::env::join_paths(std::iter::once(dir).chain(rest)).map_err(io::Error::other)
}

/// Runs the program with the screen lent to it; returns its status.
pub fn run(name: &str, args: &[String]) -> Result<i32, String> {
    let Some(program) = find(OsStr::new(name)) else {
        eprintln!("pometerm: {}", text::no_command(name));
        return Ok(127);
    };
    let mut command = Command::new(program);
    command.args(args);
    let session = std::env::var("POMETERM").ok().filter(|s| proto::valid_name(s) && std::env::var_os(LENT).is_none());
    let sock = session.and_then(|s| crate::connect(&proto::directory().ok()?.join(s)).ok());
    let lent = match &sock {
        None => false,
        Some(sock) => match crate::hello(sock, Purpose::Lend, false, (0, 0), "", "")? {
            (ToClient::Lend, _) => true,
            // Nobody has a screen of the Pomera now.
            _ => false,
        },
    };
    if !lent {
        return Err(command.exec().to_string());
    }
    // This process waits, and does not become the program: what that one
    // leaves behind in the background would keep the socket.
    command.env(LENT, "1");
    sys::die_with_parent(&mut command);
    let terminal = sys::State::now();
    let status = command.status().map_err(|e| e.to_string())?;
    // One that was killed leaves the terminal as it had it, and the shell
    // might take that for the end of its input.
    if let Some(t) = terminal.filter(|_| status.signal().is_some()) {
        t.put_back();
    }
    Ok(status.code().unwrap_or(128 + status.signal().unwrap_or(0)))
}
