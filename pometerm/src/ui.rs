// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The line of tabs, the commands and the older lines: what is drawn around
//! a window, and which keys are for it.

use crate::boxes::{ARROW, DOT, NOTCH};
use crate::front::{Adjust, Cursor, Taker, View, SOLID};
use crate::proto::{Command, Flow, WindowInfo};
use crate::shm::{Frame, HistoryReader};
use crate::text::{self, Label};
use std::time::{Duration, Instant};
use term::keys::{self, CTRL};
use term::*;

const FG: u32 = COLOR_RGB | 0xececf2;
const GRAY: u32 = COLOR_RGB | 0x9696a8;
const DARK: u32 = COLOR_RGB | 0x101408;
const LIME: u32 = COLOR_RGB | 0xb2e85c;
const YELLOW: u32 = COLOR_RGB | 0xf6d46e;
const BAR: u32 = COLOR_RGB | 0x100e1a;
const TAB: u32 = COLOR_RGB | 0x4a485c;
const BLUE: u32 = COLOR_RGB | 0x7ebeff;

const fn style(fg: u32, bg: u32, attr: u16) -> Cell {
    Cell { ch: 0, fg, bg, attr: attr | SOLID, width: 1 }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    New,
    /// The window with the number that the key stands for.
    Goto,
    Next,
    Previous,
    Last,
    /// The windows to choose from.
    List,
    /// The windows in one line.
    Names,
    Rename,
    Close,
    Detach,
    History,
    Paste,
    Adjust(Adjust),
    Redraw,
    /// The prefix itself, for the program.
    Literal,
    Help,
}

enum On {
    Char(char),
    Ctrl(char),
    Code(u32),
    /// 1 to 9 and 0.
    Digit,
    /// F1 to F10.
    Function,
    /// The letter of the prefix.
    Prefix,
}

/// The keys of an action, and how they are shown.
struct Keys(&'static str, &'static [On]);

struct Binding {
    action: Action,
    /// Behind a prefix: as in GNU screen, whose users have them in their
    /// fingers.
    screen: Keys,
    /// With a key of its own for commands.
    menu: Keys,
    label: Label,
    /// Which ones stay in the line at the bottom when there is no room for
    /// all: the lower ones. 0 is never there.
    rank: u8,
}

const NONE: Keys = Keys("", &[]);

const fn both(action: Action, screen: Keys, menu: Keys, label: Label, rank: u8) -> Binding {
    Binding { action, screen, menu, label, rank }
}
const fn menu(action: Action, menu: Keys, label: Label, rank: u8) -> Binding {
    Binding { action, screen: NONE, menu, label, rank }
}

/// All the actions, and the two ways to call them.
#[rustfmt::skip]
const BINDINGS: &[Binding] = &[
    both(Action::Literal, Keys("a", &[On::Prefix]), NONE, text::LITERAL, 0),
    both(Action::New, Keys("c ^c", &[On::Char('c'), On::Ctrl('c')]), Keys("c", &[On::Char('c')]), text::NEW, 2),
    both(Action::Goto, Keys("1-9 0", &[On::Digit, On::Function]), Keys("1-9 0", &[On::Digit]), text::GOTO, 3),
    menu(Action::Goto, Keys("F1-F10", &[On::Function]), text::GOTO_F, 3),
    both(Action::Next, Keys("n ^n Space", &[On::Char('n'), On::Ctrl('n'), On::Char(' ')]),
        Keys("→ n", &[On::Char('n'), On::Code(keys::RIGHT)]), text::NEXT, 0),
    both(Action::Previous, Keys("p ^p BS", &[On::Char('p'), On::Ctrl('p'), On::Code(keys::BACKSPACE), On::Ctrl('h')]),
        Keys("← p", &[On::Char('p'), On::Code(keys::LEFT)]), text::PREVIOUS, 0),
    // Behind a prefix: the prefix again (see Ui::menu).
    both(Action::Last, Keys("^a", &[]), Keys("Tab", &[On::Code(keys::TAB)]), text::LAST, 0),
    both(Action::List, Keys("\"", &[On::Char('"')]), Keys("\"", &[On::Char('"')]), text::LIST, 0),
    both(Action::Names, Keys("w ^w", &[On::Char('w'), On::Ctrl('w')]), Keys("w", &[On::Char('w')]), text::NAMES, 0),
    both(Action::Detach, Keys("d ^d", &[On::Char('d'), On::Ctrl('d')]), Keys("d", &[On::Char('d')]), text::DETACH, 4),
    both(Action::History, Keys("[ Esc", &[On::Char('['), On::Ctrl('['), On::Code(keys::ESC)]), Keys("[", &[On::Char('[')]), text::HISTORY, 5),
    both(Action::Paste, Keys("]", &[On::Char(']')]), Keys("]", &[On::Char(']')]), text::PASTE, 11),
    menu(Action::Adjust(Adjust::Wallpaper), Keys("b", &[On::Char('b')]), text::WALLPAPER, 6),
    menu(Action::Adjust(Adjust::Brighter), Keys("+-", &[On::Char('+')]), text::BRIGHTNESS, 8),
    menu(Action::Adjust(Adjust::Darker), Keys("", &[On::Char('-')]), text::BRIGHTNESS, 0),
    menu(Action::Adjust(Adjust::Bigger), Keys("↑↓", &[On::Code(keys::UP)]), text::SIZE, 7),
    menu(Action::Adjust(Adjust::Smaller), Keys("", &[On::Code(keys::DOWN)]), text::SIZE, 0),
    both(Action::Rename, Keys("A", &[On::Char('A')]), Keys("A", &[On::Char('A')]), text::RENAME, 9),
    both(Action::Close, Keys("k ^k", &[On::Char('k'), On::Ctrl('k')]), Keys("k", &[On::Char('k')]), text::CLOSE, 10),
    both(Action::Redraw, Keys("l ^l", &[On::Char('l'), On::Ctrl('l')]), NONE, text::REDRAW, 0),
    both(Action::Help, Keys("?", &[On::Char('?')]), Keys("?", &[On::Char('?')]), text::HELP, 1),
];

