# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""The screens of real programs: each runs once in tmux alone and once in
pometerm in tmux, gets the same keys, and must look the same after each step,
characters and colours.
apps.py [-v] [name of a program ...]"""
import os, re, shlex, subprocess, sys, time
from pm import *

COLS, ROWS = 100, 30
JA = "".join(f"{i:3} 赤い月が、王都の塔の先にかかっていた。「今夜は月が近いのね」 abc か\u3099 ｶﾅ ①…→ 😀 ⚠ 終\n" for i in range(1, 121))
CODE = "".join(f"/* 関数 {i} */\nstatic int f{i}(const char *s, int n)\n{{\n\tif (n > {i}) return 0x{i:x}; // 注\n\treturn \"文字\\n\"[n];\n}}\n" for i in range(40))


class Pane:
    """One tmux with one program."""

    def __init__(self, place, name, rows, command, env):
        self.place, self.name = place, name
        self.t = ["tmux", "-L", f"{os.path.basename(place.dir)}-{name}", "-f", place.file("tmux.conf")]
        run = "env -u TMUX -u TMUX_PANE " + " ".join(shlex.quote(f"{k}={v}") for k, v in env.items()) + " " + command
        self.tmux("new-session", "-d", "-x", str(COLS), "-y", str(rows), run)

    def tmux(self, *args):
        r = subprocess.run([*self.t, *args], env=self.place.env, capture_output=True, timeout=20)
        if r.returncode:
            raise Fail(f"tmux {args}: {r.stderr.decode()}")
        return r.stdout

    def keys(self, step):
        for k in step if isinstance(step, list) else [step]:
            special = re.fullmatch(r"<(\S+)>", k)
            self.tmux("send-keys", "-t", ":", *([special[1]] if special else ["-l", "--", k]))
            if k == "<C-a>" and self.name == "inside":
                self.tmux("send-keys", "-t", ":", "a")  # the prefix, for the program

    def capture(self):
        out = self.tmux("capture-pane", "-p", "-e", "-N", "-t", ":").replace(b"\n", b"\r\n")
        r = subprocess.run([VTDUMP, str(COLS), str(ROWS + 2), "--style"], input=out, capture_output=True, timeout=20)
        return r.stdout.decode().split("\n")

    def cursor(self):
        return tuple(map(int, self.tmux("display-message", "-p", "-t", ":", "#{cursor_x} #{cursor_y} #{cursor_flag}").split()))

    def close(self):
        subprocess.run([*self.t, "kill-server"], env=self.place.env, capture_output=True)


def settle(panes):
    """Until nothing changes any more."""
    last, same, end = None, 0, time.time() + 8
    while time.time() < end:
        now = [(p.capture(), p.cursor()) for p in panes]
        same = same + 1 if now == last else 0
        if same == 3:
            break
        last = now
        time.sleep(0.07)
    return last


PROGRAMS = {
    "vim": ("vim -u NONE -i NONE -N ja.txt", [
        "", "jjjlllll", "i日本語を挿入<Esc>".replace("<Esc>", ""), "<Escape>", ["<C-f>", "<C-f>"], "<C-e>", "G", "gg", "/塔\r", "dwdwx", "u", "yyp", ["<C-v>", "jjll", "d"],
        ":set number\r", ":set cursorline list\r", ":split\r", ["<C-w>", "j", "G"], ":vsplit\r", "zt", "5dd", ":only\r", "ggVjjj", "<Escape>", "o" + "長い行" * 40, "<Escape>",
        "10<C-y>".replace("<C-y>", ""), "<C-y>", ":set nowrap\r", "$", "0", ":q!\r"]),
    "vim-colors": ("vim -u NONE -i NONE -N --cmd 'syntax on' --cmd 'set termguicolors hlsearch t_Cs= t_Ce=' code.c", [
        "", "<C-d>", "/return\r", "n", ":colorscheme desert\r", ":set notermguicolors\r", ":set bg=light\r", "Vjj", "<Escape>", "<C-l>", ":q!\r"]),
    "emacs": ("emacs -nw -Q --eval '(setq ring-bell-function (quote ignore) inhibit-startup-screen t frame-background-mode (quote dark))' ja.txt", [
        "", ["<C-n>", "<C-n>", "<C-f>", "<C-f>"], "日本語", "<C-v>", ["<M-v>"], ["<C-x>", "2"], ["<C-x>", "o"], ["<M-x>", "goto-line\r90\r"], ["<C-x>", "3"], ["<C-s>", "塔"], "\r",
        ["<C-a>", "<C-k>", "<C-k>"], ["<C-x>", "1"], ["<C-Space>", "<C-n>", "<C-n>"], ["<C-g>"], ["<C-x>", "<C-f>"], ["<C-g>"],
        ["<M-x>", "find-file\r", "<C-a>", "<C-k>", "code.c\r"], ["<C-v>"], "<Down>", "<PageDown>", ["<M-x>", "list-colors-display\r"], ["<C-x>", "o", "<C-v>"], ["<C-x>", "<C-c>"], "n"]),
    "less": ("less -R ja.txt", ["", " ", " ", "b", "G", "g", "/塔\r", "n", "<Down>", "<PageDown>", "-S\r", "<Right>", "<Left>", "50g", "-N\r", "h", "q", "q"]),
    "less-colors": ("less -R colors.txt", ["", " ", "G", "g", "/終\r", "q"]),
    "htop": ("htop -d 100 --readonly -p $SLEEPER", ["", "<F1>", "x", "<F2>", "<Right>", "<Down>", "<Down>", "<Down>", "<Escape>", "<F6>", "<Escape>", "t", "q"]),
    "tmux": ("tmux -L inner-$WHO -f ../../inner.conf new-session 'PS1=\"$ \" bash --norc --noprofile'", [
        "", "head -20 ja.txt\r", ["<C-b>", "%"], "head -12 colors.txt\r", ["<C-b>", '"'], "vim -u NONE -i NONE -N ja.txt\r", "<C-f>", ["<C-b>", "o"], "seq 50\r",
        ["<C-b>", "["], "<PageUp>", "q", ["<C-b>", "c"], "echo 二番目\r", ["<C-b>", "p"], ["<C-b>", "z"], ["<C-b>", "z"], ["<C-b>", "w"], "q", ["<C-b>", ":", "kill-server\r"]]),
    "bash": ("env 'PS1=$ ' bash --norc --noprofile", [
        "", "echo " + "日本語の長い行を打つ" * 14, "<C-a>", "<C-e>", "<Left>", "<Left>", "あ", "<BSpace>", ["<C-w>"], "\r", "cat colors.txt | head -40\r", "clear\r", "printf 'a\\tb\\tc\\n%60s|\\n' x\r",
        "for i in 1 2 3; do printf \"$i: %d%%\\r\" $i; done; echo\r", ["<C-r>", "head"], "<C-c>", "exit\r"]),
}


def same_lines(name, lines):
    if name == "htop":
        # Numbers and bars change by themselves, and so do their colours.
        lines = [re.sub(r"\[\d+ [^\]]*\]", "", l) for l in lines]
        lines = ["bar" if re.search(r"\[.*\]", l) else re.sub(r"[\d:.,KMGTB%\s]+", " ", l) for l in lines]
    lines = [l.replace("/single/", "/inside/") for l in lines]
    if name == "tmux":
        lines = [re.sub(r"\d\d:\d\d", "TT:TT", l) for l in lines]
    return lines


def run(name, verbose):
    command, steps = PROGRAMS[name]
    p = Place()
    panes = []
    sleeper = subprocess.Popen(["sleep", "300"])
    try:
        open(p.file("tmux.conf"), "w").write(
            "set -g default-terminal xterm-256color\nset -g status off\nset -g escape-time 0\nset -as terminal-features ',*:RGB'\n"
            "set -g window-style 'fg=#ececf2,bg=#0a0814'\n")  # what pometerm answers when it is asked
        open(p.file("inner.conf"), "w").write("set -g default-terminal xterm-256color\nset -as terminal-features ',*:RGB'\nset -g status-right ''\nset -g escape-time 0\nset -g window-status-format '#I'\n"
                                              "set -g window-status-current-format '#I*'\nset -g status-left x\nset -g pane-border-format x\n")
        colors = "".join(
            f"\x1b[38;5;{i}m色{i}\x1b[48;5;{255 - i}m 地 \x1b[0;1;4;7m太{i}\x1b[0m \x1b[38;2;{i};{255 - i};128m■\x1b[2;3;9m薄\x1b[m 終\n" for i in range(256))
        for d in ("single", "inside"):  # each its own files: editors lock them
            os.makedirs(p.file(f"{d}/w"))
            for f, text in (("ja.txt", JA), ("code.c", CODE), ("colors.txt", colors)):
                open(p.file(f"{d}/w/{f}"), "w").write(text)
        env = {k: v for k, v in p.env.items() if k != "XDG_RUNTIME_DIR"}
        env.update(HTOPRC=p.file("htoprc"), LESSHISTFILE="-", SLEEPER=str(sleeper.pid), EMACSNATIVELOADPATH="/dev/null")
        script = f"stty -ixon; exec {command}"
        panes.append(Pane(p, "alone", ROWS, "sh -c " + shlex.quote(f"cd {p.dir}/single/w; " + script), {**env, "HOME": p.file("single"), "WHO": f"{os.getpid()}-1"}))
        # The window's shell is the program itself.
        shell = p.file("shell")
        open(shell, "w").write(f"#!/bin/sh\ncd {p.dir}/inside/w\nHOME={p.dir}/inside SHELL=/bin/sh\nexport HOME SHELL\n" + script + "\n")
        os.chmod(shell, 0o755)
        panes.append(Pane(p, "inside", ROWS + 1, f"{BIN} -S x", {**env, "SHELL": shell, "XDG_RUNTIME_DIR": p.dir, "WHO": f"{os.getpid()}-2"}))
        bad = 0
        for i, step in enumerate(steps[:-1]):
            if step:
                for q in panes:
                    q.keys(step)
            (alone, (ax, ay, av)), (inside, (bx, by, bv)) = settle(panes)
            a, b = same_lines(name, alone[:ROWS]), same_lines(name, inside[1:ROWS + 1])
            differ = [y for y in range(ROWS) if a[y] != b[y]]
            cursor = (ax, ay, av) == (bx, by - 1, bv) or (not av and not bv)
            if differ or not cursor:
                bad += 1
                print(f"    step {i} {step!r}: {len(differ)} lines differ" + ("" if cursor else f", cursor {ax},{ay},{av} / {bx},{by - 1},{bv}"))
                for y in differ[: 30 if verbose else 3]:
                    print(f"      {y:2} alone  {a[y]}\n         inside {b[y]}")
        print(f"  {name}: {len(steps) - 1} steps, {bad} differ")
        return bad
    finally:
        sleeper.kill()
        sleeper.wait()
        for q in panes:
            q.close()
        for w in (1, 2):
            subprocess.run(["tmux", "-L", f"inner-{os.getpid()}-{w}", "kill-server"], capture_output=True)
        p.close()


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if a != "-v"]
    bad = 0
    for name in args or PROGRAMS:
        try:
            bad += run(name, "-v" in sys.argv)
        except Fail as e:
            print(f"  {name}: FAILED {e}")
            bad += 1
    sys.exit(bad != 0)
