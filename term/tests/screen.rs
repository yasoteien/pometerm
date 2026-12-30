// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Sequences and the cells they must give.
use term::keys::*;
use term::*;

#[derive(Default)]
struct Lines(Vec<(Vec<Cell>, bool, Vec<Vec<u32>>)>);
impl History for Lines {
    fn push(&mut self, line: &[Cell], wrapped: bool, clusters: &[Cluster]) {
        let k = line.iter().filter_map(|c| c.cluster()).map(|i| clusters[i].chars().to_vec()).collect();
        self.0.push((line.to_vec(), wrapped, k));
    }
    fn pop(&mut self, line: &mut Vec<Cell>, add: &mut dyn FnMut(Cluster) -> u32) -> Option<bool> {
        let (mut cells, wrapped, k) = self.0.pop()?;
        let mut k = k.into_iter();
        for c in cells.iter_mut().filter(|c| c.cluster().is_some()) {
            c.ch = CLUSTER | add(Cluster::new(&k.next().unwrap()));
        }
        *line = cells;
        Some(wrapped)
    }
    fn clear(&mut self) {
        self.0.clear();
    }
}

type T = Vt<Lines>;
fn vt(cols: usize, rows: usize, s: &str) -> T {
    let mut t = Vt::new(cols, rows, Lines::default());
    put(&mut t, s);
    t
}
fn put(t: &mut T, s: &str) {
    bytes(t, s.as_bytes());
}
fn bytes(t: &mut T, b: &[u8]) {
    let mut at = 0;
    while at < b.len() {
        at += t.feed(&b[at..]);
        t.check().unwrap();
    }
}
fn screen(t: &T) -> String {
    (0..t.rows()).map(|r| t.row_text(r).trim_end().to_string()).collect::<Vec<_>>().join("|")
}
fn at(t: &T) -> (usize, usize) {
    (t.cursor().x, t.cursor().y)
}
fn reply(t: &mut T, s: &str) -> String {
    t.events.reply.clear();
    put(t, s);
    String::from_utf8(std::mem::take(&mut t.events.reply)).unwrap()
}
#[track_caller]
fn shows(cols: usize, rows: usize, s: &str, want: &str) {
    assert_eq!(screen(&vt(cols, rows, s)), want, "{s:?}");
}

#[test]
fn text_and_wrapping() {
    shows(5, 3, "abcdefg", "abcde|fg|");
    shows(5, 3, "abcde", "abcde||");
    shows(5, 3, "abcde\r\nf", "abcde|f|");
    shows(5, 2, "abcdefghijklm", "fghij|klm");
    shows(5, 3, "日本語", "日本|語|"); // the third does not fit in column 5
    shows(5, 3, "\x1b[?7labcdefgh", "abcdh||");
    shows(5, 3, "\x1b[?7l日本語", "日 語||");
    shows(6, 2, "a\tb", "a    b|");
    shows(3, 2, "abc\td", "abc|d");
    let t = vt(5, 3, "abcde");
    assert_eq!(at(&t), (4, 0)); // the wrap waits for the next character
    shows(5, 3, "abcde\x08X", "abcXe||");
}

#[test]
fn wide_halves_are_erased_together() {
    shows(6, 1, "日本\x1b[1GX", "X 本");
    shows(6, 1, "日本\x1b[2GX", " X本");
    shows(6, 1, "日本\x1b[2G語", " 語");
    shows(6, 1, "日本\x1b[2G\x1b[X", "  本");
    shows(6, 1, "日本\x1b[2G\x1b[@", "   本");
    shows(6, 1, "日本\x1b[2G\x1b[P", " 本");
    shows(6, 1, "日本語\x1b[1G\x1b[@", " 日本");
    shows(6, 1, "日本語\x1b[4G\x1b[1K", "    語");
}