/// The number of an F key, from 1 to 10.
fn function(k: &Key) -> Option<u32> {
    (keys::F1..keys::F1 + 10).contains(&k.code).then(|| k.code - keys::F1 + 1)
}

/// The window number that a digit means.
fn digit(k: &Key) -> Option<u32> {
    plain(k).and_then(|c| c.to_digit(10)).map(|n| if n == 0 { 10 } else { n })
}

/// The window number that a key means.
fn number(k: &Key) -> Option<u32> {
    function(k).or_else(|| digit(k))
}

/// The character that the key types.
fn plain(k: &Key) -> Option<char> {
    k.character().filter(|_| k.mods & (CTRL | keys::ALT) == 0)
}

/// The key that is typed with Ctrl for this control character.
fn letter(control: u8) -> char {
    ((control ^ 0x40) as char).to_ascii_lowercase()
}

/// What the UI wants to be done.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The key belongs to the program.
    Pass(Key),
    Command(Command),
    Copy(Vec<u8>),
    Detach,
    Redraw,
    Adjust(Adjust),
    /// The key was for the UI.
    Nothing,
}

enum Mode {
    Normal,
    /// The key for commands was pressed.
    Menu,
    Help,
    List(usize),
    Rename(u32, String),
    Close(u32),
    History(Box<Older>),
}

/// The older lines, with the screen as it was when they were opened.
struct Older {
    screen: Frame,
    top: u32,
    x: usize,
    line: u32,
    mark: Option<(u32, usize)>,
}

pub struct Ui {
    pub session: String,
    /// None: the front has a key of its own for commands.
    prefix: Option<u8>,
    pub windows: Vec<WindowInfo>,
    pub current: u32,
    pub flow: Flow,
    pub history: Option<(u32, HistoryReader)>,
    mode: Mode,
    /// Keys that the UI took and that are still down.
    down: Vec<u32>,
    note: Option<(String, Instant)>,
    clock: (u32, u32),
    battery: Option<String>,
    minute: Option<Instant>,
}

impl Ui {
    pub fn new(session: String, prefix: Option<u8>) -> Ui {
        Ui {
            session,
            prefix,
            windows: Vec::new(),
            current: 0,
            flow: Flow::Free,
            history: None,
            mode: Mode::Normal,
            down: Vec::new(),
            note: None,
            clock: (0, 0),
            battery: None,
            minute: None,
        }
    }

    /// The next key is a command, or an answer to a question.
    pub fn busy(&self) -> bool {
        !matches!(self.mode, Mode::Normal)
    }

    #[cfg(test)]
    pub fn show_time_for_test(&mut self, clock: (u32, u32), battery: &str) {
        (self.clock, self.battery) = (clock, Some(battery.into()));
    }

    pub fn taker(&self) -> Taker {
        match self.mode {
            Mode::Normal => Taker::Program,
            Mode::Rename(..) => Taker::Text,
            _ => Taker::Command,
        }
    }

    pub fn say(&mut self, text: &str) {
        self.note = Some((text.into(), Instant::now() + Duration::from_secs(3)));
    }

