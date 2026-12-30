// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! The layer over libuim, for the process that ime.rs starts. The library is
//! opened by name, so that everything else also works without it.
#![allow(unsafe_code)]

use crate::ime::{Candidates, State};
use std::ffi::{c_char, c_int, c_void, CStr};

/// What uim calls back with; found again by its address.
#[derive(Default)]
struct Told {
    commit: String,
    preedit: String,
    caret: Option<usize>,
    chosen: (usize, usize),
    /// Number of candidates and how many of them are on one page.
    list: Option<(usize, usize)>,
    index: Option<usize>,
    turn: i32,
    label: String,
}

type Context = *mut c_void;
type Callback = extern "C" fn(*mut c_void);
type TextCallback = extern "C" fn(*mut c_void, *const c_char);

/// The functions that are used, with the types of uim.h.
struct Lib {
    init: unsafe extern "C" fn() -> c_int,
    default_name: unsafe extern "C" fn(*const c_char) -> *const c_char,
    create: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char, *mut c_void, TextCallback) -> Context,
    set_preedit: unsafe extern "C" fn(Context, Callback, extern "C" fn(*mut c_void, c_int, *const c_char), Callback),
    set_candidates: unsafe extern "C" fn(
        Context,
        extern "C" fn(*mut c_void, c_int, c_int),
        extern "C" fn(*mut c_void, c_int),
        extern "C" fn(*mut c_void, c_int),
        Callback,
    ),
    set_properties: unsafe extern "C" fn(Context, TextCallback),
    properties: unsafe extern "C" fn(Context),
    press: unsafe extern "C" fn(Context, c_int, c_int) -> c_int,
    release: unsafe extern "C" fn(Context, c_int, c_int) -> c_int,
    candidate: unsafe extern "C" fn(Context, c_int, c_int) -> *mut c_void,
    candidate_text: unsafe extern "C" fn(*mut c_void) -> *const c_char,
    candidate_free: unsafe extern "C" fn(*mut c_void),
    set_index: unsafe extern "C" fn(Context, c_int),
}

impl Lib {
    #[allow(clippy::missing_transmute_annotations)] // the fields give the types
    fn open() -> Option<Lib> {
        // SAFETY: C strings; loading runs the constructors of the library,
        // which has none that depend on us. It stays loaded for good.
        let lib = unsafe { libc::dlopen(c"libuim.so.8".as_ptr(), libc::RTLD_NOW) };
        if lib.is_null() {
            return None;
        }
        macro_rules! get {
            ($name:literal) => {{
                // SAFETY: lib is open, the name is a C string.
                let p = unsafe { libc::dlsym(lib, $name.as_ptr()) };
                if p.is_null() {
                    return None;
                }
                // SAFETY: the function has the type that uim.h gives for this
                // name in version 8 of the library, which is written above.
                unsafe { std::mem::transmute::<*mut c_void, _>(p) }
            }};
        }
        Some(Lib {
            init: get!(c"uim_init"),
            default_name: get!(c"uim_get_default_im_name"),
            create: get!(c"uim_create_context"),
            set_preedit: get!(c"uim_set_preedit_cb"),
            set_candidates: get!(c"uim_set_candidate_selector_cb"),
            set_properties: get!(c"uim_set_prop_list_update_cb"),
            properties: get!(c"uim_prop_list_update"),
            press: get!(c"uim_press_key"),
            release: get!(c"uim_release_key"),
            candidate: get!(c"uim_get_candidate"),
            candidate_text: get!(c"uim_candidate_get_cand_str"),
            candidate_free: get!(c"uim_candidate_free"),
            set_index: get!(c"uim_set_candidate_index"),
        })
    }
}

/// What uim told, for one of its callbacks.
fn told<'a>(p: *mut c_void) -> &'a mut Told {
    // SAFETY: p is what Uim::open gave to uim: a Told that lives as long as
    // the process. The callbacks run one after the other, inside calls that
    // Uim makes while it holds no reference to it itself.
    unsafe { &mut *p.cast::<Told>() }
}

fn string(s: *const c_char) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY: uim gives C strings that live through the callback or, for
    // candidates, until they are freed.
    unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
}