#[test]
fn clusters() {
    let t = vt(10, 1, "か\u{3099}x");
    assert_eq!(t.row_text(0).trim_end(), "か\u{3099}x");
    assert_eq!(at(&t), (3, 0));
    for (s, w) in [
        ("e\u{301}", 1),
        ("⚠", 1),
        ("⚠\u{fe0f}", 2),
        ("1\u{fe0f}\u{20e3}", 2),
        ("👨\u{200d}👩\u{200d}👧\u{200d}👦", 2),
        ("👍🏽", 2),
        ("🇯🇵", 2),
        ("🇯🇵🇺🇸", 4),
        ("👨\u{200d}x", 3),
        ("❤\u{fe0f}\u{200d}🔥", 2),
        ("\u{ac00}", 2),
        ("\u{1100}\u{1161}\u{11a8}", 2),
        ("ｶﾞ", 2),
        ("…→■①", 4),
        ("a\u{200b}b", 2),
    ] {
        let t = vt(12, 1, s);
        assert_eq!(t.cursor().x, w, "{s:?}");
        assert_eq!(t.row_text(0).trim_end(), s);
    }
    // At the edge there is no room to widen.
    let t = vt(3, 1, "\x1b[?7lab⚠\u{fe0f}");
    assert_eq!(t.row_text(0), "ab⚠");
    shows(3, 2, "ab🇯🇵", "ab🇯|🇵");
    // Nothing to join.
    shows(4, 1, "\u{301}a", "a");
    // More than a cluster holds.
    let t = vt(4, 1, &format!("e{}", "\u{301}".repeat(100)));
    assert_eq!(t.row_text(0).chars().count(), CLUSTER_MAX + 3);
}

#[test]
fn clusters_are_collected() {
    let mut t = vt(20, 3, "");
    for i in 0..20000 {
        put(&mut t, &format!("か\u{3099}{}", if i % 7 == 0 { "\r\n" } else { "" }));
    }
    assert!(t.clusters().len() < 2000);
    assert!(t.row_text(1).starts_with("か\u{3099}か\u{3099}"));
}

#[test]
fn utf8_in_pieces_and_broken() {
    let s = "aあ𠮷é日\u{10ffff}b".as_bytes();
    let whole = vt(20, 2, std::str::from_utf8(s).unwrap());
    let mut t = vt(20, 2, "");
    for b in s {
        t.feed(&[*b]);
    }
    assert_eq!(screen(&t), screen(&whole));
    for (b, want) in [
        (&b"a\xffb"[..], "a\u{fffd}b"),
        (b"a\xe3\x81b", "a\u{fffd}b"),
        (b"\xe3\x81\xe3\x81\x82", "\u{fffd}あ"),
        (b"\xc0\x80", "\u{fffd}\u{fffd}"),
        (b"\xe0\x80\x80", "\u{fffd}\u{fffd}\u{fffd}"),
        (b"\xed\xa0\x80", "\u{fffd}\u{fffd}\u{fffd}"),
        (b"\xf4\x90\x80\x80", "\u{fffd}\u{fffd}\u{fffd}\u{fffd}"),
        (b"\xf5", "\u{fffd}"),
        (b"\xe3\x1b[1mx", "\u{fffd}x"),
        (b"\xc2\x9b1mx", "1mx"),
    ] {
        let mut t = vt(20, 1, "");
        bytes(&mut t, b);
        assert_eq!(t.row_text(0).trim_end(), want, "{b:x?}");
    }
}

#[test]
fn moves() {
    let t = vt(10, 5, "\x1b[3;4H");
    assert_eq!(at(&t), (3, 2));
    for (s, want) in [
        ("\x1b[A", (3, 1)),
        ("\x1b[9A", (3, 0)),
        ("\x1b[B", (3, 3)),
        ("\x1b[99B", (3, 4)),
        ("\x1b[2C", (5, 2)),
        ("\x1b[99C", (9, 2)),
        ("\x1b[D", (2, 2)),
        ("\x1b[E", (0, 3)),
        ("\x1b[F", (0, 1)),
        ("\x1b[7G", (6, 2)),
        ("\x1b[5d", (3, 4)),
        ("\x1b[H", (0, 0)),
        ("\x1b[99999999999;0H", (0, 4)),
        ("\x1b[0;0H", (0, 0)),
        ("\t", (8, 2)),
        ("\t\t", (9, 2)),
        ("\x1b[Z", (0, 2)),
        ("\x1bM", (3, 1)),
        ("\x1bE", (0, 3)),
        ("\x1b7\x1b[H\x1b8", (3, 2)),
        ("\x1b[s\x1b[H\x1b[u", (3, 2)),
        ("\x1b[3g\t", (9, 2)),
        ("\x1b[6G\x1bH\r\t", (5, 2)),
    ] {
        let t = vt(10, 5, &format!("\x1b[3;4H{s}"));
        assert_eq!(at(&t), want, "{s:?}");
    }
}