    /// Looks at the clock. True when something has to be drawn again.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = self.note.take_if(|n| n.1 <= now).is_some();
        if self.minute.is_none_or(|t| t <= now) {
            let (h, m, rest) = crate::sys::clock();
            self.minute = Some(now + Duration::from_secs(rest as u64));
            changed |= self.clock != (h, m);
            self.clock = (h, m);
            self.battery = battery();
        }
        changed
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.minute.into_iter().chain(self.note.as_ref().map(|n| n.1)).min()
    }

    fn window(&self) -> Option<&WindowInfo> {
        self.windows.iter().find(|w| w.id == self.current)
    }

    /// The key for commands was pressed and let go.
    pub fn menu(&mut self) -> Outcome {
        if !matches!(self.mode, Mode::Menu) {
            self.mode = Mode::Menu;
            return Outcome::Nothing;
        }
        self.mode = Mode::Normal;
        match self.prefix {
            Some(_) => Outcome::Command(Command::Last),
            None => Outcome::Nothing,
        }
    }

    fn keys<'a>(&self, b: &'a Binding) -> &'a Keys {
        if self.prefix.is_some() {
            &b.screen
        } else {
            &b.menu
        }
    }

    fn action(&self, k: &Key) -> Option<Action> {
        let hit = |on: &On| match on {
            On::Char(c) => plain(k) == Some(*c),
            On::Ctrl(c) => k.control() == Some(*c as u8 & 0x1f),
            On::Code(code) => k.code == *code,
            On::Digit => digit(k).is_some(),
            On::Function => function(k).is_some(),
            On::Prefix => self.prefix.is_some_and(|p| plain(k) == Some(letter(p))),
        };
        BINDINGS.iter().find(|b| self.keys(b).1.iter().any(hit)).map(|b| b.action)
    }

    fn name_of_menu(&self) -> String {
        self.prefix.map_or("menu".into(), |p| format!("Ctrl+{}", letter(p)))
    }

    /// A key pressed while the key for commands was held.
    pub fn with_menu(&mut self, k: Key, frame: &Frame) -> Outcome {
        // Held down, it goes on only where that makes sense.
        if k.kind != Kind::Press && !matches!(self.action(&k), Some(Action::Adjust(a)) if a != Adjust::Wallpaper) {
            return Outcome::Nothing;
        }
        self.mode = Mode::Normal;
        self.command(&k, frame)
    }

    /// The older lines do not fit a new size or another window.
    pub fn leave_history(&mut self) {
        if matches!(self.mode, Mode::History(_)) {
            self.mode = Mode::Normal;
        }
    }

    pub fn key(&mut self, k: Key, frame: &Frame) -> Outcome {
        if k.kind == Kind::Release {
            // The program did not see it go down.
            if let Some(i) = self.down.iter().position(|c| *c == k.code) {
                self.down.swap_remove(i);
                return Outcome::Nothing;
            }
        }
        // Still the key of the last command.
        let held = k.kind == Kind::Repeat && self.down.contains(&k.code);
        if matches!(self.mode, Mode::Normal) {
            if held {
                return Outcome::Nothing;
            }
            self.down.retain(|c| *c != k.code);
            return Outcome::Pass(k);
        }
        if k.kind == Kind::Release || (k.kind == Kind::Repeat && matches!(self.mode, Mode::Menu | Mode::Close(_) | Mode::Help)) {
            return Outcome::Nothing;
        }
        if self.down.len() < 16 && !self.down.contains(&k.code) {
            self.down.push(k.code);
        }
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Normal | Mode::Help => Outcome::Nothing,
            Mode::Menu => self.command(&k, frame),
            Mode::List(at) => self.list_key(&k, at),
            Mode::Rename(id, name) => self.rename_key(&k, id, name),
            Mode::Close(id) => {
                if matches!(plain(&k), Some('y' | 'Y')) {
                    Outcome::Command(Command::Close(id))
                } else {
                    Outcome::Nothing
                }
            }
            Mode::History(older) => self.history_key(&k, *older),
        }
    }

    /// Text that was pasted, or came from an input method, while the UI has
    /// the keys: only a name can use it.
    pub fn text(&mut self, data: &[u8]) {
        if let Mode::Rename(_, name) = &mut self.mode {
            name.extend(String::from_utf8_lossy(data).chars().filter(|c| !c.is_control()));
        }
    }

    fn command(&mut self, k: &Key, frame: &Frame) -> Outcome {
        let Some(action) = self.action(k) else {
            if self.prefix.is_some() && matches!(plain(k), Some('b' | '+' | '-')) {
                self.say(text::NO_WALLPAPER_HERE);
            } else if self.prefix.is_some() || k.code != keys::ESC {
                self.say(text::NOT_ASSIGNED);
            }
            return Outcome::Nothing;
        };
        Outcome::Command(match action {
            Action::New => Command::New,
            Action::Goto => {
                let n = number(k).unwrap_or(0);
                if self.windows.iter().all(|w| w.number != n) {
                    self.say(&text::no_such_tab(n));
                }
                Command::Goto(n)
            }
            Action::Next => Command::Next,
            Action::Previous => Command::Previous,
            Action::Last => Command::Last,
            Action::Paste => Command::Paste,
            Action::Detach => return Outcome::Detach,
            Action::Redraw => return Outcome::Redraw,
            Action::Literal => {
                let prefix = Key::new(letter(self.prefix.unwrap_or(1)) as u32, CTRL);
                return Outcome::Pass(Key { seq: k.seq, ..prefix });
            }
            Action::Names => {
                let mark = |w: &WindowInfo| if w.id == self.current { "*" } else { "" };
                let names: Vec<String> = self.windows.iter().map(|w| format!("{}{} {}", w.number, mark(w), w.name)).collect();
                self.say(&names.join("  "));
                return Outcome::Nothing;
            }
            Action::Adjust(what) => return Outcome::Adjust(what),
            Action::Help => {
                self.mode = Mode::Help;
                return Outcome::Nothing;
            }
            Action::List => {
                self.mode = Mode::List(self.windows.iter().position(|w| w.id == self.current).unwrap_or(0));
                return Outcome::Nothing;
            }
            Action::Rename => {
                self.mode = Mode::Rename(self.current, self.window().map_or(String::new(), |w| w.name.clone()));
                return Outcome::Nothing;
            }
            Action::Close => {
                self.mode = Mode::Close(self.current);
                return Outcome::Nothing;
            }
            Action::History => {
                self.mode = Mode::History(Box::new(Older {
                    screen: frame.clone(),
                    top: frame.history,
                    x: frame.cursor_x,
                    line: frame.history.wrapping_add(frame.cursor_y as u32),
                    mark: None,
                }));
                return Outcome::Nothing;
            }
        })
    }

    fn list_key(&mut self, k: &Key, at: usize) -> Outcome {
        let last = self.windows.len().saturating_sub(1);
        let at = match (k.code, plain(k)) {
            (keys::UP, _) | (_, Some('k')) => at.saturating_sub(1),
            (keys::DOWN, _) | (_, Some('j')) => (at + 1).min(last),
            (keys::ENTER, _) => {
                return self.windows.get(at).map_or(Outcome::Nothing, |w| Outcome::Command(Command::Select(w.id)));
            }
            (keys::ESC, _) | (_, Some('q')) => return Outcome::Nothing,
            _ => match number(k) {
                Some(n) => return Outcome::Command(Command::Goto(n)),
                None => at,
            },
        };
        self.mode = Mode::List(at);
        Outcome::Nothing
    }

    fn rename_key(&mut self, k: &Key, id: u32, mut name: String) -> Outcome {
        match k.code {
            keys::ENTER => return Outcome::Command(Command::Rename(id, name.trim().into())),
            keys::ESC => return Outcome::Nothing,
            keys::BACKSPACE => {
                name.pop();
            }
            _ if k.control() == Some(8) => {
                name.pop();
            }
            _ if k.control() == Some(0x15) => name.clear(),
            _ if k.mods & (CTRL | keys::ALT) == 0 => {
                name.extend(String::from_utf8_lossy(&k.text).chars().filter(|c| !c.is_control()));
            }
            _ => {}
        }
        self.mode = Mode::Rename(id, name);
        Outcome::Nothing
    }

    // ---- older lines

    fn first_line(&self, o: &Older) -> u32 {
        match &self.history {
            Some((id, h)) if *id == o.screen.window => h.first(),
            _ => o.screen.history,
        }
    }

    /// Line n as it was when the lines were opened.
    fn line(&self, o: &Older, n: u32, cells: &mut Vec<Cell>, clusters: &mut Vec<Cluster>) -> bool {
        cells.clear();
        let row = n.wrapping_sub(o.screen.history) as usize;
        if row < o.screen.rows {
            cells.extend(&o.screen.cells[row * o.screen.cols..(row + 1) * o.screen.cols]);
            clusters.clone_from(&o.screen.clusters);
            return o.screen.wrapped[row];
        }
        clusters.clear();
        match &self.history {
            Some((id, h)) if *id == o.screen.window => h.read(n, cells, clusters).unwrap_or(false),
            _ => false,
        }
    }

    fn history_key(&mut self, k: &Key, mut o: Older) -> Outcome {
        let height = o.screen.rows.max(1) as u32;
        let first = self.first_line(&o);
        let end = o.screen.history.wrapping_add(height - 1);
        // As distances from the first line: the numbers may wrap around.
        let mut line = o.line.wrapping_sub(first).min(end.wrapping_sub(first));
        let last = end.wrapping_sub(first);
        let mut done = None;
        match (k.code, plain(k)) {
            (keys::UP, _) | (_, Some('k')) => line = line.saturating_sub(1),
            (keys::DOWN, _) | (_, Some('j')) => line += 1,
            (keys::PAGE_UP, _) | (_, Some('b')) => line = line.saturating_sub(height),
            (keys::PAGE_DOWN, _) | (_, Some('f')) => line += height,
            (keys::LEFT, _) | (_, Some('h')) => o.x = o.x.saturating_sub(1),
            (keys::RIGHT, _) | (_, Some('l')) => o.x += 1,
            (keys::HOME, _) | (_, Some('0')) => o.x = 0,
            (keys::END, _) | (_, Some('$')) => o.x = usize::MAX,
            (_, Some('g')) => line = 0,
            (_, Some('G')) => line = last,
            (keys::ESC, _) | (_, Some('q')) => return Outcome::Nothing,
            (keys::ENTER, _) | (_, Some(' ')) => match o.mark {
                None => o.mark = Some((o.line, o.x)),
                Some(m) => done = Some(m),
            },
            _ if k.control() == Some(2) => line = line.saturating_sub(height),
            _ if k.control() == Some(6) => line += height,
            _ => {}
        }
        if let Some(mark) = done {
            let text = self.selected(&o, mark);
            self.say(&text::copied(text.chars().count()));
            return Outcome::Copy(text.into_bytes());
        }
        let line = line.min(last);
        o.x = o.x.min(o.screen.cols.saturating_sub(1));
        o.line = first.wrapping_add(line);
        let top = o.top.wrapping_sub(first).min(last + 1 - height.min(last + 1));
        o.top = first.wrapping_add(top.clamp((line + 1).saturating_sub(height), line));
        self.mode = Mode::History(Box::new(o));
        Outcome::Nothing
    }

    /// Both ends of what is marked, the earlier one first.
    fn ends(&self, o: &Older, mark: (u32, usize)) -> ((u32, usize), (u32, usize)) {
        let first = self.first_line(o);
        let near = |p: (u32, usize)| (p.0.wrapping_sub(first), p.1);
        // A line that is gone by now: the first one that is still there.
        let there = |p: (u32, usize)| if near(p).0 > u32::MAX / 2 { (first, 0) } else { p };
        let (mark, here) = (there(mark), there((o.line, o.x)));
        if near(mark) <= near(here) {
            (mark, here)
        } else {
            (here, mark)
        }
    }

    fn selected(&self, o: &Older, mark: (u32, usize)) -> String {
        let (from, to) = self.ends(o, mark);
        let (mut out, mut cells, mut clusters) = (String::new(), Vec::new(), Vec::new());
        for i in 0..=to.0.wrapping_sub(from.0).min(MOST_LINES) {
            let wrapped = self.line(o, from.0.wrapping_add(i), &mut cells, &mut clusters);
            let a = if i == 0 { from.1 } else { 0 };
            let b = if from.0.wrapping_add(i) == to.0 { to.1 + 1 } else { cells.len() };
            let mut text = String::new();
            // Half of a wide character takes all of it.
            let a = if cells.get(a).is_some_and(|c| c.width == 0) { a - 1 } else { a };
            for c in cells.iter().take(b).skip(a) {
                push_text(&mut text, c, &clusters);
            }
            let whole = b >= cells.len();
            out.push_str(if whole && !wrapped { text.trim_end() } else { &text });
            if from.0.wrapping_add(i) != to.0 && !wrapped {
                out.push('\n');
            }
        }
        out
    }

    // ---- the picture

    pub fn compose(&self, view: &mut View, frame: &Frame, size: (usize, usize), ime: Option<&str>) {
        view.clear(size.0, size.1);
        view.window = self.window().map_or((0, String::new()), |w| (w.number, w.name.clone()));
        if let Mode::History(o) = &self.mode {
            self.draw_history(view, o);
        } else {
            for y in 0..frame.rows {
                view.put_cells(y + 1, &frame.cells[y * frame.cols..(y + 1) * frame.cols], &frame.clusters);
            }
            view.at = (frame.cursor_x, frame.cursor_y + 1);
            if frame.cursor_visible && frame.cursor_y + 1 < size.1 && frame.cursor_x < size.0 {
                view.cursor = Some(Cursor { x: frame.cursor_x, y: frame.cursor_y + 1, shape: frame.cursor_shape });
            }
        }
        self.draw_tabs(view, ime);
        let bottom = size.1.saturating_sub(1);
        match &self.mode {
            Mode::Menu => self.draw_menu(view, bottom),
            Mode::Help => {
                let used = BINDINGS.iter().filter(|b| !self.keys(b).0.is_empty());
                let lines = used.map(|b| {
                    let mut keys = self.keys(b).0.to_string();
                    if let (Some(p), Action::Last | Action::Literal) = (self.prefix, b.action) {
                        keys = if b.action == Action::Last { format!("^{}", letter(p)) } else { letter(p).into() };
                    }
                    format!(" {keys}{} {}", " ".repeat(13usize.saturating_sub(text_width(&keys))), b.label.1)
                });
                let name = text::help_name(&self.name_of_menu());
                draw_box(view, std::iter::once(name).chain(lines).collect(), 0);
            }
            Mode::List(at) => {
                let lines = self.windows.iter().map(|w| {
                    let mark = if w.bell { "*" } else { " " };
                    format!("{mark}{:>2} {}  {}", w.number, w.name, w.title)
                });
                let name = text::TAB_LIST.to_string();
                draw_box(view, std::iter::once(name).chain(lines).collect(), at + 1);
            }
            Mode::Rename(_, name) => {
                let x = self.draw_line(view, bottom, &text::tab_name(name));
                view.at = (x.min(size.0.saturating_sub(1)), bottom);
                view.cursor = Some(Cursor { x: view.at.0, y: bottom, shape: 0 });
            }
            Mode::Close(id) => {
                let w = self.windows.iter().find(|w| w.id == *id);
                let name = w.map_or(String::new(), |w| format!("{} {}", w.number, w.name));
                self.draw_line(view, bottom, &text::close_tab(&name));
            }
            Mode::History(o) => {
                let above = o.screen.history.wrapping_sub(o.top) as i32;
                let act = if o.mark.is_some() { text::ENTER_COPIES } else { text::ENTER_MARKS };
                self.draw_line(view, bottom, &text::history(above, act));
            }
            Mode::Normal => {
                if let Some((text, _)) = &self.note {
                    self.draw_line(view, bottom, &format!(" {text}"));
                } else if self.flow != Flow::Free {
                    self.draw_line(view, bottom, text::NOT_READING);
                }
            }
        }
    }

    fn draw_line(&self, view: &mut View, y: usize, text: &str) -> usize {
        let s = style(FG, BAR, 0);
        view.fill(y, 0, view.cols, s);
        view.text(0, y, text, s)
    }

    fn draw_menu(&self, view: &mut View, y: usize) {
        let mut x = self.draw_line(view, y, "");
        x = view.text(x, y, &format!(" {} ", self.name_of_menu()), style(LIME, BAR, BOLD));
        // The first of the keys, and what it does.
        let shown = |b: &Binding| (self.keys(b).0.split(' ').next().unwrap_or(""), b.label.0);
        let width = |b: &Binding| text_width(shown(b).0) + text_width(shown(b).1) + 3;
        let mut all: Vec<&Binding> = BINDINGS.iter().filter(|b| b.rank > 0 && !self.keys(b).0.is_empty()).collect();
        if self.prefix.is_none() {
            all.retain(|b| b.label.0 != text::GOTO.0); // the F keys tell it
        }
        let mut by_rank = all.clone();
        by_rank.sort_by_key(|b| b.rank);
        let mut room = view.cols.saturating_sub(x);
        by_rank.retain(|b| {
            let fits = width(b) <= room;
            room -= if fits { width(b) } else { 0 };
            fits
        });
        for b in all.into_iter().filter(|b| by_rank.iter().any(|f| f.rank == b.rank)) {
            let (keys, does) = shown(b);
            x = self.tab_end(view, x, y, NOTCH, TAB);
            x = view.text(x, y, keys, style(YELLOW, TAB, BOLD));
            x = view.text(x, y, &format!(" {does}"), style(FG, TAB, 0));
            x = self.tab_end(view, x, y, ARROW, TAB);
        }
    }

    /// One end of a tab or a key: pointed where we draw the cells ourselves,
    /// square on terminals, whose fonts may not have the arrows.
    fn tab_end(&self, view: &mut View, x: usize, y: usize, end: char, ground: u32) -> usize {
        match self.prefix {
            None => view.text(x, y, end.encode_utf8(&mut [0; 4]), style(ground, BAR, 0)),
            Some(_) => view.text(x, y, " ", style(FG, if end == ARROW { BAR } else { ground }, 0)),
        }
    }

    fn draw_tabs(&self, view: &mut View, ime: Option<&str>) {
        let bar = style(FG, BAR, 0);
        view.fill(0, 0, view.cols, bar);
        let battery = self.battery.as_ref().map_or(String::new(), |b| text::battery(b));
        let clock = format!(" {:02}:{:02} ", self.clock.0, self.clock.1);
        let ime = ime.unwrap_or("");
        let right = text_width(ime) + text_width(&battery) + text_width(&clock);
        let mut end = view.cols;
        if view.cols > right + 30 {
            end -= right;
            let direct = ime == "A";
            let at = view.text(end, 0, ime, if direct { style(GRAY, BAR, BOLD) } else { style(DARK, BLUE, BOLD) });
            let at = view.text(at, 0, &battery, style(GRAY, BAR, 0));
            view.text(at, 0, &clock, if ime.is_empty() { style(GRAY, BAR, 0) } else { bar });
        }
        let mut x = view.text(0, 0, &format!(" {} ", self.session), style(GRAY, BAR, 0));
        let tabs: Vec<String> = self.windows.iter().map(|w| format!("{} {} ", w.number, shorten(&w.name, 16))).collect();
        let width: Vec<usize> = tabs.iter().map(|t| text_width(t) + 3).collect(); // with its ends and the dot
        let current = self.windows.iter().position(|w| w.id == self.current).unwrap_or(0);
        // Room for the numbers of the tabs that do not fit, at both ends.
        let room = end.saturating_sub(x + 8);
        let mut from = 0;
        while from < current && width[from..=current].iter().sum::<usize>() > room {
            from += 1;
        }
        if from > 0 {
            x = view.text(x, 0, &format!("<{from} "), style(YELLOW, BAR, 0));
        }
        for (i, w) in self.windows.iter().enumerate().skip(from) {
            if x + width[i] + 4 > end && i > from {
                view.text(x, 0, &format!("{}>", self.windows.len() - i), style(YELLOW, BAR, 0));
                break;
            }
            let on = w.id == self.current;
            let (s, ground) = if on { (style(DARK, LIME, BOLD), LIME) } else { (style(FG, TAB, 0), TAB) };
            x = self.tab_end(view, x, 0, NOTCH, ground);
            x = view.text(x, 0, &tabs[i], s);
            if self.prefix.is_some() {
                x = view.text(x, 0, if w.bell { "*" } else { " " }, Cell { fg: if w.bell { YELLOW } else { s.fg }, ..s });
            } else if w.bell {
                x = view.text(x, 0, DOT.encode_utf8(&mut [0; 4]), Cell { fg: YELLOW, ..s });
            }
            x = self.tab_end(view, x, 0, ARROW, ground);
        }
    }

    fn draw_history(&self, view: &mut View, o: &Older) {
        let (mut cells, mut clusters) = (Vec::new(), Vec::new());
        let marked = o.mark.map(|m| self.ends(o, m));
        let first = self.first_line(o);
        for y in 0..o.screen.rows {
            let n = o.top.wrapping_add(y as u32);
            self.line(o, n, &mut cells, &mut clusters);
            view.put_cells(y + 1, &cells, &clusters);
            let Some((from, to)) = marked else { continue };
            let near = |p: (u32, usize)| (p.0.wrapping_sub(first), p.1);
            if y + 1 < view.rows {
                let row = (y + 1) * view.cols;
                for x in 0..view.cols {
                    if (near(from)..=near(to)).contains(&near((n, x))) {
                        view.cells[row + x].attr ^= REVERSE;
                    }
                }
            }
        }
        let y = o.line.wrapping_sub(o.top) as usize + 1;
        if y < view.rows && o.x < view.cols {
            view.cursor = Some(Cursor { x: o.x, y, shape: 0 });
        }
    }
}

