// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! ~/.config/pometerm/config: "key = value" lines, "#" for remarks, and
//! "[window name]" before the ones for the windows with that name. A line
//! that is wrong is told and left out.

use crate::font;
use crate::text;
use std::path::PathBuf;
use term::Key;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Wallpaper {
    None,
    /// Another one for each window.
    Rotate,
    /// A name of ours, or a path.
    Picture(String),
}

/// What can be said for all the windows, and for the ones with a name.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Look {
    pub wallpaper: Option<Wallpaper>,
    pub brightness: Option<u8>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Config {
    /// The control character that begins a command on a terminal. A front
    /// with a key of its own for this does not use it.
    pub prefix: u8,
    pub claude_command: Option<String>,
    pub font_size: Option<usize>,
    pub look: Look,
    pub windows: Vec<(String, Look)>,
    pub rotate: Vec<String>,
    /// The ground of a program that fills its window lets the wallpaper
    /// through, too.
    pub tint: bool,
    /// One more key for the input method, as a control character.
    pub ime_key: Option<u8>,
    /// Programs that take the whole screen of the Pomera.
    pub fullscreen_apps: Vec<String>,
}

impl Default for Config {
    fn default() -> Config {
        let list = |s: &str| s.split(' ').map(String::from).collect();
        Config {
            prefix: 1, // Ctrl+a
            claude_command: None,
            font_size: None,
            look: Look { wallpaper: Some(Wallpaper::Picture("study".into())), brightness: None },
            windows: Vec::new(),
            rotate: list("study fantasy japan castle forest sky"),
            tint: true,
            ime_key: None,
            fullscreen_apps: list("fdtp pomera rmp-jukebox tenmaho tenmaho2 tenmaho3 tenmaho4 tenmaho5 tenmaho6 x68 pomera-torne"),
        }
    }
}

/// A directory of the user: the one of the variable, or one in the home.
pub fn directory(variable: &str, home: &str) -> PathBuf {
    match std::env::var_os(variable).filter(|d| !d.is_empty()) {
        Some(d) => d.into(),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(home),
    }
}

impl Config {
    /// What the file says, and what is wrong in it.
    pub fn load() -> (Config, Vec<String>) {
        let path = directory("XDG_CONFIG_HOME", ".config").join("pometerm/config");
        let (config, wrong) = match std::fs::read(&path) {
            Ok(text) => Config::parse(&String::from_utf8_lossy(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), Vec::new()),
            Err(e) => (Config::default(), vec![e.to_string()]),
        };
        (config, wrong.iter().map(|w| text::config_note(path.display(), w)).collect())
    }

    fn parse(file: &str) -> (Config, Vec<String>) {
        let mut c = Config::default();
        let mut wrong = Vec::new();
        let mut window = None;
        for (i, line) in file.lines().enumerate() {
            let (n, line) = (i + 1, line.trim());
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                // Sections of another kind are for another version.
                let name = name.trim().strip_prefix("window ").map(|n| n.trim().to_string());
                c.windows.push((name.unwrap_or_default(), Look::default()));
                window = Some(c.windows.len() - 1);
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                wrong.push(text::bad_line(n));
                continue;
            };
            let (key, v) = (key.trim(), value.trim());
            let look = match window {
                Some(w) => &mut c.windows[w].1,
                None => &mut c.look,
            };
            let mut bad = |ok: bool| {
                if !ok {
                    wrong.push(text::bad_setting(n, key));
                }
            };
            match key {
                "wallpaper" => look.wallpaper = Some(wallpaper(v)),
                "wallpaper_brightness" => {
                    let percent = brightness(v);
                    bad(percent.is_some());
                    look.brightness = percent.or(look.brightness);
                }
                _ if window.is_some() => {}
                "prefix" => match control(v) {
                    Some(p) if p != 0 => c.prefix = p,
                    _ => wrong.push(text::bad_prefix(n)),
                },
                "claude_command" => c.claude_command = (!v.is_empty()).then(|| v.into()),
                "font_size" => {
                    let size = v.parse().ok();
                    let near = size.map(near_size);
                    bad(near.is_some() && near == size);
                    c.font_size = near.or(c.font_size);
                }
                "rotate" => {
                    let names = list(v);
                    bad(!names.is_empty());
                    if !names.is_empty() {
                        c.rotate = names;
                    }
                }
                "tint" => {
                    bad(matches!(v, "on" | "off"));
                    c.tint = v != "off";
                }
                "ime_key" => {
                    c.ime_key = control(v);
                    bad(c.ime_key.is_some() || v.is_empty());
                }
                "fullscreen_apps" => {
                    c.fullscreen_apps = list(v);
                    let ok = |n: &String| !n.contains('/') && !n.starts_with(['.', '-']);
                    bad(c.fullscreen_apps.iter().all(ok));
                    c.fullscreen_apps.retain(ok);
                }
                _ => {} // for another version
            }
        }
        (c, wrong)
    }
}