#[test]
fn erasing_and_shifting() {
    let abc = "abcd\r\nefgh\r\nijkl\x1b[2;3H";
    shows(4, 3, &format!("{abc}\x1b[K"), "abcd|ef|ijkl");
    shows(4, 3, &format!("{abc}\x1b[1K"), "abcd|   h|ijkl");
    shows(4, 3, &format!("{abc}\x1b[2K"), "abcd||ijkl");
    shows(4, 3, &format!("{abc}\x1b[J"), "abcd|ef|");
    shows(4, 3, &format!("{abc}\x1b[1J"), "|   h|ijkl");
    shows(4, 3, &format!("{abc}\x1b[2J"), "||");
    shows(4, 3, &format!("{abc}\x1b[X"), "abcd|ef h|ijkl");
    shows(4, 3, &format!("{abc}\x1b[P"), "abcd|efh|ijkl");
    shows(4, 3, &format!("{abc}\x1b[99P"), "abcd|ef|ijkl");
    shows(4, 3, &format!("{abc}\x1b[@"), "abcd|ef g|ijkl");
    shows(4, 3, &format!("{abc}\x1b[4hX\x1b[4l"), "abcd|efXg|ijkl");
    shows(4, 3, &format!("{abc}\x1b[L"), "abcd||efgh");
    shows(4, 3, &format!("{abc}\x1b[M"), "abcd|ijkl|");
    shows(4, 3, &format!("{abc}\x1b[S"), "efgh|ijkl|");
    shows(4, 3, &format!("{abc}\x1b[T"), "|abcd|efgh");
    shows(4, 3, "-\x1b[5b", "----|--|");
    shows(4, 3, "日\x1b[2b", "日日|日|");
    let t = vt(4, 1, "\x1b[44mab\x1b[K");
    assert!(t.line(0).cells().iter().all(|c| c.bg == COLOR_INDEX | 4));
}

#[test]
fn margins() {
    let five = "1\r\n2\r\n3\r\n4\r\n5";
    shows(3, 5, &format!("{five}\x1b[2;4r\x1b[4;1H\n"), "1|3|4||5");
    shows(3, 5, &format!("{five}\x1b[2;4r\x1b[2;1H\x1bM"), "1||2|3|5");
    shows(3, 5, &format!("{five}\x1b[2;4r\x1b[3;1H\x1b[L"), "1|2||3|5");
    shows(3, 5, &format!("{five}\x1b[2;4r\x1b[3;1H\x1b[M"), "1|2|4||5");
    shows(3, 5, &format!("{five}\x1b[2;4r\x1b[5;1H\x1b[M\n\n"), "1|2|3|4|5");
    let t = vt(3, 5, "\x1b[2;4r\x1b[?6h");
    assert_eq!(at(&t), (0, 1));
    let mut t = vt(3, 5, "\x1b[2;4r\x1b[?6h\x1b[9;1H");
    assert_eq!(at(&t), (0, 3));
    assert_eq!(reply(&mut t, "\x1b[6n"), "\x1b[3;1R");
    // Only what leaves the top of the screen is kept.
    let t = vt(3, 5, &format!("{five}\x1b[2;4r\x1b[4;1H\n\n"));
    assert_eq!(t.history.0.len(), 0);
    let t = vt(3, 2, five);
    assert_eq!(t.history.0.len(), 3);
}