fn shorten(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        w += char_width(c);
        if w > max {
            out.push('~');
            break;
        }
        out.push(c);
    }
    out
}

/// Lines in a box in the middle; the first is its name, one is chosen (0:
/// none) and kept in sight.
fn draw_box(view: &mut View, lines: Vec<String>, chosen: usize) {
    let width = (lines.iter().map(|l| text_width(l)).max().unwrap_or(0) + 2).min(view.cols);
    let height = lines.len().min(view.rows.saturating_sub(1));
    if height == 0 {
        return;
    }
    let (x, y) = ((view.cols - width) / 2, 1 + (view.rows - 1 - height) / 2);
    let skip = (chosen + 1).saturating_sub(height);
    for i in 0..height {
        let n = if i == 0 { 0 } else { i + skip };
        let Some(line) = lines.get(n) else { break };
        let s = match n {
            0 => style(LIME, BAR, BOLD),
            _ if n == chosen => style(DARK, LIME, 0),
            _ => style(FG, BAR, 0),
        };
        view.mend(y + i, x, x + width);
        view.fill(y + i, x, x + width, s);
        let mut cut = String::new();
        for c in line.chars() {
            if text_width(&cut) + char_width(c) < width {
                cut.push(c);
            }
        }
        view.text(x, y + i, &cut, s);
    }
    view.cursor = None;
}