fn list(v: &str) -> Vec<String> {
    v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

pub fn wallpaper(v: &str) -> Wallpaper {
    match v {
        "" | "none" => Wallpaper::None,
        "rotate" => Wallpaper::Rotate,
        _ => Wallpaper::Picture(v.into()),
    }
}

pub fn brightness(v: &str) -> Option<u8> {
    v.trim_end_matches('%').trim().parse().ok().filter(|p| *p <= 100)
}

/// The size there is that is nearest.
pub fn near_size(size: usize) -> usize {
    font::SIZES.into_iter().min_by_key(|s| s.abs_diff(size)).unwrap_or(size)
}

/// "ctrl-x". Not the ones that are keys of their own (Tab, Enter, Esc).
fn control(s: &str) -> Option<u8> {
    let rest = s.to_ascii_lowercase();
    let rest = rest.strip_prefix("ctrl-").or(rest.strip_prefix("ctrl+"))?;
    let mut rest = if rest == "space" { " " } else { rest }.chars();
    let (c, None) = (rest.next()?, rest.next()) else { return None };
    Key::new(c as u32, term::keys::CTRL).control().filter(|b| ![9, 13, 27, 127].contains(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        let (c, wrong) = Config::parse(
            "# x\n\n prefix = ctrl-b\nclaude_command = ssh -t host 'a = b'\nwallpaper = rotate\nrotate = sky, study\nfont_size=24\n\
             ime_key = ctrl-space\ntint = off\nfullscreen_apps = fdtp, x68\nunknown = 1\n\
             [window claude]\nwallpaper_brightness = 24%\nprefix = z\n[window emacs]\nwallpaper = none\n[other]\nwallpaper = x\n",
        );
        assert_eq!(wrong, Vec::<String>::new());
        assert_eq!((c.prefix, c.claude_command.as_deref()), (2, Some("ssh -t host 'a = b'")));
        assert_eq!((c.look.wallpaper, c.font_size, c.ime_key), (Some(Wallpaper::Rotate), Some(24), Some(0)));
        assert!(!c.tint);
        assert_eq!((c.rotate, c.fullscreen_apps), (list("sky,study"), list("fdtp,x68")));
        assert_eq!(c.windows[0], ("claude".into(), Look { wallpaper: None, brightness: Some(24) }));
        assert_eq!(c.windows[1], ("emacs".into(), Look { wallpaper: Some(Wallpaper::None), brightness: None }));
        assert_eq!(Config::parse(""), (Config::default(), Vec::new()));
        assert_eq!([control("ctrl-^"), control("Ctrl+]")], [Some(0x1e), Some(0x1d)]);
    }

    /// Whatever is wrong is told once, and the rest still counts.
    #[test]
    fn mistakes() {
        for bad in ["x", "ctrl-", "ctrl-ab", "ctrl-i", "ctrl-[", "ctrl-space"].map(|v| format!("prefix = {v}")).iter().map(|s| &s[..]).chain([
            "what", "font_size = big", "font_size = 40", "font_size = 0", "font_size = -1", "font_size = 99999999999999999999999", "rotate = ,",
            "wallpaper_brightness = 101", "wallpaper_brightness = -5", "ime_key = f1", "tint = 1", "fullscreen_apps = ../x", "\u{0}\u{fffd}",
        ]) {
            let (c, wrong) = Config::parse(&format!("{bad}\nclaude_command = x\n"));
            assert_eq!((wrong.len(), c.claude_command.as_deref()), (1, Some("x")), "{bad}: {wrong:?}");
            assert_eq!((c.prefix, c.look.brightness, c.rotate.len()), (1, None, 6), "{bad}");
        }
        assert_eq!([0, 17, 19, 23, 40].map(near_size), [16, 16, 18, 22, 24]);
        assert_eq!(Config::parse("font_size = 40").0.font_size, Some(24));
    }
}