#[test]
fn alternate_screen() {
    let mut t = vt(5, 2, "ab\x1b[?1049h");
    assert!(t.alternate());
    assert_eq!(screen(&t), "|");
    put(&mut t, "x\r\ny\r\nz\x1b[?1049l");
    assert_eq!((screen(&t), at(&t)), ("ab|".into(), (2, 0)));
    assert_eq!(t.history.0.len(), 0);
}

#[test]
fn styles() {
    let cell = |s: &str| vt(4, 1, &format!("{s}x")).line(0).cells()[0];
    let (i, rgb) = (COLOR_INDEX, COLOR_RGB);
    for (s, fg, bg, attr) in [
        ("\x1b[1;4;31m", i | 1, 0, BOLD | UNDERLINE),
        ("\x1b[2;7;9;44m", 0, i | 4, DIM | REVERSE | STRIKE),
        ("\x1b[1;2;22;3m", 0, 0, ITALIC),
        ("\x1b[4;24m\x1b[7;27m\x1b[9;29m", 0, 0, 0),
        ("\x1b[93;102m", i | 11, i | 10, 0),
        ("\x1b[38;5;200;48;5;17m", i | 200, i | 17, 0),
        ("\x1b[38;2;1;2;3;48;2;4;5;6m", rgb | 0x010203, rgb | 0x040506, 0),
        ("\x1b[38:2::1:2:3m", rgb | 0x010203, 0, 0),
        ("\x1b[38:2:1:2:3;1m", rgb | 0x010203, 0, BOLD),
        ("\x1b[38:5:9m", i | 9, 0, 0),
        ("\x1b[4:3;58:2::9:9:9;31m", i | 1, 0, UNDERLINE),
        ("\x1b[4m\x1b[4:0m", 0, 0, 0),
        ("\x1b[58;2;1;1;1;32m", i | 2, 0, 0),
        ("\x1b[31;1m\x1b[m", 0, 0, 0),
        ("\x1b[31m\x1b[39;49m", 0, 0, 0),
        ("\x1b[38;5m", 0, 0, 0),
        ("\x1b[>4;2m", 0, 0, 0),
        ("\x1b[?4m", 0, 0, 0),
    ] {
        let c = cell(s);
        assert_eq!((c.fg, c.bg, c.attr), (fg, bg, attr), "{s:?}");
    }
}

#[test]
fn answers() {
    let mut t = vt(80, 24, "\x1b[5;7H");
    for (q, a) in [
        ("\x1b[c", "\x1b[?62;22;52c"),
        ("\x1b[>c", "\x1b[>1;279;0c"),
        ("\x1b[5n", "\x1b[0n"),
        ("\x1b[6n", "\x1b[5;7R"),
        ("\x1b[?6n", "\x1b[?5;7R"),
        ("\x1b[>q", concat!("\x1bP>|pometerm ", env!("CARGO_PKG_VERSION"), "\x1b\\")),
        ("\x1b[?2026$p", "\x1b[?2026;2$y"),
        ("\x1b[?2004h\x1b[?2004$p", "\x1b[?2004;1$y"),
        ("\x1b[?12345$p", "\x1b[?12345;0$y"),
        ("\x1b[4$p", "\x1b[4;2$y"),
        ("\x1b[18t", "\x1b[8;24;80t"),
        ("\x1b[?u", "\x1b[?0u"),
        ("\x1b[>1u\x1b[?u", "\x1b[?1u"),
        ("\x1b[>31u\x1b[?u", "\x1b[?31u"),
        ("\x1b[<u\x1b[?u", "\x1b[?1u"),
        ("\x1b[=2;2u\x1b[?u", "\x1b[?3u"),
        ("\x1b[=1;3u\x1b[?u", "\x1b[?2u"),
        ("\x1b[?1049h\x1b[?u", "\x1b[?0u"), // a stack for each screen
        ("\x1b[?1049l\x1b[?u", "\x1b[?2u"),
        ("\x1b[<99u\x1b[?u", "\x1b[?0u"),
        ("\x1b]11;?\x07", "\x1b]11;rgb:0a0a/0808/1414\x1b\\"),
        ("\x1b]52;c;?\x07", ""),
        ("\x1bP$q q\x1b\\", "\x1bP1$r0 q\x1b\\"),
    ] {
        assert_eq!(reply(&mut t, q), a, "{q:?}");
    }
    for _ in 0..100000 {
        put(&mut t, "\x1b[c");
    }
    assert!(t.events.reply.len() < 70000);
}