fn battery() -> Option<String> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).ok().map(|s| s.trim().to_string());
    dir.flatten().map(|e| e.path()).find(|p| read(p.join("type")).as_deref() == Some("Battery")).and_then(|p| read(p.join("capacity")))
}

/// More than there are, with the history.
const MOST_LINES: u32 = 16384;

#[cfg(test)]
mod tests {
    use super::*;

    fn ui() -> Ui {
        let mut ui = Ui::new("s".into(), Some(1));
        for n in 1..=12 {
            ui.windows.push(WindowInfo { id: 100 + n, number: n, name: format!("窓{n}"), title: String::new(), bell: n == 3 });
        }
        ui.current = 101;
        ui
    }
    fn frame() -> Frame {
        Frame { window: 101, cols: 10, rows: 3, wrapped: vec![false; 3], cells: vec![Cell::BLANK; 30], ..Frame::default() }
    }

    #[test]
    fn keys_and_commands() {
        let f = frame();
        let ctrl = |c: char| Key::new(c as u32, CTRL);
        let code = |c| Key::new(c, 0);
        let typed = Key::typed;
        let both = [
            (typed('c'), Command::New),
            (typed('1'), Command::Goto(1)),
            (typed('9'), Command::Goto(9)),
            (typed('0'), Command::Goto(10)),
            (code(keys::F1), Command::Goto(1)),
            (code(keys::F1 + 9), Command::Goto(10)),
            (typed('n'), Command::Next),
            (typed('p'), Command::Previous),
            (typed(']'), Command::Paste),
        ];
        let screen = [
            (ctrl('c'), Command::New),
            (ctrl('n'), Command::Next),
            (typed(' '), Command::Next),
            (ctrl('p'), Command::Previous),
            (code(keys::BACKSPACE), Command::Previous),
        ];
        let menu = [(code(keys::RIGHT), Command::Next), (code(keys::LEFT), Command::Previous), (code(keys::TAB), Command::Last)];
        for (prefix, more) in [(Some(1), &screen[..]), (None, &menu[..])] {
            let mut ui = ui();
            ui.prefix = prefix;
            for c in ['c', '1', 'n', '[', '"', '?', 'd', '\u{1}'] {
                assert_eq!(ui.key(typed(c), &f), Outcome::Pass(typed(c)));
            }
            let mut run = |k: &Key| {
                assert_eq!(ui.menu(), Outcome::Nothing);
                let by_tap = ui.key(k.clone(), &f);
                ui.mode = Mode::Normal;
                let by_hold = ui.with_menu(k.clone(), &f);
                ui.mode = Mode::Normal;
                assert_eq!(by_tap, by_hold);
                by_tap
            };
            for (k, want) in both.iter().chain(more) {
                assert_eq!(run(k), Outcome::Command(want.clone()), "{k:?}");
            }
            assert_eq!(run(&typed('d')), Outcome::Detach);
            for k in [code(keys::F1 + 10), typed('S'), typed('|'), typed('Q'), typed('X'), typed('w'), typed('z')] {
                assert_eq!(run(&k), Outcome::Nothing);
            }
            let looks = [
                (typed('b'), Adjust::Wallpaper),
                (typed('+'), Adjust::Brighter),
                (typed('-'), Adjust::Darker),
                (code(keys::UP), Adjust::Bigger),
                (code(keys::DOWN), Adjust::Smaller),
            ];
            for (k, want) in looks {
                assert_eq!(run(&k), if prefix.is_none() { Outcome::Adjust(want) } else { Outcome::Nothing });
            }
        }
        let mut ui = ui();
        for (k, want) in [
            (typed('a'), Outcome::Pass(ctrl('a'))),
            (typed('l'), Outcome::Redraw),
            (ctrl('l'), Outcome::Redraw),
            (ctrl('d'), Outcome::Detach),
            (code(keys::TAB), Outcome::Nothing),
        ] {
            ui.menu();
            assert_eq!(ui.key(k, &f), want);
            assert!(!ui.busy());
        }
        // Twice: the last window, or off again with a key of its own.
        ui.menu();
        assert_eq!((ui.menu(), ui.busy()), (Outcome::Command(Command::Last), false));
        for k in [typed('['), ctrl('['), code(keys::ESC)] {
            ui.menu();
            ui.key(k, &f);
            assert!(matches!(ui.mode, Mode::History(_)));
            ui.mode = Mode::Normal;
        }
        ui.prefix = None;
        ui.menu();
        assert_eq!((ui.menu(), ui.busy()), (Outcome::Nothing, false));
    }

