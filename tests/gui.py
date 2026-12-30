# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""The front on the console itself: screen, keys, Japanese, wallpaper, lending
the screen. As root on a machine with a display to spare: vm/run.sh, or the
Pomera (pomera/run.sh).
gui.py [name of a case ...]   POMETERM_TEST_OUT: a directory for pictures"""
import random, re, select, shutil, subprocess
from console import *

VT = int(os.environ.get("POMETERM_TEST_VT", "7"))
OUT = os.environ.get("POMETERM_TEST_OUT")
COUNT = int(os.environ.get("COUNT", "10000"))
GAP = float(os.environ.get("GAP", "0.004"))
#: The keys go through a program that remaps them (keyd): read what it gives.
VIA = os.environ.get("POMETERM_TEST_VIA")
JAPANESE_KEYS = KEYS is JP


class Session:
    """pometerm on a console, and the keyboards."""

    def __init__(self, *args, config=None, before=None, **env):
        self.p = Place(os.environ.get("POMETERM_TEST_USER"), os.environ.get("POMETERM_TEST_DIR"))
        if config:
            self.p.file(".config/pometerm/config", config)
        if before:
            before(self.p)
        self.k = Keyboard("pometerm test keys")
        # As the second device of the Pomera, with the power key.
        self.k2 = Keyboard("pometerm test more", [54, ALT, 116])
        only = VIA.replace("+", ",") if VIA else "pometerm test keys,pometerm test more"
        self.env = {"POMETERM_KEYBOARD": only, **{k: v for k, v in os.environ.items() if k == "POMETERM_LOSE"}, **env}
        activate(VT)
        time.sleep(0.1)
        self.before = planes(), tty_state(VT)
        self.start("-S", "a", *args)

    def start(self, *args):
        self.pid = self.p.start(VT, BIN, *args, **self.env)
        until(self.shown, 15, "the screen")

    def shown(self):
        now = planes()
        check(ended(self.pid, 0) is None, "it ended: " + self.console_text())
        return len(now) == 2 and now != self.before[0]

    def console_text(self):
        text = open(f"/dev/vcs{VT}", encoding="utf-8", errors="replace").read()
        return " / ".join(l for l in re.split(r"\s{2,}", text) if l.strip())[-300:]

    def sink(self, name, *opts):
        path = self.p.file(name)
        self.k.type(f"{sys.executable} {SINK} {path} {' '.join(opts)}\r")
        until(lambda: os.path.exists(path), 10, "the program that writes keys down")
        time.sleep(0.2)
        return path

    def got(self, path, size, seconds=10):
        """The file, once it has this many bytes (or does not grow)."""
        have, end = -1, time.time() + seconds
        while have < size and time.time() < end:
            n = os.path.getsize(path)
            if n > have:
                have, end = n, time.time() + seconds
            time.sleep(0.01)
        time.sleep(0.05)
        return read(path)

    def menu(self, code, *held):
        self.k.tap(MENU)
        time.sleep(0.02)
        self.k.tap(code, *held)
        time.sleep(0.03)

    def with_menu(self, code):
        self.k.tap(code, MENU)
        time.sleep(0.03)

    def shot(self, name):
        if OUT:
            time.sleep(0.15)
            shot(os.path.join(OUT, name + ".png"))

    def log(self, stage):
        """The numbers and times of a stage in all the files."""
        files = [os.path.join(self.p.logs, f) for f in os.listdir(self.p.logs)]
        return [tuple(map(int, l.split()[1:])) for f in files for l in open(f) if l.startswith(f"{stage} ")]

    def restored(self, seconds=3):
        """The console is as it was."""
        until(lambda: planes() == self.before[0], seconds, "the old picture")
        now = tty_state(VT)
        check(now == self.before[1], f"the console was {self.before[1]} and is {now}")

    def leave(self):
        self.k.tap(KEYS["d"][0], MENU)
        check(ended(self.pid) == 0, "did not leave")

    def close(self):
        self.p.close()
        self.k.close()
        self.k2.close()


def c_come_and_go():
    s = Session()
    try:
        f = s.sink("f")
        times = []
        for i in range(20):
            s.leave()
            s.restored()
            begun = time.time()
            s.start("-r", "a")
            times.append(time.time() - begun)
            s.k.type("x")
        check(s.got(f, 20) == b"x" * 20, f"keys after coming back: {read(f)}")
        s.shot("back")
        print(f"    20 times; on the screen after {sorted(times)[10] * 1000:.0f} ms, longest {max(times) * 1000:.0f} ms")
    finally:
        s.close()


def c_show():
    """A screen with text, a tab and the line of keys, for ten seconds: for a
    camera, and as a file."""
    s = Session()
    try:
        s.menu(KEYS["c"][0])
        time.sleep(1)
        s.k.type("ls -l --color /usr\r")
        time.sleep(1)
        s.k.tap(MENU)
        s.shot("show")
        time.sleep(10)
    finally:
        s.close()


def c_ends():
    """Whatever ends it: the console comes back, the session stays."""
    s = Session()
    try:
        f = s.sink("f")
        for n, sig in enumerate((signal.SIGTERM, signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGKILL, signal.SIGSEGV, signal.SIGABRT), 1):
            s.k.type("a")
            s.got(f, n)
            os.kill(s.pid, sig)
            if sig == signal.SIGSEGV:
                time.sleep(0.1)
                os.kill(s.pid, sig)  # the first one only ends the handler of Rust
            status = ended(s.pid)
            asked = sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT, signal.SIGQUIT)
            check(status is not None and (status == 0) == asked, f"{sig}: status {status}")
            if asked:
                s.restored()
            else:
                until(lambda: planes() == s.before[0], 3, f"{sig}: the old picture")
                now, was = tty_state(VT), s.before[1]
                check((now[0], now[2]) == (was[0], was[2]), f"{sig}: {now}")
                # The kernel finds out that nobody is there to be asked.
                activate(VT + 1), activate(VT)
                check(tty_state(VT)[1] == was[1], f"{sig}: the console is not switched freely")
                subprocess.run(["stty", "sane"], stdin=open(f"/dev/tty{VT}"))
            # The keyboard types on the console again.
            fd = os.open(f"/dev/tty{VT}", os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
            s.k.type("ok\r")
            text = until(lambda: os.read(fd, 100) if select.select([fd], [], [], 0)[0] else b"", 2, f"{sig}: keys on the console")
            os.close(fd)
            check(text == b"ok\n", f"{sig}: {text}")
            s.before = planes(), tty_state(VT)
            s.start("-r", "a")
        s.k.type("z")
        check(s.got(f, 8) == b"a" * 7 + b"z", f"{read(f)}")
        print("    7 signals")
    finally:
        s.close()


def c_panic():
    """A mistake in the program itself: the console comes back. (Needs a build
    with the feature "fault".)"""
    s = Session(POMETERM_PANIC="1")
    try:
        f = s.sink("f")
        s.k.type("a")
        s.got(f, 1)
        s.with_menu(KEYS["b"][0])
        check(ended(s.pid) not in (0, None), "it goes on")
        s.restored()
        s.start("-r", "a")
        s.k.type("b")
        check(s.got(f, 2) == b"ab", f"{read(f)}")
    finally:
        s.close()


def c_early():
    """Keys from the moment on when it is started, and while another program
    gives the screen back."""
    # A shell has the console open before.
    keep = os.open(f"/dev/tty{VT}", os.O_RDWR | os.O_NOCTTY)
    for i in range(10):
        s = Session.__new__(Session)
        original = Session.shown
        try:
            # No waiting for the screen: type at once.
            Session.shown = lambda self: True
            s.__init__()
            Session.shown = original
            text = f"echo {'abcdefghij' * 3}{i} > out\r"
            time.sleep(i * 0.02)
            s.k.type(text, gap=0.01 if i % 2 else 0.004)
            until(lambda: read(s.p.file("out")), 8, f"{i}: the command")
            check(read(s.p.file("out")) == text[5:-7].encode() + b"\n", f"{i}: {read(s.p.file('out'))}")
        finally:
            Session.shown = original
            s.close()
    os.close(keep)
    print("    10 times, typed from 0 to 180 ms after the start")


def c_dropped():
    """The kernel throws events away because nobody reads them: nothing stays
    pressed, and it is told."""
    s = Session()
    try:
        f = s.sink("f")
        s.k.key(KEYS["a"][0], 1)
        s.k.key(CTRL, 1)
        time.sleep(0.1)
        os.kill(s.pid, signal.SIGSTOP)
        for _ in range(300):
            s.k.tap(KEYS["b"][0])
        s.k.key(KEYS["a"][0], 0)
        s.k.key(CTRL, 0)
        os.kill(s.pid, signal.SIGCONT)
        time.sleep(0.5)
        before = read(f)
        time.sleep(0.7)
        check(read(f) == before, "a key stayed down")
        s.k.type("xyz")
        time.sleep(0.2)
        dropped = len(s.log(7))
        print(f"    {len(before)} of 301 arrived, told {dropped} times")
        check(read(f)[len(before):] == b"xyz" and dropped > 0, f"{read(f)[len(before):]}")
    finally:
        s.close()


def c_keys():
    """Every key that a program can get, alone and with others."""
    s = Session()
    try:
        f = s.sink("f")
        want = b""

        def tap(code, bytes_, *held):
            nonlocal want
            for h in held:
                (s.k2 if h in (54, ALT) else s.k).key(h, 1)
                time.sleep(0.004)
            s.k.tap(code)
            time.sleep(0.004)
            for h in held:
                (s.k2 if h in (54, ALT) else s.k).key(h, 0)
                time.sleep(0.004)
            want += bytes_ + b"~"
            s.k.type("~")

        for c, (code, shift) in KEYS.items():
            for with_shift in ([SHIFT], [54]) if shift else ([],):
                tap(code, c.encode(), *with_shift)
        for c in "abcdefghijklmnopqrstuvwxyz":
            tap(KEYS[c][0], bytes([ord(c) & 31]), CTRL)
            tap(KEYS[c][0], b"\x1b" + c.encode(), ALT)
            tap(KEYS[c][0], b"\x1b" + c.upper().encode(), ALT, SHIFT)
            tap(KEYS[c][0], b"\x1b" + bytes([ord(c) & 31]), CTRL, ALT)
        for c, b in ((" ", 0), ("[", 27), ("\\", 28), ("]", 29), ("/", 31)):
            tap(KEYS[c][0], bytes([b]), CTRL)
        for c in "0123456789.,;/-[]\\":
            tap(KEYS[c][0], b"\x1b" + c.encode(), ALT)
        tap(KEYS["_"][0], b"\x1f", CTRL, SHIFT)
        for code, last in ((UP, "A"), (DOWN, "B"), (RIGHT, "C"), (LEFT, "D"), (102, "H"), (107, "F")):
            tap(code, f"\x1b[{last}".encode())
            for held, n in (((SHIFT,), 2), ((ALT,), 3), ((CTRL,), 5), ((CTRL, SHIFT), 6)):
                tap(code, f"\x1b[1;{n}{last}".encode(), *held)
        for code, n in ((110, 2), (111, 3), (104, 5), (109, 6)):
            tap(code, f"\x1b[{n}~".encode())
            tap(code, f"\x1b[{n};5~".encode(), CTRL)
        for i, (n, last) in enumerate([("1", c) for c in "PQRS"] + [(str(n), "~") for n in (15, 17, 18, 19, 20, 21)]):
            tap(F1 + i, (f"\x1bO{last}" if i < 4 else f"\x1b[{n}~").encode())
            tap(F1 + i, f"\x1b[{n};5{last}".encode(), CTRL)
        tap(TAB, b"\x1b[Z", SHIFT)
        tap(BS, b"\x08", CTRL)
        tap(BS, b"\x1b\x7f", ALT)
        tap(ENTER, b"\x1b\r", ALT)
        got = s.got(f, len(want), 3)
        # "~" also ends some of the keys: compare it all, tell the first place.
        if got != want:
            at = next((i for i, (a, b) in enumerate(zip(want, got)) if a != b), min(len(want), len(got)))
            raise Fail(f"at {at}: wanted {want[max(0, at - 20):at + 20]}, got {got[max(0, at - 20):at + 20]}")
        print(f"    {len(want)} bytes of {len(KEYS) + 26 * 4 + 80} or so different keys, all as they should be")
    finally:
        s.close()


# C-g is a key like the others here: as the key that interrupts, it makes emacs
# throw away the keys that wait, on every terminal (seen with script -I: all of
# them had been sent).
EMACS = """(setq inhibit-startup-screen t ring-bell-function 'ignore)
(set-quit-char 28)
(defun lg () (interactive)
  (let ((s (key-description (this-command-keys-vector))))
    (write-region (concat s "\\n") nil (getenv "KEYS") t 'quiet)))
(let ((m (make-sparse-keymap)) (e (make-sparse-keymap)))
  (define-key m [t] 'lg) (define-key e [t] 'lg) (define-key m "\\e" e)
  ;; Function keys begin with these.
  (define-key e "O" (make-sparse-keymap)) (define-key e "[" (make-sparse-keymap))
  (setq minor-mode-map-alist nil minor-mode-overriding-map-alist nil emulation-mode-map-alists nil)
  (use-local-map nil) (use-global-map m))
(write-region "" nil (getenv "KEYS"))
"""


def c_emacs():
    """emacs gets every key by its name, also with Japanese input on."""
    s = Session()
    try:
        el = s.p.file("k.el", EMACS)
        for ime in (False, True):
            keys = s.p.file(f"keys{ime}")
            s.k.type(f"KEYS={keys} emacs -nw -Q -l {el}\r")
            until(lambda: os.path.exists(keys), 60, "emacs")
            time.sleep(1)
            if ime:
                ime_on(s)
            want = []

            def tap(name, code, *held):
                for h in held:
                    (s.k2 if h == ALT else s.k).key(h, 1)
                    time.sleep(0.004)
                s.k.tap(code)
                time.sleep(0.004)
                for h in held:
                    (s.k2 if h == ALT else s.k).key(h, 0)
                    time.sleep(0.004)
                want.append(name)
                time.sleep(0.01)

            names = {"i": "TAB", "m": "RET", "[": "ESC"}
            for c in "abcdefghijklmnopqrstuvwxyz":
                tap(names.get(c, "C-" + c), KEYS[c][0], CTRL)
                tap(f"M-{c}", KEYS[c][0], ALT)
                tap({"m": "M-RET"}.get(c, f"C-M-{c}"), KEYS[c][0], CTRL, ALT)
            tap("C-@", KEYS[" "][0], CTRL)
            tap("C-_", KEYS["/"][0], CTRL)
            tap("C-]", KEYS["]"][0], CTRL)
            for c in "0123456789.,;/\\":
                tap(f"M-{c}", KEYS[c][0], ALT)
            for c in "<>%":
                tap(f"M-{c}", KEYS[c][0], ALT, SHIFT)
            for name, code in (("up", UP), ("down", DOWN), ("right", RIGHT), ("left", LEFT), ("home", 102), ("end", 107), ("prior", 104), ("next", 109)):
                tap(f"<{name}>", code)
                tap(f"C-<{name}>", code, CTRL)
                tap(f"M-<{name}>", code, ALT)
                tap(f"S-<{name}>", code, SHIFT)
            for i in range(10):
                tap(f"<f{i + 1}>", F1 + i)
                tap(f"<f{i + 25}>", F1 + i, CTRL)  # its name on a terminal
            tap("RET", ENTER)
            tap("DEL", BS)
            tap("TAB", TAB)
            try:
                until(lambda: len(read(keys).split(b"\n")) > len(want), 20)
            except Fail:
                pass
            got = read(keys).decode().split("\n")[:-1]
            bad = [(a, b) for a, b in zip(want, got) if a != b]
            print(f"    Japanese {'on' if ime else 'off'}: {len(want)} keys, {len(got)} got, {len(bad)} differ")
            check(want == got, f"{bad[:8]} {got[len(want):][:8]}")
            s.shot(f"emacs_{ime}")
            if not ime:
                subprocess.run(["pkill", "-9", "-f", el])
                s.menu(KEYS["c"][0])
                time.sleep(0.6)
    finally:
        s.close()


def c_many_switching():
    """Tabs are switched and the UI leaves and comes back all the time: each
    key arrives in the tab meant."""
    s = Session()
    try:
        files = [s.sink("w0")]
        for i in (1, 2):
            s.menu(KEYS["c"][0])
            time.sleep(0.6)
            files.append(s.sink(f"w{i}", "flood" if i == 2 else ""))
        want, at = ["", "", ""], 2
        r = random.Random(4)
        left = 0
        for i in range(COUNT // 8):
            text = f"{i:04x}" + "".join(r.choice("ghijklmnopqrstuvwxyz") for _ in range(4))
            strokes(s, text, "tapped", GAP)
            want[at] += text
            if i % 100 == 99:
                s.k.tap(KEYS["d"][0], MENU)
                check(ended(s.pid) == 0, "did not leave")
                s.start("-r", "a")
                left += 1
                continue
            how = i % 3
            if how == 0:
                s.k.tap(RIGHT, MENU)
                at = (at + 1) % 3
            elif how == 1:
                s.k.tap(MENU), s.k.tap(F1 + i % 2)
                at = i % 2
            else:
                s.k.tap(MENU), s.k.tap(KEYS["3"][0])
                at = 2
        got = [s.got(f, len(w), 20).decode("latin-1") for f, w in zip(files, want)]
        print(f"    {sum(map(len, want))} keys, {COUNT // 8 - left} switches, {left} times left and back; {[len(g) for g in got]} arrived of {[len(w) for w in want]}")
        check(got == want, "keys went wrong")
    finally:
        s.close()


def c_menu():
    s = Session()
    try:
        files = [s.sink("w1")]
        s.menu(KEYS["c"][0])
        time.sleep(0.5)
        files.append(s.sink("w2"))
        s.with_menu(KEYS["c"][0])
        time.sleep(0.5)
        files.append(s.sink("w3"))
        want = [b"", b"", b""]

        def go(how, to):
            how()
            c = chr(97 + sum(map(len, want)) % 26)
            s.k.type(c)
            want[to] += c.encode()

        for r in range(3):
            go(lambda: s.menu(F1), 0)
            go(lambda: s.with_menu(F1 + 1), 1)
            go(lambda: s.with_menu(RIGHT), 2)
            go(lambda: s.menu(RIGHT), 0)
            go(lambda: s.menu(LEFT), 2)
            go(lambda: s.with_menu(TAB), 0)
            go(lambda: s.menu(KEYS["n"][0]), 1)
            go(lambda: s.menu(KEYS["p"][0]), 0)
            go(lambda: s.menu(KEYS["3"][0]), 2)
            go(lambda: s.menu(KEYS["7"][0]), 2)  # there is none
            go(lambda: (s.k.tap(MENU), s.k.tap(MENU)), 2)  # off again
            go(lambda: (s.k.tap(MENU), s.k.tap(ESC)), 2)
            # Held, with Shift alone: no command, and nothing for the program.
            go(lambda: (s.k.key(MENU, 1), s.k.tap(SHIFT), s.k.key(MENU, 0), s.k.tap(ESC)), 2)
            # Typed over both ends of the menu key.
            x = KEYS["x"][0]
            for code, value in ((x, 1), (MENU, 1), (x, 0), (F1, 1), (MENU, 0), (F1, 0)):
                s.k.key(code, value)
            want[2] += b"x"
            go(lambda: None, 0)
        # A command with a key that stays down: nothing of it is typed.
        n = KEYS["n"][0]
        s.k.key(MENU, 1), s.k.key(n, 1), time.sleep(0.6), s.k.key(MENU, 0), time.sleep(0.3), s.k.key(n, 0)
        go(lambda: None, 1)
        s.k.tap(MENU), time.sleep(0.05), s.k.key(n, 1), time.sleep(0.6), s.k.key(n, 0)
        go(lambda: None, 2)
        got = [s.got(f, len(w)) for f, w in zip(files, want)]
        check(got == want, f"wanted {want}, got {got}")
        s.k.tap(MENU)
        s.shot("menu")
        s.k.tap(KEYS["?"][0], SHIFT)
        s.shot("help")
        s.k.tap(ESC)
        s.menu(KEYS["a"][0], SHIFT)
        s.k.type("\x7f" * 8 + "abc\r")
        s.shot("renamed")
        s.menu(KEYS["k"][0])
        s.k.type("y")
        until(lambda: "タブ 2" in s.p.run("-ls"), 3, "a window less")
        print(f"    {sum(map(len, want))} keys, each in the window meant")
    finally:
        s.close()


def c_held():
    """A key that is held comes again and again, and stops at once."""
    s = Session()
    try:
        f = s.sink("f")
        for code, other in ((KEYS["a"][0], None), (KEYS["b"][0], KEYS["c"][0]), (KEYS["d"][0], SHIFT)):
            before = len(read(f))
            s.k.key(code, 1)
            time.sleep(1.0)
            if other:
                s.k.key(other, 1)
                time.sleep(0.05)
            s.k.key(code, 0)
            if other:
                s.k.key(other, 0)
            time.sleep(0.4)
            n = len(read(f)) - before
            print(f"    held 1 s: {n} times")
            check(18 <= n <= 28, "not about 24")
            time.sleep(0.5)
            check(len(read(f)) == before + n, "goes on after it was let go")
        # Let go while another console is shown.
        before = len(read(f))
        s.k.key(KEYS["e"][0], 1)
        time.sleep(0.1)
        activate(VT + 1)
        s.k.key(KEYS["e"][0], 0)
        time.sleep(0.5)
        activate(VT)
        time.sleep(0.6)
        n = len(read(f)) - before
        check(n == 1, f"held over a switch of the console: {n} times")
    finally:
        s.close()


def strokes(s, text, how, gap):
    """Types it, in one of the ways."""
    k = s.k
    if how == "rolled":  # the next one goes down before this one is up
        down = None
        for c in text:
            code = KEYS[c][0]
            if down == code:
                k.key(down, 0)
            k.key(code, 1)
            if down not in (None, code):
                k.key(down, 0)
            down = code
            time.sleep(gap)
        k.key(down, 0)
        return
    for c in text:
        k.tap(KEYS[c][0], *([SHIFT] if KEYS[c][1] else []))
        time.sleep(gap)


def many(name, how="tapped", flood="", load=lambda s: []):
    """Many keys under a load: none is lost, doubled or out of its place."""
    s = Session()
    busy = []
    try:
        f = s.sink("f", flood)
        busy = load(s)
        r = random.Random(1)
        # Numbers between letters: what was lost can be told by its place.
        text = "".join(f"{i:04x}" + "".join(r.choice("ghijklmnopqrstuvwxyz") for _ in range(4)) for i in range(COUNT // 8))
        begun = time.time()
        strokes(s, text, how, GAP)
        spent = time.time() - begun
        got = s.got(f, len(text), 20).decode("latin-1")
        if got != text:
            at = next((i for i, (a, b) in enumerate(zip(text, got)) if a != b), min(len(text), len(got)))
            print(f"    first difference at {at}: {text[max(0, at - 5):at + 10]!r} {got[max(0, at - 5):at + 10]!r}")
        stats = s.p.run("--stats", "a").split("\n")[:2]
        dropped = len(s.log(7))
        s.leave()
        remark = re.search("# (.*)", read(s.p.logs + "/log.screen").decode())
        print(f"    {name}: {len(text)} sent in {spent:.0f} s, {len(got)} got, SYN_DROPPED {dropped}; {', '.join(stats)}; {remark and remark[1]}")
        check(got == text and dropped == 0, "keys went wrong")
    finally:
        for b in busy:
            b.kill()
            subprocess.run(["pkill", "-9", "-P", str(b.pid)])
        s.close()


def spin(s):
    return [subprocess.Popen(["sh", "-c", "while :; do :; done"]) for _ in range(os.sysconf("SC_NPROCESSORS_ONLN"))]


def disk(s):
    f = s.p.file("big")
    return [subprocess.Popen(["sh", "-c", f"while :; do dd if=/dev/zero of={f} bs=1M count=40 conv=fsync 2>/dev/null; done"])]


def c_many_quiet():
    many("nothing else")


def c_many_rolled():
    many("rolled", how="rolled")


def c_many_output():
    many("much output", flood="flood")


def c_many_cpu():
    many("all CPUs busy", load=spin)


def c_many_disk():
    many("writing files", load=disk)


def c_many_all():
    many("everything at once, rolled", how="rolled", flood="flood", load=lambda s: spin(s) + disk(s))


KANA = {"nihongo": "にほんご", "kyouhaiitenki": "きょうはいいてんき", "pomera": "ぽめら", "gakkou": "がっこう", "sakura": "さくら"}


def ime_on(s):
    s.k.tap(JAPANESE)
    time.sleep(float(os.environ.get("IME_WAIT", "1.5")))


def c_japanese(load=lambda s: [], flood=""):
    """Text that is committed as it was typed: every key counts."""
    s = Session()
    busy = []
    try:
        f = s.sink("f", flood)
        ime_on(s)
        busy = load(s)
        rounds = int(os.environ.get("ROUNDS", "100"))
        want = ""
        words = list(KANA.items())
        for i in range(rounds):
            keys, kana = words[i % len(words)]
            strokes(s, keys, "rolled" if i % 2 else "tapped", GAP)
            if i == 3:
                time.sleep(0.2)
                s.shot("preedit")
            s.k.tap(ENTER)
            # Between two texts these are for the program.
            s.k.tap(KEYS["f"][0], CTRL)
            s.k.tap(KEYS[" "][0], CTRL)
            want += kana + "\x06\0"
        got = s.got(f, len(want.encode()), 25).decode()
        read_, given, sent = (len(s.log(n)) for n in (1, 2, 3))
        print(f"    {rounds} texts, {len(want)} characters wanted, {len(got)} got; keys read {read_}, to the input method {given}, sent on {sent}")
        check(got == want, f"{want[:60]!r} / {got[:60]!r}")
    finally:
        for b in busy:
            b.kill()
            subprocess.run(["pkill", "-9", "-P", str(b.pid)])
        s.close()


def c_japanese_all():
    c_japanese(load=lambda s: spin(s) + disk(s), flood="flood")


def c_conversion():
    """Conversions, from the first one on, with keys that are typed on while
    it works."""
    s = Session()
    try:
        f = s.sink("f")
        ime_on(s)
        rounds = int(os.environ.get("ROUNDS", "100"))
        for i in range(rounds):
            before = len(read(f))
            strokes(s, list(KANA)[i % len(KANA)], "tapped", GAP)
            s.k.tap(SPACE)
            if i % 2:
                strokes(s, "a", "tapped", 0)  # commits, and begins the next text
            s.k.tap(ENTER)
            s.k.tap(KEYS["f"][0], CTRL)
            until(lambda: read(f)[before:].endswith(b"\x06"), 25, f"round {i}")
            got = read(f)[before:].decode()[:-1]
            check(got and "\r" not in got and (not i % 2 or got.endswith("あ")), f"{i}: {got!r}")
        strokes(s, "kanji", "tapped", 0.01)
        s.k.tap(SPACE), time.sleep(0.3), s.k.tap(SPACE)
        time.sleep(0.4)
        s.shot("candidates")
        for _ in range(10):
            s.k.tap(SPACE)
            time.sleep(0.05)
        s.shot("candidates_2")
        s.k.tap(ENTER)
        print(f"    {rounds} conversions; {read(f).decode()[:40]!r}")
    finally:
        s.close()


def c_input_method_fails():
    """It dies, is slow or is not there: every key still arrives. (Needs a
    build with the feature "fault".)"""
    lib = "$(realpath $(ls -d /usr/lib/*/libuim.so.8))"
    for how, keys, want in (("dies", "ka#bc", "か#bc"), ("slow", "%ka", "％か"), ("missing", "abc", "abc")):
        missing = how == "missing"
        if missing:
            subprocess.run(f"mount --bind /dev/null {lib}", shell=True, check=True)
        s = None
        try:
            s = Session(**({} if missing else {"POMETERM_IME_FAULT": "1"}))
            f = s.sink("f")
            ime_on(s)
            s.shot(f"input_method_{how}")
            strokes(s, keys, "tapped", 0.002)
            if how == "slow":
                s.k.tap(ENTER)
            got = s.got(f, len(want.encode()), 6).decode()
            print(f"    {how}: {got!r}")
            check(got == want, f"{how}: wanted {want!r}")
            if how == "dies":
                # And it comes again when it is asked for.
                ime_on(s)
                strokes(s, "ka", "tapped", 0.002)
                s.k.tap(ENTER)
                check(s.got(f, len((want + "か").encode()), 6).decode() == want + "か", f"{read(f).decode()!r}")
        finally:
            if missing:
                subprocess.run(f"umount {lib}", shell=True)
            if s:
                s.close()


def children(pid):
    out = []
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            if int(open(f"/proc/{p}/stat").read().rsplit(")", 1)[1].split()[1]) == pid:
                out.append(int(p))
        except OSError:
            pass
    return out


def c_other_console():
    """Ctrl+Alt+F and back, while keys are typed."""
    s = Session()
    fd = os.open(f"/dev/tty{VT + 1}", os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    termios.tcflush(fd, termios.TCIFLUSH)  # keys of other cases
    try:
        f = s.sink("f")
        for i in range(20):
            s.k.type("ab")
            s.k.key(CTRL, 1), s.k2.key(ALT, 1), time.sleep(0.01)
            s.k.tap(F1 + VT)
            time.sleep(0.01), s.k2.key(ALT, 0), s.k.key(CTRL, 0)
            until(lambda: active() == f"tty{VT + 1}", 3, "the other console")
            until(lambda: planes() == s.before[0], 3, "its picture")
            s.k.type("no\r")
            there = until(lambda: os.read(fd, 99) if select.select([fd], [], [], 0)[0] else b"", 2, "keys there")
            check(there == b"no\n", f"round {i}, keys there: {there}")
            activate(VT)
            until(lambda: len(planes()) == 2 and planes() != s.before[0], 3, "our picture")
        s.k.type("z")
        got = s.got(f, 41)
        check(got == b"ab" * 20 + b"z", f"{got}")
        s.shot("after_consoles")
        print("    20 times there and back")
    finally:
        os.close(fd)
        s.close()


BORROWER = """#!/usr/bin/python3
# Takes the display and the keyboards, as games do.
import fcntl, os, sys, time
home = os.environ["HOME"]
def note(name, text): open(home + "/" + name, "a").write(text + "\\n")
d = os.open("/dev/dri/card0", os.O_RDWR)
try: fcntl.ioctl(d, 0x641e)
except OSError as e: note("failed", f"master {e}"); sys.exit(1)
keep = []
for n in sorted(os.listdir("/sys/class/input")):
    if n.startswith("event") and open(f"/sys/class/input/{n}/device/name").read().strip() in os.environ["POMETERM_KEYBOARD"].split(","):
        try: keep.append(os.open("/dev/input/" + n, os.O_RDONLY)); fcntl.ioctl(keep[-1], 0x40044590, 1)
        except OSError as x: note("failed", f"{n} {x}")
note("has", " ".join(sys.argv[1:]))
end = time.time() + float(os.environ.get("SECONDS", "0.3"))
while time.time() < end: time.sleep(0.01)
sys.exit(3)
"""


def c_lend():
    """A program that needs the whole screen, by its own name in a window."""
    s = Session(before=lambda p: p.file("bin/fdtp", BORROWER, 0o755))
    try:
        has, st = s.p.file("has"), s.p.file("st")
        lines = lambda f: len(read(f).split(b"\n")) - 1
        for i in range(20):
            s.k.type(f"fdtp a {i}; echo $? >> st\r")
            until(lambda: lines(has) == i + 1 or read(s.p.file("failed")), 8, "the program")
            check(not read(s.p.file("failed")), read(s.p.file("failed")).decode())
            if i % 5 == 4:
                subprocess.run(["pkill", "-9", "-f", "/bin/fdtp a"])
            if i % 5 == 3:
                subprocess.run(["pkill", "-9", "-f", "run fdtp a"])
            until(lambda: lines(st) == i + 1, 5, "its end")
            until(lambda: len(planes()) == 2 and planes() != s.before[0], 5, "the screen again")
            time.sleep(0.05)
        got = read(st).decode().split()
        check(all(c == {4: "137", 3: "137"}.get(i % 5, "3") for i, c in enumerate(got)), f"{got}")
        check(read(has).decode().split("\n")[0] == "a 0", read(has).decode())
        s.shot("after_lending")
        # One at a time; and the UI may go while the screen is lent.
        s.k.type("SECONDS=2 fdtp x\r")
        until(lambda: lines(has) == 21, 5, "the program")
        s.p.env.update(POMETERM="a")
        text = s.p.run("run", "fdtp")
        del s.p.env["POMETERM"]
        check("使用しています" in text, f"a second one: {text}")
        os.kill(s.pid, signal.SIGKILL)
        ended(s.pid)
        time.sleep(2.2)
        s.start("-r", "a")
        s.k.type("echo $? > last\r")
        until(lambda: read(s.p.file("last")), 3, "the shell goes on")
        check(read(s.p.file("last")) == b"3\n", f"{read(s.p.file('last'))}")
        print("    20 times, 4 of them killed, 4 with their helper killed")
    finally:
        s.close()


def c_looks():
    """Sizes, brightness, wallpapers of windows, and a wrong configuration."""
    s = Session(config="font_size = 40\nwallpaper = rotate\nrotate = sky, japan\n[window cat]\nwallpaper = none\nwallpaper_brightness = 300\n")
    try:
        s.shot("note")
        size = s.p.file("size")

        def measure():
            if os.path.exists(size):
                os.unlink(size)
            s.k.type(f"stty size > {size}\r")
            return until(lambda: read(size), 5, "stty").decode().strip()

        got = [measure()]
        for i, code in enumerate((DOWN, DOWN, DOWN, DOWN, DOWN, UP)):
            s.with_menu(code)
            time.sleep(0.3)
            got.append(measure())
            s.shot(f"size_{i}")
        print("    " + ", ".join(got))
        check(got == ["22 85", "24 93", "26 102", "29 113", "32 128", "32 128", "29 113"], "sizes")
        check(read(s.p.file(".local/state/pometerm/font_size")) == b"18 24\n", "the size is kept")
        s.k.key(MENU, 1)
        for _ in range(6):
            s.k.tap(KEYS["+"][0], SHIFT)
        s.k.key(MENU, 0)
        s.shot("brighter")
        s.with_menu(KEYS["b"][0])
        s.shot("no_wallpaper")
        s.with_menu(KEYS["b"][0])
        s.menu(KEYS["c"][0])
        time.sleep(0.6)
        s.shot("second_window")
        s.k.type("exec cat\r")
        time.sleep(0.8)
        s.shot("cat")
        s.leave()
        s.start("-r", "a")
        s.k.tap(KEYS["1"][0], MENU)
        check(measure() == "29 113", "the size that was chosen last")
    finally:
        s.close()


PICTURES = os.environ.get("POMETERM_TEST_PICTURES", "")
QUARTERS = [(220, 30, 30), (30, 200, 30), (30, 30, 220), (240, 240, 240)]


def wallpaper():
    """The colours of the four quarters of the lower plane, and a few more
    pixels of it."""
    quarters = [(x, y) for y in (150, 450) for x in (256, 768)]
    more = [(x, y) for y in range(7, 600, 97) for x in range(5, 1024, 101)]
    with Display() as d:
        w, h, fmt, pitch, data = d.pixels(d.planes()[0][1], quarters + more)
    v = memoryview(data).cast("H")
    at = lambda x, y: v[y * pitch // 2 + x]
    color = lambda p: ((p >> 11) * 255 // 31, (p >> 5 & 63) * 255 // 63, (p & 31) * 255 // 31)
    return [color(at(*p)) for p in quarters], [color(at(*p)) for p in more]


def c_wallpapers():
    """Pictures of the user, of every kind, and files that are none: there is
    always a wallpaper, and the keys do not wait for it."""
    near = lambda a, b: all(abs(x - y) < 14 for p, q in zip(a, b) for x, y in zip(p, q))
    grey = [(v, v, v) for v in (66, 148, 42, 240)]
    s = Session()
    try:
        time.sleep(0.5)
        study = wallpaper()[1]
        subprocess.run(["cp", "-r", PICTURES, s.p.file("pictures")], check=True)
        s.p.file("pictures/bad_rights.jpg", "x", 0)
        os.chown(s.p.file("pictures/bad_rights.jpg"), 0, 0)
        for f in ("umi.jpg", "sky.png"):
            s.p.file(f".config/pometerm/wallpapers/{f}", open(f"{PICTURES}/{'good.jpg' if f == 'umi.jpg' else 'q.png'}", "rb").read())
        names = sorted(os.listdir(s.p.file("pictures"))) + ["umi", "sky", "~/pictures/good.jpg", "/dev/zero", "/nowhere/x.jpg", "nothing"]
        for name in names:
            s.leave()
            path = name if "/" in name or name in ("umi", "sky", "nothing") else f"{s.p.dir}/pictures/{name}"
            begun = time.time()
            s.start("-r", "a", "--wallpaper", path)
            started = time.time() - begun
            s.k.type("x" * 20)
            time.sleep(0.2)
            typed = time.time() - begun
            shown = lambda: planes()[0] != s.before[0][0] and any(map(any, wallpaper()[1]))
            bad = name.startswith("bad") or name in ("/dev/zero", "/nowhere/x.jpg", "nothing")
            until(shown, 60, f"{name}: a wallpaper")
            took = time.time() - begun
            quarters, some = wallpaper()
            want = {"gray.jpg": grey, "gray.png": grey, "one.png": [QUARTERS[1]] * 4, "clear.png": QUARTERS[:3] + [(0, 0, 0)]}.get(name, QUARTERS)
            ok = near(some, study) == bad if bad or name.startswith("photo") else near(quarters, want) or name == "cmyk.jpg" and max(quarters[0]) == quarters[0][0]
            peak = [l.split()[1] for l in open(f"/proc/{s.pid}/status") if l.startswith("VmHWM")][0]
            print(f"    {name}: screen {started * 1000:.0f} ms, wallpaper before {took * 1000:.0f} ms, most memory {int(peak) // 1024} MB" + ("" if ok else f" WRONG {quarters}"), flush=True)
            check(ok, f"{name}: {quarters}")
            check(started < 3, f"{name}: the screen had to wait")
            if name == "bad_cut.jpg":
                s.shot("cannot_be_read")
            if name == "good_turned.jpg":
                s.shot("turned")
        # The file may go while it is in use.
        os.unlink(s.p.file(".config/pometerm/wallpapers/umi.jpg"))
        s.menu(KEYS["c"][0])
        s.k.type("x")
        time.sleep(0.3)
        check(ended(s.pid, 0) is None, "it is gone with the file")
        # Mixed with ours, and for a window.
        s.leave()
        s.p.file(".config/pometerm/config", "wallpaper = rotate\nrotate = study, ~/pictures/good.jpg, ~/pictures/good 空白 と日本語.jpg\n[window sh]\nwallpaper_brightness = 50\n")
        s.start("-r", "a")
        s.menu(KEYS["2"][0])
        until(lambda: near(wallpaper()[0], QUARTERS), 5, "the second of the row")
        s.menu(KEYS["1"][0])
        until(lambda: near(wallpaper()[1], study), 5, "the first of the row")
    finally:
        s.close()


def c_tint():
    """Programs that fill the screen with a ground of their own: it is found
    once and stays while they scroll and divide the window, and goes with
    them."""
    s = Session()
    try:
        s.p.file("code.c", "".join(f"/* 関数 {i} の説明 */\nint f{i}(const char *s, int n)\n{{\n\treturn n > {i} ? s[{i}] : 0; // 注\n}}\n\n" for i in range(200)))

        def press(*keys):
            for c, *held in keys:
                s.k.tap(KEYS[c][0], *held)
                time.sleep(0.4)

        emacs = "emacs -nw -Q --eval '(setq inhibit-startup-screen t)' "
        theme = emacs + "--eval \"(load-theme 'modus-%s t)\" code.c"
        vim = "vim -u NONE -i NONE -N --cmd 'syntax on' --cmd 'set termguicolors number' -c 'colorscheme desert' code.c"
        programs = [("emacs", emacs + "code.c", 0), ("operandi", theme % "operandi", 2), ("vivendi", theme % "vivendi", 2), ("vim", vim, 2)]
        for name, command, _ in programs:
            s.k.type(command + "\r")
            time.sleep(float(os.environ.get("APP_WAIT", "3")))
            if name == "vim":
                for _ in range(20):
                    s.k.tap(KEYS["e"][0], CTRL), time.sleep(0.03)
                s.k.type(":split\r"), time.sleep(0.3), s.k.type(":vsplit\r"), time.sleep(0.5)
                s.shot(f"tint_{name}")
                s.k.type("\x1b:qa!\r")
            else:
                for _ in range(10):
                    s.k.tap(KEYS["v"][0], CTRL), time.sleep(0.05)
                press(("x", CTRL), ("2",), ("x", CTRL), ("3",), ("x", CTRL), ("o",))
                s.shot(f"tint_{name}")
                for _ in range(30):
                    s.k.tap(KEYS["n"][0], CTRL), time.sleep(0.02)
                press(("x", CTRL), ("1",), ("x", CTRL), ("c", CTRL))
            time.sleep(1.5)
        s.leave()
        remark = re.search(r"tints (\d+)", read(s.p.logs + "/log.screen").decode())
        want = sum(p[2] for p in programs)
        print(f"    the ground changed {remark[1]} times for {len(programs)} programs, {want} meant")
        check(int(remark[1]) == want, "it comes and goes")
    finally:
        s.close()


def servers(s):
    mark = f"HOME={s.p.dir}".encode()
    out = []
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            if os.readlink(f"/proc/{p}/exe") == BIN and mark in open(f"/proc/{p}/environ", "rb").read().split(b"\0"):
                out.append(int(p))
        except OSError:
            pass
    return out


def c_idle():
    """Nothing happens: nothing is done."""
    s = Session()
    try:
        time.sleep(4)
        stat = lambda p: open(f"/proc/{p}/stat").read().rsplit(")", 1)[1].split()
        ticks = lambda: sum(sum(map(int, stat(p)[11:13])) for p in servers(s))
        wakes = lambda: sum(int(l.split()[1]) for p in servers(s) for t in os.listdir(f"/proc/{p}/task") for l in open(f"/proc/{p}/task/{t}/status") if "ctxt" in l)
        seconds = int(os.environ.get("IDLE", "20"))
        a, b = ticks(), wakes()
        time.sleep(seconds)
        a, b = ticks() - a, wakes() - b
        memory = {n: sum(int(l.split()[1]) for l in open(f"/proc/{p}/smaps_rollup") if l.startswith("Pss:")) for p in servers(s) for n in [f"{p}{' (input method)' if '--input-method' in read(f'/proc/{p}/cmdline').decode() else ''}"]}
        print(f"    {seconds} s: {a * 10} ms of CPU, {b} times awake; memory (KB) {memory}")
        check(a <= seconds / 10 and b < seconds * 3, "not idle")
    finally:
        s.close()


def c_scroll():
    """Output that scrolls as fast as it goes: pictures per second, what it
    costs, and whether the last one is what drawing it anew gives. With and
    without the 2D copier of the chip (where there is none: twice without)."""
    for copier, output in (w.split(":") for w in os.environ.get("SCROLL", "0:flood,0:lines,1:lines,0:lines wide,1:lines wide").split(",")):
        s = Session(POMETERM_RGA=copier)
        try:
            f = s.sink("f", output)
            time.sleep(1)
            ticks = lambda: sum(map(int, open(f"/proc/{s.pid}/stat").read().rsplit(")", 1)[1].split()[11:13]))
            a, n, begun = ticks(), len(s.log(6)), time.time()
            time.sleep(10)
            a, n, spent = ticks() - a, len(s.log(6)) - n, time.time() - begun
            s.k.tap(KEYS["d"][0], CTRL), s.k.tap(KEYS["d"][0], CTRL)
            time.sleep(1)

            def upper():
                with Display() as d:
                    w, h, _, pitch, data = d.pixels(d.planes()[-1][1])
                    return [data[y * pitch:y * pitch + 4 * w] for y in range(20, h)]  # not the clock

            before = upper()
            while (now := upper()) != before:
                before = now
            activate(VT + 1), time.sleep(0.2), activate(VT)
            until(lambda: len(planes()) == 2 and planes() != s.before[0], 3, "our picture")
            time.sleep(0.5)
            after = upper()
            bad = sum(a != b for a, b in zip(before, after))
            if bad:
                y = next(y for y, (a, b) in enumerate(zip(before, after)) if a != b)
                x = next(x for x in range(1024) if before[y][x * 4:x * 4 + 4] != after[y][x * 4:x * 4 + 4])
                print(f"    first at {x},{y + 20}: {before[y][x * 4:x * 4 + 4].hex()} {after[y][x * 4:x * 4 + 4].hex()}; and now {sum(a != b for a, b in zip(before, upper()))}")
            print(f"    {output}, copier {copier}: {n / spent:.1f} pictures a second, {a / spent:.0f} % of one CPU for the UI; {bad} rows differ from drawing it anew")
            check(bad == 0, "old cells were left")
        finally:
            s.close()


def c_delay():
    """From a key to the vsync that shows it."""
    s = Session()
    try:
        s.k.type("cat\r")
        time.sleep(0.8)
        n = int(os.environ.get("DELAYS", "200"))
        begun = time.time() * 1e6
        r = random.Random(2)
        for i in range(n):
            s.k.type("\r" if i % 60 == 59 else "x", gap=0)
            time.sleep(0.07 + r.random() / 50)
        time.sleep(0.2)
        s.leave()
        shown = sorted(t for _, t in s.log(6))
        out = []
        for t in sorted(t for _, t in s.log(1) if t > begun)[:n]:
            out.append((next(x for x in shown + [float("inf")] if x > t) - t) / 1000)
        out.sort()
        print(f"    {len(out)} keys: middle {out[len(out) // 2]:.1f} ms, 95 % {out[len(out) * 95 // 100]:.1f} ms, longest {out[-1]:.1f} ms")
        check(len(out) == n and out[-1] < 1000, "keys without a picture")
    finally:
        s.close()


def c_apps():
    """Real programs with a screen of their own, by name in a window: they
    start, are ended or killed, and the window goes on."""
    rounds = int(os.environ.get("APP_ROUNDS", "20"))
    names = [n for n in os.environ.get("APPS", "fdtp pomera tenmaho4 rmp-jukebox x68").split() if shutil.which(n)]
    for name in names:
        s = Session()
        try:
            st = s.p.file("st")
            slow = 0.0
            for i in range(rounds):
                ours = planes()
                s.k.type(f"{name}; echo $? >> st\r")
                begun = time.time()
                until(lambda: len(planes()) == 1 and planes() != s.before[0] or read(st).count(b"\n") > i, 40, f"{name}: its screen")
                check(read(st).count(b"\n") == i, f"{name} ended at once: " + read(st).decode())
                slow = max(slow, time.time() - begun)
                time.sleep(0.5 + i % 3)
                if i == 0:
                    s.shot(f"app_{name}")
                mine = [p for p in family(s) if not os.readlink(f"/proc/{p}/exe").endswith(("/pometerm", "/mozc_server", "/dash"))]
                for p in mine:
                    try:
                        os.kill(p, signal.SIGKILL if i % 4 == 3 else signal.SIGTERM)
                    except OSError:
                        pass
                until(lambda: read(st).count(b"\n") == i + 1, 20, f"{name}: its end")
                # What a killed one leaves behind goes before the next starts.
                until(lambda: not any(os.path.exists(f"/proc/{p}") for p in mine), 10, f"{name}: all of it gone")
                until(lambda: len(planes()) == 2, 10, f"{name}: our screen again")
                time.sleep(0.2)
            s.k.type("echo still here > last\r")
            until(lambda: read(s.p.file("last")) == b"still here\n", 5, "the window goes on")
            print(f"    {name}: {rounds} times, {rounds // 4} of them killed; its screen after at most {slow:.1f} s; ended with {sorted(set(read(st).decode().split()))}")
        finally:
            s.close()


def family(s):
    """Everything that runs in the windows."""
    mark = f"HOME={s.p.dir}".encode()
    out = []
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            if mark in open(f"/proc/{p}/environ", "rb").read().split(b"\0"):
                os.readlink(f"/proc/{p}/exe")
                out.append(int(p))
        except OSError:
            pass
    return out


class Fbterm(Session):
    """fbterm with uim-fep, for comparison."""

    def start(self, *args):
        self.p.file(".fbtermrc", "font-names=Ricty Diminished,VL Gothic\nfont-size=18\n")
        # Without it the server of Mozc ends, and uim-fep waits for it.
        self.p.file(".config/x", "")
        self.pid = self.p.start(VT, "fbterm", "--", "uim-fep", LANG="ja_JP.UTF-8")
        time.sleep(20)
        check(ended(self.pid, 0) is None, "fbterm ended: " + self.console_text())


def c_fbterm():
    """The same keys through fbterm: how many arrive."""
    if not shutil.which("fbterm"):
        return print("    there is no fbterm")
    for name, how, flood, load in (("nothing else", "tapped", "", None), ("everything at once, rolled", "rolled", "flood", lambda s: spin(s) + disk(s))):
        s = Fbterm()
        busy = []
        try:
            f = s.sink("f", flood)
            busy = load(s) if load else []
            r = random.Random(1)
            text = "".join(f"{i:04x}" + "".join(r.choice("ghijklmnopqrstuvwxyz") for _ in range(4)) for i in range(COUNT // 8))
            strokes(s, text, how, GAP)
            got = s.got(f, len(text), 20).decode("latin-1")
            print(f"    fbterm, {name}: {len(text)} sent, {len(got)} got, {'all in order' if got == text else 'NOT the same'}")
        finally:
            for b in busy:
                b.kill()
                subprocess.run(["pkill", "-9", "-P", str(b.pid)])
            s.close()


def c_fbterm_delay():
    """From a key to the change of the picture in memory. fbterm: in the one
    that is shown, to which the kernel copies what fbterm drew. pometerm: a new
    one is ready and will be shown at the next vsync (up to 17 ms later; the
    case "delay" has the whole way)."""
    for kind in (Fbterm, Session):
        if kind is Fbterm and not shutil.which("fbterm"):
            continue
        s = kind()
        try:
            s.k.type("exec cat\r")
            time.sleep(1)
            s.k.type("\r")
            time.sleep(0.5)
            out = []
            with Display() as d:
                maps = {}

                def look():
                    """The newest picture, a few rows of it."""
                    fb = d.planes()[-1][1]
                    if fb not in maps:
                        q = d.io(0xCE, struct.pack("<I", fb) + bytes(100))
                        h, handle, pitch = struct.unpack_from("<I", q, 8)[0], struct.unpack_from("<I", q, 20)[0], struct.unpack_from("<I", q, 36)[0]
                        offset = struct.unpack_from("<Q", d.io(0xB3, struct.pack("<IIQ", handle, 0, 0)), 8)[0]
                        maps[fb] = mmap.mmap(d.fd, pitch * h, mmap.MAP_SHARED, mmap.PROT_READ, offset=offset), pitch
                    m, pitch = maps[fb]
                    return b"".join(m[y * pitch:y * pitch + pitch // 2] for y in range(28, 260, 12))

                for i in range(60):
                    if i % 20 == 19:
                        s.k.type("\r")
                        time.sleep(0.3)
                    before = look()
                    begun = time.time()
                    s.k.tap(KEYS["x"][0])
                    while look() == before and time.time() - begun < 1:
                        pass
                    out.append((time.time() - begun) * 1000)
                    time.sleep(0.1 + random.random() / 30)
            out.sort()
            print(f"    {'fbterm' if kind is Fbterm else 'pometerm'}: middle {out[30]:.1f} ms, 95 % {out[57]:.1f} ms, longest {out[-1]:.1f} ms")
        finally:
            s.close()


def main():
    cases = {k[2:]: v for k, v in globals().items() if k.startswith("c_")}
    names = sys.argv[1:] or [n for n in cases if n not in ("apps", "show", "fbterm", "fbterm_delay", "panic", "input_method_fails") and (n != "wallpapers" or PICTURES)]
    was = active()
    failed = 0

    def stop(*_):  # a time limit: clean up, once
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        sys.exit(1)

    signal.signal(signal.SIGTERM, stop)
    try:
        for name in names:
            print(f"  {name}", flush=True)
            start = time.time()
            try:
                cases[name]()
                print(f"    ok {time.time() - start:.1f} s", flush=True)
            except (Fail, OSError, subprocess.SubprocessError) as e:
                failed += 1
                print(f"    FAILED: {type(e).__name__} {e}", flush=True)
    finally:
        activate(int(was[3:]))
    print(f"{len(names) - failed} passed, {failed} failed")
    sys.exit(failed != 0)


if __name__ == "__main__":
    main()
