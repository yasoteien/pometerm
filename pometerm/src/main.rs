// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! pometerm: a terminal for Japanese whose windows go on without a screen.
#![deny(unsafe_code)]

mod boxes;
mod client;
mod config;
mod font;
mod front;
mod gui;
mod image;
mod ime;
mod keyboard;
mod keylog;
mod lend;
mod paint;
#[cfg(test)]
mod pictures;
mod proto;
mod screen;
mod server;
mod shm;
mod sys;
mod text;
mod tty;
mod ui;
mod uim;
mod vpu;
mod wall;

use config::Config;
use proto::{Purpose, ToClient, ToServer};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::time::Duration;

type Result<T> = std::result::Result<T, String>;

fn main() {
    if std::env::args().nth(1).as_deref() == Some(ime::ARGUMENT) {
        std::process::exit(ime::serve());
    }
    if let Err(e) = run() {
        eprintln!("pometerm: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let (mut list, mut back, mut take, mut claude, mut stats) = (false, false, false, false, false);
    let mut name = None;
    let (mut text_only, mut size, mut look) = (false, None, config::Look::default());
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(text::bad_value(&a));
        match a.as_str() {
            "-S" => name = Some(value().map_err(|_| text::NAME_NEEDED)?),
            "--text" => text_only = true,
            "--font-size" => size = Some(value()?.parse().map_err(|_| text::bad_value(&a))?),
            "--wallpaper" => look.wallpaper = Some(config::wallpaper(&value()?)),
            "--brightness" => look.brightness = Some(config::brightness(&value()?).ok_or(text::bad_value(&a))?),
            "run" => {
                let program = args.next().ok_or(text::COMMAND_NEEDED)?;
                std::process::exit(lend::run(&program, &args.collect::<Vec<_>>())?);
            }
            "-ls" | "--list" => list = true,
            "-r" => back = true,
            "-d" => take = true,
            "--stats" => stats = true,
            "-h" | "--help" => {
                println!("{}", text::USAGE);
                return Ok(());
            }
            "--version" => {
                println!("pometerm {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-x" => return Err(text::NOT_SHARED.into()),
            "claude" if !back && !stats => claude = true,
            s if (back || stats) && name.is_none() && !s.starts_with('-') => name = Some(a),
            _ => return Err(text::unknown_argument(&a)),
        }
    }
    if let Some(n) = name.as_ref().filter(|n| !proto::valid_name(n)) {
        return Err(text::bad_name(n));
    }
    if take && !back {
        return Err(text::D_WITH_R.into());
    }
    let dir = proto::directory().map_err(|e| e.to_string())?;
    if list {
        return show_list(&dir);
    }
    if stats {
        let name = choose(&dir, name, true)?;
        return match ask(&dir.join(&name), Purpose::Stats, "", "")? {
            ToClient::Info(s) => {
                println!("{s}");
                Ok(())
            }
            _ => Err(text::NO_ANSWER.into()),
        };
    }

    let (mut config, notes) = Config::load();
    // What was asked for now is for all the windows.
    let wins = |l: &mut config::Look| {
        l.wallpaper = look.wallpaper.clone().or(l.wallpaper.take());
        l.brightness = look.brightness.or(l.brightness);
    };
    wins(&mut config.look);
    config.windows.iter_mut().for_each(|w| wins(&mut w.1));
    let inside = std::env::var("POMETERM").ok().filter(|s| !s.is_empty());
    let command = match (claude, config.claude_command.clone()) {
        (false, _) => None,
        (true, Some(c)) => Some(c),
        (true, None) => return Err(text::NO_CLAUDE.into()),
    };
    if let (Some(command), Some(session)) = (&command, &inside) {
        return ask(&dir.join(session), Purpose::Window, "claude", command).map(|_| ());
    }
    if inside.is_some() {
        return Err(text::INSIDE.into());
    }
    let back = if back { Some(choose(&dir, name.take(), take)?) } else { None };
    let terminal = sys::open_terminal().map_err(|_| text::NO_TERMINAL)?;
    let font_size = gui::first_size(&config, size);
    // Its own screen, or a terminal: anything over ssh is one, and so is a
    // window of X.
    let own = !text_only && sys::console(&terminal).is_some();
    let size = own.then_some(font_size).and_then(gui::expected_size).or_else(|| sys::size(&terminal)).ok_or(text::NO_TERMINAL)?;
    drop(terminal);
    let name = match back {
        Some(n) => n,
        None => start(&dir, name, size, command.map(|c| ("claude".into(), c)), &config)?,
    };
    attach(&dir.join(&name), &name, take, own.then_some(font_size), &config, notes)
}

/// The names of the sockets, whether alive or not.
fn sessions(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.filter_map(|e| e.file_name().into_string().ok()).filter(|n| proto::valid_name(n)).collect();
    names.sort();
    names
}

fn connect(path: &Path) -> io::Result<OwnedFd> {
    let s = sys::connect(path)?;
    // One that hangs must not take us along.
    sys::receive_timeout(&s, Duration::from_secs(5))?;
    Ok(s)
}

fn hello(sock: &OwnedFd, purpose: Purpose, take: bool, size: (usize, usize), name: &str, command: &str) -> Result<(ToClient, Option<OwnedFd>)> {
    let (cols, rows) = (size.0 as u32, size.1 as u32);
    let m = ToServer::Hello { version: proto::VERSION, purpose, take, cols, rows, name: name.into(), command: command.into() };
    let answer = proto::send(sock, &m.encode(), None).and_then(|()| proto::receive(sock));
    let (m, fd) = answer.map_err(text::silent)?.ok_or(text::CUT_OFF)?;
    match ToClient::decode(&m) {
        Some(ToClient::Refuse(s)) => Err(s),
        Some(m) => Ok((m, fd)),
        None => Err(text::OTHER_VERSION.into()),
    }
}

fn ask(path: &Path, purpose: Purpose, name: &str, command: &str) -> Result<ToClient> {
    let sock = connect(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(hello(&sock, purpose, false, (0, 0), name, command)?.0)
}

fn show_list(dir: &Path) -> Result<()> {
    let mut any = false;
    for name in sessions(dir) {
        let path = dir.join(&name);
        match connect(&path) {
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                let _lock = lock(dir)?;
                remove_dead(&path);
                continue;
            }
            Err(e) => println!("  {name}\t({e})"),
            Ok(sock) => match hello(&sock, Purpose::About, false, (0, 0), "", "") {
                Ok((ToClient::About { attached, windows }, _)) => {
                    println!("{}", text::listed(&name, windows, if attached { text::ATTACHED } else { text::DETACHED }));
                }
                Ok(_) => println!("  {name}"),
                Err(e) => println!("  {name}\t({e})"),
            },
        }
        any = true;
    }
    if !any {
        println!("{}", text::NO_SESSIONS);
    }
    Ok(())
}

/// The session to go to: the one named, or the only one there is.
fn choose(dir: &Path, name: Option<String>, attached_too: bool) -> Result<String> {
    if let Some(n) = name {
        return if dir.join(&n).exists() { Ok(n) } else { Err(text::no_session(&n)) };
    }
    let mut busy = 0;
    let mut names = sessions(dir);
    names.retain(|n| match ask(&dir.join(n), Purpose::About, "", "") {
        Ok(ToClient::About { attached: true, .. }) if !attached_too => {
            busy += 1;
            false
        }
        Ok(_) => true,
        // Another version tells so when it is asked for; a dead one is none.
        Err(_) => connect(&dir.join(n)).is_ok(),
    });
    match (names.pop(), names.is_empty()) {
        (Some(n), true) => Ok(n),
        (Some(n), false) => Err(text::several(&names.join("\n  "), &n)),
        (None, _) if busy > 0 => Err(text::NONE_DETACHED.into()),
        (None, _) => Err(text::NO_SESSIONS.into()),
    }
}

/// Held while sockets are made or removed.
fn lock(dir: &Path) -> Result<File> {
    let f = File::options().create(true).truncate(false).write(true).open(dir.join(".lock"));
    f.and_then(|f| f.lock().map(|()| f)).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Removes a socket that nobody listens to.
fn remove_dead(path: &Path) {
    if sys::connect(path).is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused) {
        let _ = std::fs::remove_file(path);
    }
}

fn start(dir: &Path, name: Option<String>, size: (usize, usize), command: Option<(String, String)>, config: &Config) -> Result<String> {
    let _lock = lock(dir)?;
    let free = |n: &str| {
        remove_dead(&dir.join(n));
        !dir.join(n).exists()
    };
    let name = match name {
        Some(n) if free(&n) => n,
        Some(n) => return Err(text::exists(&n)),
        None => {
            let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
            let host = Some(host.trim()).filter(|h| proto::valid_name(h) && h.len() < 50).unwrap_or("main");
            let names = std::iter::once(host.to_string()).chain((2..1000).map(|i| format!("{host}-{i}")));
            names.into_iter().find(|n| free(n)).ok_or(text::TOO_MANY_SESSIONS)?
        }
    };
    let listener = sys::listen(&dir.join(&name)).map_err(|e| format!("{}: {e}", dir.join(&name).display()))?;
    match sys::daemonize(listener).map_err(text::not_started)? {
        None => Ok(name),
        // The new process: exit() so that nothing here is dropped.
        Some(l) => std::process::exit(server::run(name, dir.into(), l, (size.0, size.1.saturating_sub(1)), command, config.fullscreen_apps.clone())),
    }
}

/// own: the size of the font for the screen of the Pomera itself.
fn attach(path: &Path, name: &str, take: bool, own: Option<usize>, config: &Config, mut notes: Vec<String>) -> Result<()> {
    let sock = connect(path).map_err(|e| text::not_connected(name, e))?;
    let wanted = own.is_some();
    let own = own.and_then(|size| gui::Gui::open(config, size).map_err(|e| notes.insert(0, text::text_instead(&e))).ok());
    let no_screen = wanted && own.is_none();
    let front: Box<dyn front::Front> = match own {
        Some(g) => Box::new(g),
        None => Box::new(tty::Tty::new(config.prefix).map_err(|e| e.to_string())?),
    };
    let size = front.size();
    let (m, fd) = hello(&sock, Purpose::Attach, take, (size.0, size.1.saturating_sub(1)), "", "")?;
    let (ToClient::Welcome { name }, Some(fd)) = (m, fd) else {
        return Err(text::STRANGE_ANSWER.into());
    };
    let error = |e: io::Error| e.to_string();
    let frames = shm::FrameReader::new(&fd).map_err(error)?;
    sys::set_nonblocking(&sock, true).map_err(error)?;
    let mut ui = ui::Ui::new(name, front.prefix());
    if let Some(n) = notes.first() {
        ui.say(n);
    }
    let (session, console) = (ui.session.clone(), front.prefix().is_none());
    let last = client::Client::new(front, sock, frames, ui).run();
    if no_screen {
        // Also where there are no Japanese characters.
        eprintln!("[pometerm: text mode, no access to the screen or the keyboard (groups: video, input)]");
    }
    if console {
        // The console has no Japanese characters: only what to type.
        if last == text::detached(&session) {
            println!("[pometerm -r {session}]");
        }
    } else if !last.is_empty() {
        println!("[{last}]");
    }
    Ok(())
}