#[test]
fn strings_and_modes() {
    let mut t = vt(20, 2, "\x1b]0;題名\x07a\x1b]2;two\x1b\\b\x1b_skip\x1b\\c\x1bPx\x1b\\d\x1b]8;;http://x/\x07e\x1b]8;;\x07");
    assert_eq!((screen(&t), t.title.as_str()), ("abcde|".into(), "two"));
    put(&mut t, "\x1b]52;c;5pel5pys\x07");
    assert_eq!(t.events.clipboard.take().unwrap(), "日本".as_bytes());
    assert!(!t.events.bell);
    put(&mut t, "\x1b]9;4;1\x07");
    assert!(!t.events.bell);
    put(&mut t, "\x07");
    assert!(std::mem::take(&mut t.events.bell));
    put(&mut t, "\x1b]777;notify;a;b\x07");
    assert!(t.events.bell);
    put(&mut t, "\x1b]0;broken\x1b[2Jx");
    assert_eq!(t.row_text(0).trim_end(), "     x");
    put(&mut t, "\x1b[?1h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[4 q\x1b[?25l");
    assert!(t.key_modes().cursor_app && t.mouse == 1002 && t.mouse_sgr && t.focus);
    assert_eq!((t.cursor().shape, t.cursor().visible), (4, false));
    put(&mut t, "\x1bc");
    assert!(!t.key_modes().cursor_app && t.mouse == 0 && t.cursor().visible);
    shows(8, 1, "\x1b(0lqk\x1b(Bq", "┌─┐q");
    shows(8, 1, "a\x1b[1\x18b\x1b[", "ab");
    // The end of a synchronized update stops the feeding there.
    let s = b"\x1b[?2026habc\x1b[?2026ldef";
    let mut t = vt(9, 1, "");
    let n = t.feed(s);
    assert_eq!((&s[n..], t.sync), (&b"def"[..], false));
}

#[test]
fn sizes() {
    // Shorter: blank lines below go first, then the top into the history.
    let mut t = vt(4, 4, "1\r\n2");
    t.resize(4, 2);
    assert_eq!((screen(&t), at(&t), t.history.0.len()), ("1|2".into(), (1, 1), 0));
    t.resize(4, 1);
    assert_eq!((screen(&t), t.history.0.len()), ("2".into(), 1));
    t.resize(4, 3);
    assert_eq!((screen(&t), at(&t), t.history.0.len()), ("1|2|".into(), (1, 1), 0));
    // Narrower and back: nothing is lost.
    let mut t = vt(6, 2, "日本語\r\nabcdef");
    t.resize(3, 2);
    t.check().unwrap();
    t.resize(6, 2);
    assert_eq!(screen(&t), "日本語|abcdef");
    // The main screen under the alternate one keeps its place.
    let mut t = vt(4, 4, "1\r\n2\r\n3\r\n4\x1b[?1049hvi");
    t.resize(4, 2);
    put(&mut t, "\x1b[?1049l");
    assert_eq!((screen(&t), at(&t)), ("3|4".into(), (1, 1)));
    let mut t = vt(4, 3, "か\u{3099}\r\n2\r\n3\r\n4");
    t.resize(4, 4);
    assert_eq!(screen(&t), "か\u{3099}|2|3|4");
    for (c, r) in [(0, 0), (1, 1), (100000, 100000), (2, 1), (80, 24)] {
        t.resize(c, r);
        put(&mut t, "日本語\x1b[99;99Hx\r\n\x1b[2;3r\x1b[L");
    }
}