extern "C" fn commit(p: *mut c_void, s: *const c_char) {
    told(p).commit += &string(s);
}
extern "C" fn preedit_clear(p: *mut c_void) {
    let t = told(p);
    t.preedit.clear();
    (t.caret, t.chosen) = (None, (0, 0));
}
extern "C" fn preedit_add(p: *mut c_void, attr: c_int, s: *const c_char) {
    const REVERSE: c_int = 2;
    const CURSOR: c_int = 4;
    let (t, s) = (told(p), string(s));
    let at = t.preedit.len();
    if attr & CURSOR != 0 {
        t.caret = Some(at);
    }
    if attr & REVERSE != 0 && !s.is_empty() {
        let from = if t.chosen.0 == t.chosen.1 { at } else { t.chosen.0 };
        t.chosen = (from, at + s.len());
    }
    t.preedit += &s;
}
extern "C" fn preedit_done(_: *mut c_void) {}
extern "C" fn list_open(p: *mut c_void, count: c_int, page: c_int) {
    let count = count.clamp(0, 10_000) as usize;
    let page = if (1..=10).contains(&page) { page as usize } else { 10 };
    let t = told(p);
    (t.list, t.index) = ((count > 0).then_some((count, page)), None);
}
extern "C" fn list_select(p: *mut c_void, index: c_int) {
    told(p).index = usize::try_from(index).ok();
}
extern "C" fn list_turn(p: *mut c_void, forward: c_int) {
    told(p).turn = if forward != 0 { 1 } else { -1 };
}
extern "C" fn list_close(p: *mut c_void) {
    let t = told(p);
    (t.list, t.index) = (None, None);
}
/// Lines of "branch, name, short label, label ..." with tabs between them.
/// One is the input mode; others tell which engine it is, and more.
extern "C" fn properties(p: *mut c_void, s: *const c_char) {
    const MODES: [&str; 6] = ["direct", "hiragana", "katakana", "halfkana", "alnum", "latin"];
    let s = string(s);
    let mut lines = s.lines().filter_map(|l| l.strip_prefix("branch\t")?.split_once('\t'));
    let mode = lines.find(|(name, _)| MODES.iter().any(|m| name.contains(m)));
    let label = mode.filter(|(name, _)| !name.contains("direct")).and_then(|(_, rest)| rest.split('\t').next());
    told(p).label = label.filter(|l| !l.is_empty()).unwrap_or("A").into();
}

pub struct Uim {
    lib: Lib,
    context: Context,
    told: *mut Told,
}

/// A key for uim: number and modifiers, as in uim.h.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UimKey(pub i32, pub i32);
pub const ZENKAKU: UimKey = UimKey(285, 0);

impl Uim {
    pub fn open() -> Option<Uim> {
        let lib = Lib::open()?;
        let told = Box::into_raw(Box::new(Told { label: "A".into(), ..Told::default() }));
        // SAFETY: the calls and the types are those of uim.h; uim_init comes
        // first; told is never freed, so uim can always use it.
        unsafe {
            if (lib.init)() != 0 {
                return None;
            }
            let engine = (lib.default_name)(c"ja_JP.UTF-8".as_ptr());
            let context = (lib.create)(told.cast(), c"UTF-8".as_ptr(), c"ja".as_ptr(), engine, std::ptr::null_mut(), commit);
            if context.is_null() {
                return None;
            }
            (lib.set_preedit)(context, preedit_clear, preedit_add, preedit_done);
            (lib.set_candidates)(context, list_open, list_select, list_turn, list_close);
            (lib.set_properties)(context, properties);
            (lib.properties)(context);
            Some(Uim { lib, context, told })
        }
    }

    /// Gives a key to uim. Returns whether uim used it, what is to go to the
    /// program, and what is to be seen now.
    pub fn key(&mut self, key: UimKey) -> (bool, String, State) {
        // SAFETY: the context is open. The callbacks run inside these calls,
        // and there is no reference to self.told now.
        let used = unsafe {
            let passed = (self.lib.press)(self.context, key.0, key.1);
            (self.lib.release)(self.context, key.0, key.1);
            if key == ZENKAKU {
                (self.lib.properties)(self.context);
            }
            passed == 0
        };
        self.turn_page();
        (used, std::mem::take(&mut told(self.told.cast()).commit), self.state())
    }

    /// Some input methods leave it to us which candidate a new page begins
    /// with.
    fn turn_page(&mut self) {
        let t = told(self.told.cast());
        let turn = std::mem::take(&mut t.turn);
        let Some((count, page)) = t.list.filter(|_| turn != 0) else { return };
        let pages = count.div_ceil(page);
        let now = t.index.unwrap_or(0) / page;
        let index = (now + if turn > 0 { 1 } else { pages - 1 }) % pages * page;
        t.index = Some(index);
        // SAFETY: as in key(); t is not used any more.
        unsafe { (self.lib.set_index)(self.context, index as c_int) };
    }

    pub fn state(&mut self) -> State {
        let t = told(self.told.cast());
        let list = t.list.map(|(count, page)| (count, page, t.index));
        let mut s = State {
            label: t.label.clone(),
            preedit: t.preedit.clone(),
            caret: t.caret.unwrap_or(t.preedit.len()),
            chosen: t.chosen,
            candidates: None,
        };
        // Only the page that is shown: Mozc knows no other ones.
        s.candidates = list.map(|(count, page, index)| {
            let first = index.unwrap_or(0).min(count - 1) / page * page;
            let texts = (first..count.min(first + page)).map(|i| {
                // SAFETY: as in key(). A candidate is ours until it is freed,
                // and its text is copied before.
                unsafe {
                    let c = (self.lib.candidate)(self.context, i as c_int, (i - first) as c_int);
                    if c.is_null() {
                        return String::new();
                    }
                    let text = string((self.lib.candidate_text)(c));
                    (self.lib.candidate_free)(c);
                    text
                }
            });
            Candidates { texts: texts.collect(), first: first as u32, count: count as u32, index: index.map(|i| i as u32) }
        });
        s
    }
}
