// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Wallpapers: which one a window has, where it is, and reading it, in a
//! thread of its own. The ones that windows need stay in memory, as large as
//! the screen, so that another window can show its own at once.

use crate::config::{directory, Config, Look, Wallpaper};
use crate::image;
use crate::screen::{Image, Picture};
use crate::sys;
use crate::vpu;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Name, picture, and the brightness that suits it.
const OURS: [(&str, &[u8], u8); 6] = [
    ("study", include_bytes!("../../wallpapers/study.jpg"), 65),
    ("fantasy", include_bytes!("../../wallpapers/fantasy.jpg"), 30),
    ("japan", include_bytes!("../../wallpapers/japan.jpg"), 65),
    ("castle", include_bytes!("../../wallpapers/castle.jpg"), 50),
    ("forest", include_bytes!("../../wallpapers/forest.jpg"), 55),
    ("sky", include_bytes!("../../wallpapers/sky.jpg"), 35),
];
/// For a picture that cannot be read.
const INSTEAD: &str = OURS[0].0;
const OTHER_BRIGHTNESS: u8 = 30;
/// Pictures that are kept; others are read again when they are needed.
const KEEP: usize = 8;
/// Contiguous memory for pictures of the chip's decoder, in all and for one
/// (1920 x 1080). It is scarce, and larger ones would keep the bus busy for
/// as long as they are shown.
const FRAMES: usize = 10 << 20;
const FRAME: usize = 1920 * 1088 * 2;
/// A file larger than this is no picture for a wall.
const MOST: u64 = 64 * 1024 * 1024;

/// What the configuration says for a window. picture: a name or a path.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Scene {
    pub picture: Option<String>,
    /// None: the one that suits the picture.
    pub brightness: Option<u8>,
}

/// For the window with this number and name.
pub fn scene(config: &Config, number: u32, name: &str) -> Scene {
    let own = config.windows.iter().filter(|w| w.0 == name).fold(Look::default(), |a, w| Look {
        wallpaper: w.1.wallpaper.clone().or(a.wallpaper),
        brightness: w.1.brightness.or(a.brightness),
    });
    let picture = match own.wallpaper.or(config.look.wallpaper.clone()) {
        None | Some(Wallpaper::None) => None,
        Some(Wallpaper::Picture(p)) => Some(p),
        Some(Wallpaper::Rotate) => config.rotate.get((number.max(1) as usize - 1) % config.rotate.len().max(1)).cloned(),
    };
    Scene { picture, brightness: own.brightness.or(config.look.brightness) }
}

/// How much the display can enlarge a picture.
const LARGER: usize = 8;

enum Source {
    Ours(&'static [u8]),
    File(PathBuf),
}

/// Where a picture is, and the brightness that suits it. A file of the user
/// comes before one of ours with the same name.
fn find(name: &str) -> (Source, u8) {
    let file = |p: PathBuf| (Source::File(p), OTHER_BRIGHTNESS);
    if let Some(rest) = name.strip_prefix("~/") {
        return file(PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rest));
    }
    if name.contains('/') {
        return file(name.into());
    }
    let own = directory("XDG_CONFIG_HOME", ".config").join("pometerm/wallpapers");
    let endings = ["", ".jpg", ".jpeg", ".png", ".JPG", ".JPEG", ".PNG"];
    if let Some(p) = endings.iter().map(|e| own.join(format!("{name}{e}"))).find(|p| p.is_file()) {
        return file(p);
    }
    match OURS.iter().find(|o| o.0 == name) {
        Some(o) => (Source::Ours(o.1), o.2),
        None => file(own.join(name)),
    }
}

/// Reads a picture. most: bytes that the chip's decoder may use. The second
/// one: the brightness that suits it.
pub fn read(name: &str, width: usize, height: usize, most: usize) -> (Result<Image, String>, u8) {
    let (source, brightness) = find(name);
    let decode = |data: &[u8]| {
        let frame = if most > 0 && image::orientation(data) == 1 { vpu::decode(data, most) } else { None };
        // The display enlarges up to eight times.
        let frame = frame.filter(|f| {
            let [_, _, w, h] = f.middle(width, height);
            w * LARGER >= width && h * LARGER >= height
        });
        match frame {
            Some(f) => Ok(Image::Frame(f)),
            None => image::read(data, width, height).map(Image::Pixels),
        }
    };
    let picture = match source {
        Source::Ours(data) => decode(data),
        Source::File(path) => file(&path).and_then(|data| decode(&data)),
    };
    (picture, brightness)
}

fn file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let error = |e: std::io::Error| e.to_string();
    // Not a pipe or a device, which might never end.
    let m = std::fs::metadata(path).map_err(error)?;
    if !m.is_file() {
        return Err("not a file".into());
    }
    if m.len() > MOST {
        return Err(format!("{} MB", m.len() >> 20));
    }
    std::fs::read(path).map_err(error)
}

struct Read {
    name: String,
    picture: Result<Picture, String>,
    brightness: u8,
}

enum Have {
    /// The thread is at it.
    Asked,
    Picture(Picture, u8),
    /// The picture that is shown instead is under its own name.
    Failed,
}

/// The pictures that were read, and the thread that reads them.
pub struct Pictures {
    have: HashMap<String, Have>,
    /// With the bytes for the chip's decoder.
    ask: Sender<(String, usize)>,
    told: Receiver<Read>,
    ready: Arc<OwnedFd>,
    frames: bool,
    /// The one that is shown.
    last: String,
}