    /// A key that stays down after a command does not reach the program.
    #[test]
    fn held_keys() {
        let (mut ui, f) = (ui(), frame());
        ui.prefix = None;
        let held = |k: Key| Key { kind: Kind::Repeat, ..k };
        let up = |k: Key| Key { kind: Kind::Release, ..k };
        let (n, up_arrow) = (Key::typed('n'), Key::new(keys::UP, 0));
        ui.menu();
        assert_eq!(ui.key(held(Key::typed('x')), &f), Outcome::Nothing);
        assert!(ui.busy(), "a key from before is no command");
        assert_eq!(ui.key(n.clone(), &f), Outcome::Command(Command::Next));
        for _ in 0..3 {
            assert_eq!(ui.key(held(n.clone()), &f), Outcome::Nothing);
        }
        assert_eq!(ui.key(up(n.clone()), &f), Outcome::Nothing);
        for k in [n.clone(), held(n.clone()), up(n.clone())] {
            assert_eq!(ui.key(k.clone(), &f), Outcome::Pass(k));
        }
        assert_eq!(ui.with_menu(n.clone(), &f), Outcome::Command(Command::Next));
        assert_eq!(ui.with_menu(held(n), &f), Outcome::Nothing);
        for _ in 0..2 {
            assert_eq!(ui.with_menu(held(up_arrow.clone()), &f), Outcome::Adjust(Adjust::Bigger));
        }
    }

