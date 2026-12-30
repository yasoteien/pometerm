// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 yasoteien
//! Random output, sizes and input: nothing may panic, and what must hold
//! holds after each piece. POMETERM_RANDOM = number of rounds.
use term::input::InputParser;
use term::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }
}

/// Keeps a few lines, clusters by value.
#[derive(Default)]
struct Few(Vec<(Vec<Cell>, bool, Vec<Cluster>)>);
impl History for Few {
    fn push(&mut self, line: &[Cell], wrapped: bool, clusters: &[Cluster]) {
        let k = line.iter().filter_map(|c| c.cluster()).map(|i| clusters[i]).collect();
        self.0.push((line.to_vec(), wrapped, k));
        if self.0.len() > 50 {
            self.0.remove(0);
        }
    }
    fn pop(&mut self, line: &mut Vec<Cell>, add: &mut dyn FnMut(Cluster) -> u32) -> Option<bool> {
        let (mut cells, wrapped, k) = self.0.pop()?;
        let mut k = k.into_iter();
        for c in cells.iter_mut().filter(|c| c.cluster().is_some()) {
            c.ch = CLUSTER | add(k.next().unwrap());
        }
        *line = cells;
        Some(wrapped)
    }
    fn clear(&mut self) {
        self.0.clear();
    }
}

fn piece(r: &mut Rng, out: &mut Vec<u8>) {
    const TEXT: &[&str] = &[
        "a", "hello ", "日", "本語テスト", "\u{3099}", "\u{301}", "👨\u{200d}👩", "\u{200d}", "\u{fe0f}", "⚠", "🇯", "👍🏽", "\u{20e3}", "ｶ",
        "\r", "\n", "\r\n", "\t", "\x08", "\x07", "\x0e", "\x0f", "\x1b7", "\x1b8", "\x1bM", "\x1bD", "\x1bE", "\x1bH", "\x1bc", "\x1b(0", "\x1b(B",
        "\x1b#8", "\x18", "\x1b]0;t\x07", "\x1b]52;c;QUJD\x1b\\", "\x1bP$q q\x1b\\", "\x1b_x\x1b\\", "\u{9b}", "\u{10ffff}", "\u{1100}\u{1161}",
    ];
    match r.below(10) {
        0..=3 => out.extend(TEXT[r.below(TEXT.len())].bytes()),
        4..=7 => {
            out.extend(b"\x1b[");
            if r.below(4) == 0 {
                out.push(b"?><="[r.below(4)]);
            }
            for i in 0..r.below(5) {
                if i > 0 {
                    out.push(b";;;:"[r.below(4)]);
                }
                let n = match r.below(8) {
                    0 => 0,
                    1 => 99999999,
                    2 => [1, 3, 4, 6, 7, 20, 25, 38, 47, 48, 1000, 1006, 1047, 1048, 1049, 2004, 2026][r.below(17)],
                    3 => r.below(300),
                    _ => r.below(12),
                };
                out.extend(n.to_string().bytes());
            }
            if r.below(12) == 0 {
                out.push(b" !$\""[r.below(4)]);
            }
            const FINAL: &[u8] = b"@ABCDEFGHIJKLMPSTXZ`abcdefghlmnpqrstu";
            out.push(FINAL[r.below(FINAL.len())]);
        }
        8 => out.extend((0..r.below(6)).map(|_| r.next() as u8).collect::<Vec<_>>()),
        _ => out.push(r.next() as u8),
    }
}

#[test]
fn random_output() {
    let rounds: u64 = std::env::var("POMETERM_RANDOM").ok().and_then(|s| s.parse().ok()).unwrap_or(300);
    let mut total = 0usize;
    for seed in 1..=rounds {
        let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut vt = Vt::new(2 + r.below(40), 1 + r.below(12), Few::default());
        let (mut input, mut ev) = (InputParser::default(), Vec::new());
        for step in 0..400 {
            let mut data = Vec::new();
            for _ in 0..1 + r.below(8) {
                piece(&mut r, &mut data);
            }
            total += data.len();
            let mut at = 0;
            while at < data.len() {
                let n = 1 + r.below(data.len() - at);
                at += vt.feed(&data[at..at + n]);
            }
            if r.below(40) == 0 {
                vt.resize(1 + r.below(60), r.below(20));
            }
            if let Err(e) = vt.check() {
                panic!("seed {seed} step {step}: {e} after {:?}", String::from_utf8_lossy(&data));
            }
            for y in 0..vt.rows() {
                vt.row_text(y);
            }
            vt.events = Default::default();
            input.feed(&data, &mut ev);
            if r.below(3) == 0 {
                input.timeout(&mut ev);
            }
            for e in ev.drain(..) {
                if let input::Event::Key(k) = e {
                    for kitty in [0, 1, 3, 31] {
                        keys::encode(&k, KeyModes { kitty, cursor_app: false });
                    }
                }
            }
        }
    }
    println!("{rounds} rounds, {total} bytes");
}