#[test]
fn keys() {
    let legacy = KeyModes::default();
    let kitty = |f| KeyModes { kitty: f, cursor_app: false };
    let e = |k: &Key, m| String::from_utf8(encode(k, m)).unwrap();
    let with = |code, mods, kind| Key { code, mods, kind, ..Key::default() };
    for (k, m, want) in [
        (Key::new(UP, 0), legacy, "\x1b[A"),
        (Key::new(UP, 0), KeyModes { kitty: 0, cursor_app: true }, "\x1bOA"),
        (Key::new(UP, 0), KeyModes { kitty: 1, cursor_app: true }, "\x1b[A"),
        (Key::new(LEFT, ALT), KeyModes { kitty: 0, cursor_app: true }, "\x1b[1;3D"),
        (Key::new(DELETE, CTRL), legacy, "\x1b[3;5~"),
        (Key::new(F1, 0), legacy, "\x1bOP"),
        (Key::new(F1 + 4, 0), legacy, "\x1b[15~"),
        (Key::new(F1 + 5, 0), legacy, "\x1b[17~"),
        (Key::new(F1 + 9, 0), legacy, "\x1b[21~"),
        (Key::new(F1 + 10, 0), legacy, "\x1b[23~"),
        (Key::new(F1 + 11, SHIFT), legacy, "\x1b[24;2~"),
        (Key::new(ENTER, SHIFT), legacy, "\r"),
        (Key::new(ENTER, SHIFT), kitty(1), "\x1b[13;2u"),
        (Key::new(ENTER, 0), kitty(1), "\r"),
        (Key::new(ENTER, 0), kitty(8), "\x1b[13u"),
        (Key::new(ESC, 0), kitty(1), "\x1b[27u"),
        (Key::new('a' as u32, CTRL), kitty(1), "\x1b[97;5u"),
        (Key::new('a' as u32, CTRL | SHIFT), legacy, "\x01"),
        (Key::new('x' as u32, ALT), legacy, "\x1bx"),
        (Key::new('x' as u32, ALT | CTRL), legacy, "\x1b\x18"),
        (Key::new(BACKSPACE, ALT), legacy, "\x1b\x7f"),
        (Key::typed('A'), kitty(1), "A"),
        (Key::typed('A'), kitty(8), "\x1b[97;2u"),
        (Key::typed('A'), kitty(12), "\x1b[97:65;2u"),
        (Key::typed('a'), kitty(24), "\x1b[97;;97u"),
        (Key::typed('あ'), kitty(1), "あ"),
        (with(UP, 0, Kind::Repeat), kitty(3), "\x1b[1;1:2A"),
        (with(UP, 0, Kind::Release), kitty(3), "\x1b[1;1:3A"),
        (with(UP, 0, Kind::Release), kitty(1), ""),
        (with(ENTER, 0, Kind::Release), kitty(3), ""),
        (with(ENTER, 0, Kind::Release), kitty(11), "\x1b[13;1:3u"),
        (Key::new(57400, 0), legacy, "1"),
        (Key::new(57441, SHIFT), legacy, ""),
        (Key::raw("変換".as_bytes()), kitty(31), "変換"),
    ] {
        assert_eq!(e(&k, m), want, "{k:?} {m:?}");
    }
    let m = Mouse { button: 0, x: 4, y: 2, release: false };
    assert_eq!(encode_mouse(&m, 1000, true), b"\x1b[<0;5;3M");
    assert_eq!(encode_mouse(&m, 1000, false), b"\x1b[M %#");
    assert_eq!(encode_mouse(&m, 0, true), b"");
}