    /// The line of keys fits at every size of the font, and tells the most
    /// important ones.
    #[test]
    fn line_of_keys() {
        for (prefix, cols, wants) in [
            (None, 128, &[text::NEW, text::GOTO_F, text::DETACH, text::HISTORY, text::WALLPAPER, text::SIZE, text::BRIGHTNESS, text::RENAME, text::HELP][..]),
            (None, 113, &[text::NEW, text::GOTO_F, text::DETACH, text::HISTORY, text::WALLPAPER, text::SIZE, text::BRIGHTNESS, text::HELP]),
            (None, 85, &[text::NEW, text::GOTO_F, text::DETACH, text::HISTORY, text::WALLPAPER, text::HELP]),
            (Some(1), 80, &[text::NEW, text::GOTO, text::DETACH, text::HISTORY, text::CLOSE, text::HELP]),
        ] {
            let (mut ui, mut v) = (ui(), View::default());
            ui.prefix = prefix;
            ui.menu();
            ui.compose(&mut v, &frame(), (cols, 5), None);
            let mut line = String::new();
            v.row(4).iter().for_each(|c| push_text(&mut line, c, &v.clusters));
            for w in wants {
                assert!(line.contains(w.0), "{cols}: no {} in {line}", w.0);
            }
            assert!(v.row(4).last().is_some_and(|c| c.ch == 0 && c.bg == BAR), "{line}");
        }
        for b in BINDINGS {
            assert!(text_width(b.label.0) <= 10, "{}", b.label.0);
        }
    }