impl Pictures {
    /// frames: the display can show what the chip's decoder makes.
    pub fn new(width: usize, height: usize, frames: bool) -> std::io::Result<Pictures> {
        let (ask, asked) = channel::<(String, usize)>();
        let (tell, told) = channel();
        let ready = Arc::new(sys::event_fd()?);
        let raise = ready.clone();
        std::thread::Builder::new().name("wallpaper".into()).spawn(move || {
            while let Ok((name, most)) = asked.recv() {
                let (picture, brightness) = read(&name, width, height, most);
                if tell.send(Read { name, picture: picture.map(Arc::new), brightness }).is_err() {
                    return;
                }
                sys::raise(&raise);
            }
        })?;
        Ok(Pictures { have: HashMap::new(), ask, told, ready, frames, last: String::new() })
    }

    pub fn fd(&self) -> &OwnedFd {
        &self.ready
    }

    /// A picture with its name and the brightness that suits it, or None: it
    /// is not there yet. One that cannot be read has another in its place.
    pub fn get(&mut self, name: &str) -> Option<(String, Picture, u8)> {
        match self.have.get(name) {
            Some(Have::Picture(p, brightness)) => return Some((name.into(), p.clone(), *brightness)),
            Some(Have::Asked) => return None,
            Some(Have::Failed) => return if name == INSTEAD { None } else { self.get(INSTEAD) },
            None => {}
        }
        if self.have.len() >= KEEP {
            let last = &self.last;
            self.have.retain(|name, h| name == last || !matches!(h, Have::Picture(..)));
        }
        // Each one that is on its way may take as much as it is allowed.
        let used: usize = self.have.values().map(|h| match h {
            Have::Picture(p, _) => if let Image::Frame(f) = &**p { f.bytes() } else { 0 },
            Have::Asked => FRAME,
            Have::Failed => 0,
        }).sum();
        let most = if self.frames && used + FRAME <= FRAMES + FRAME / 2 { FRAME } else { 0 };
        self.have.insert(name.into(), Have::Asked);
        let _ = self.ask.send((name.into(), most));
        None
    }

    /// Gives the contiguous memory back; the pictures are read again.
    pub fn forget_frames(&mut self) {
        self.have.retain(|_, h| !matches!(h, Have::Picture(p, _) if matches!(**p, Image::Frame(_))));
    }

    /// This one is shown from now on.
    pub fn shown(&mut self, name: &str) {
        self.last = name.into();
    }

    /// Takes what was read; returns what went wrong. None: nothing came.
    pub fn take(&mut self) -> Option<Vec<(String, String)>> {
        sys::lower(&self.ready);
        let mut result = None;
        while let Ok(r) = self.told.try_recv() {
            let wrong = result.get_or_insert_with(Vec::new);
            let have = match r.picture {
                Ok(p) => Have::Picture(p, r.brightness),
                Err(e) => {
                    wrong.push((r.name.clone(), e));
                    Have::Failed
                }
            };
            self.have.insert(r.name, have);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// More pictures than are kept: the one that is shown stays.
    #[test]
    fn the_shown_one_stays() {
        let mut p = Pictures::new(4, 2, false).unwrap();
        let wait = |p: &mut Pictures, name: &str| {
            while p.get(name).is_none() {
                let _ = p.take();
                std::thread::yield_now();
            }
        };
        wait(&mut p, "study");
        p.shown("study");
        for i in 0..3 * KEEP {
            wait(&mut p, OURS[i % 5 + 1].0);
            p.get(&format!("/nowhere/{i}"));
            assert!(matches!(p.have.get("study"), Some(Have::Picture(..))), "{i}");
        }
    }

    #[test]
    fn scenes() {
        let mut c = Config::default();
        assert_eq!(scene(&c, 1, "bash"), Scene { picture: Some("study".into()), brightness: None });
        c.look = Look { wallpaper: Some(Wallpaper::Rotate), brightness: None };
        c.windows = vec![
            ("claude".into(), Look { wallpaper: Some(Wallpaper::Picture("/x.png".into())), brightness: None }),
            ("claude".into(), Look { wallpaper: None, brightness: Some(24) }),
            ("less".into(), Look { wallpaper: Some(Wallpaper::None), brightness: None }),
        ];
        let name = |n| scene(&c, n, "bash").picture.unwrap();
        assert_eq!([1, 2, 6, 7].map(name), ["study", "fantasy", "sky", "study"]);
        assert_eq!(scene(&c, 2, "claude"), Scene { picture: Some("/x.png".into()), brightness: Some(24) });
        assert_eq!(scene(&c, 2, "less").picture, None);
    }

    #[test]
    fn ours_and_places() {
        for o in OURS {
            let (p, brightness) = read(o.0, 1024, 600, 0);
            assert!(matches!(p, Ok(Image::Pixels(p)) if p.len() == 1024 * 600));
            assert_eq!(brightness, o.2);
        }
        for bad in ["/nowhere", "/dev", "/dev/zero", "/etc/passwd", "nothing of ours", "~/no such file"] {
            let (p, brightness) = read(bad, 2, 1, 0);
            assert_eq!((p.is_err(), brightness), (true, OTHER_BRIGHTNESS), "{bad}");
        }
    }
}