#[test]
fn input_goes_through_unchanged() {
    use term::input::*;
    // Bytes in, events, bytes out: the same for everything that an
    // xterm-like terminal sends, whole and byte by byte.
    let mut all: Vec<Vec<u8>> = (0u8..=0x7f).map(|b| vec![b]).collect();
    all.extend((0u8..=0x7f).filter(|b| !b"[O\x1b".contains(b)).map(|b| vec![0x1b, b]));
    all.extend((0x80u8..=0xff).map(|b| vec![b]));
    for m in 2..=16 {
        for c in "ABCDHFPQRS".chars() {
            all.push(format!("\x1b[1;{m}{c}").into_bytes());
        }
        for n in [2, 3, 5, 6, 15, 17, 18, 19, 20, 21, 23, 24] {
            all.push(format!("\x1b[{n};{m}~").into_bytes());
        }
    }
    for s in ["\x1b[A", "\x1b[D", "\x1b[H", "\x1b[Z", "\x1bOP", "\x1b[15~", "\x1b[24~", "\x1b[3~", "あ", "𠮷", "é", "か\u{3099}",
        "\x1b[57~", "\x1b[25~", "\x1b[1;5E", "\x1bあ", "\x1b\x1b[A", "\x1b[", "\x1bO"] {
        all.push(s.into());
    }
    for bytes in &all {
        for pieces in [1, bytes.len()] {
            let (mut p, mut ev) = (InputParser::default(), Vec::new());
            for c in bytes.chunks(pieces) {
                p.feed(c, &mut ev);
            }
            p.timeout(&mut ev);
            assert!(!p.waiting());
            let out: Vec<u8> = ev
                .iter()
                .flat_map(|e| match e {
                    Event::Key(k) => encode(k, KeyModes::default()),
                    e => panic!("{bytes:x?}: {e:?}"),
                })
                .collect();
            assert_eq!(&out, bytes, "{ev:?}");
        }
    }
}

#[test]
fn input_events() {
    use term::input::*;
    let read = |s: &str| {
        let (mut p, mut ev) = (InputParser::default(), Vec::new());
        p.feed(s.as_bytes(), &mut ev);
        ev
    };
    let one = |s| match read(s).as_slice() {
        [Event::Key(k)] => k.clone(),
        e => panic!("{e:?}"),
    };
    assert_eq!(one("\x1b[13;2u"), Key::new(ENTER, SHIFT));
    assert_eq!(one("\x1b[27;2;13~"), Key::new(ENTER, SHIFT));
    assert_eq!(one("\x1b[94;5u").control(), Some(0x1e));
    assert_eq!(one("\x1b[54:94;6u").control(), Some(0x1e));
    assert_eq!(one("\x1b[54;5u").control(), Some(0x1e));
    assert_eq!(one("\x1e").control(), Some(0x1e));
    assert_eq!(one("\x1b[97;1:3u").kind, Kind::Release);
    assert_eq!(one("\x1b[97:65;2u").text, b"A");
    assert_eq!(one("\x1b[[A"), Key::new(F1, 0));
    assert_eq!(one("\x1b[11~"), Key::new(F1, 0));
    assert_eq!(read("\x1b[?1u\x1b[?62;4c"), []);
    assert_eq!(read("\x1b[I\x1b[O"), [Event::Focus(true), Event::Focus(false)]);
    assert_eq!(read("\x1b[<65;10;4M"), [Event::Mouse(Mouse { button: 65, x: 9, y: 3, release: false })]);
    assert_eq!(read("\x1b[200~a\x1b[A\nb\x1b[201~"), [Event::Paste { data: b"a\x1b[A\nb".to_vec(), begin: true, end: true }]);
    let (mut p, mut ev) = (InputParser::default(), Vec::new());
    for b in b"\x1b[200~xy\x1b[20z\x1b[201~q" {
        p.feed(&[*b], &mut ev);
    }
    let mut text = Vec::new();
    let mut ends = 0;
    for e in &ev[..ev.len() - 1] {
        let Event::Paste { data, end, .. } = e else { panic!("{e:?}") };
        text.extend(data);
        ends += *end as u32;
    }
    assert_eq!((text.as_slice(), ends), (&b"xy\x1b[20z"[..], 1));
    assert_eq!(ev.last(), Some(&Event::Key(Key::typed('q'))));
}