    #[test]
    fn questions() {
        let (mut ui, f) = (ui(), frame());
        let mut run = |keys: &[Key]| {
            ui.menu();
            let mut last = Outcome::Nothing;
            for k in keys {
                last = ui.key(k.clone(), &f);
            }
            assert!(!ui.busy());
            last
        };
        let (enter, down) = (Key::new(keys::ENTER, 0), Key::new(keys::DOWN, 0));
        assert_eq!(run(&[Key::typed('k'), Key::typed('y')]), Outcome::Command(Command::Close(101)));
        assert_eq!(run(&[Key::typed('k'), Key::typed('n')]), Outcome::Nothing);
        let bs = Key::new(keys::BACKSPACE, 0);
        assert_eq!(
            run(&[Key::typed('A'), bs.clone(), bs, Key::typed('題'), Key::raw("名x".as_bytes()), enter.clone()]),
            Outcome::Command(Command::Rename(101, "題名x".into()))
        );
        assert_eq!(run(&[Key::typed('"'), down.clone(), down, enter]), Outcome::Command(Command::Select(103)));
        assert_eq!(run(&[Key::typed('?'), Key::typed('x')]), Outcome::Nothing);
    }

    #[test]
    fn pictures_of_any_size() {
        let f = frame();
        let mut v = View::default();
        for keys in ["", "m", "m?", "m\"", "mA", "mk", "m[", "m[ "] {
            let mut ui = ui();
            for k in keys.chars() {
                if k == 'm' {
                    ui.menu();
                } else {
                    ui.key(Key::typed(k), &f);
                }
            }
            for cur in [101, 107, 112] {
                ui.current = cur;
                for size in [(1, 1), (2, 1), (2, 2), (7, 3), (20, 5), (39, 9), (40, 10), (80, 24), (113, 30), (512, 256)] {
                    ui.compose(&mut v, &f, size, None);
                    assert_eq!(v.cells.len(), size.0 * size.1);
                    for y in 0..size.1 {
                        let r = v.row(y);
                        for x in 0..size.0 {
                            let right = r.get(x + 1).is_some_and(|c| c.width == 0);
                            assert_eq!(r[x].width == 2, right, "{keys:?} {size:?} at {x},{y}");
                        }
                    }
                }
                let mut line = String::new();
                ui.compose(&mut v, &f, (60, 5), None);
                v.row(0).iter().for_each(|c| push_text(&mut line, c, &v.clusters));
                assert!(line.contains(&format!(" {} 窓", cur - 100)), "{line}");
            }
        }
    }
}
