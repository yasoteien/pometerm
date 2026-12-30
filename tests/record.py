# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""Records what programs draw on a terminal, for the test
programs_with_grounds_of_their_own (pictures.rs).
record.py DIRECTORY"""
import fcntl, os, pty, select, struct, sys, termios, time
from pm import Place

COLS, ROWS = 113, 29
CODE = "".join(f"/* 関数 {i} の説明 */\n#include <x{i}.h>\nstatic int f{i}(const char *s, int n)\n{{\n\tif (n > {i}) return 0x{i:x}; // TODO: 注\n\tprintf(\"文字列 %d\\n\", n);\n\treturn s[n] + 'x';\n}}\n\n" for i in range(20))
ORG = "".join(f"* 見出し {i} :tag:\n本文です。=code= と *bold* と [[https://example.org][リンク]]。\n** TODO 小見出し\n- 項目 1\n- 項目 2\n" for i in range(12))
E = "emacs -nw -Q --eval '(setq inhibit-startup-screen t)' "
PROGRAMS = {
    "emacs": E + "code.c",
    "emacs_operandi": E + "--eval \"(load-theme 'modus-operandi t)\" code.c",
    "emacs_operandi_org": E + "--eval \"(load-theme 'modus-operandi t)\" notes.org",
    "emacs_vivendi": E + "--eval \"(load-theme 'modus-vivendi t)\" code.c",
    "emacs_tango_dark": E + "--eval \"(load-theme 'tango-dark t)\" --eval '(split-window-right)' code.c",
    "vim_desert": "vim -u NONE -i NONE -N --cmd 'syntax on' --cmd 'set termguicolors number t_Co=256' -c 'colorscheme desert' code.c",
    "vim_morning": "vim -u NONE -i NONE -N --cmd 'syntax on' --cmd 'set termguicolors number cursorline' -c 'colorscheme morning' code.c",
    "less": "less code.c",
    "htop": "htop -d 100",
}


def record(place, command):
    pid, fd = pty.fork()
    if not pid:
        os.chdir(place.dir)
        os.execvpe("sh", ["sh", "-c", "exec " + command], place.env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("4H", ROWS, COLS, 0, 0))
    out, end = b"", time.time() + 4
    while time.time() < end:
        if select.select([fd], [], [], 0.1)[0]:
            try:
                d = os.read(fd, 65536)
            except OSError:
                break
            out += d
            # What pometerm answers.
            for ask, answer in ((b"\x1b]11;?", b"\x1b]11;rgb:0a0a/0808/1414\x1b\\"), (b"\x1b]10;?", b"\x1b]10;rgb:ecec/ecec/f2f2\x1b\\"), (b"\x1b[c", b"\x1b[?62;22;52c"), (b"\x1b[>0c", b"\x1b[>1;279;0c")):
                if ask in d:
                    os.write(fd, answer)
    os.kill(pid, 9)
    os.waitpid(pid, 0)
    os.close(fd)
    return out


if __name__ == "__main__":
    os.makedirs(sys.argv[1], exist_ok=True)
    p = Place()
    open(p.file("code.c"), "w").write(CODE)
    open(p.file("notes.org"), "w").write(ORG)
    for name, command in PROGRAMS.items():
        open(os.path.join(sys.argv[1], name + ".vt"), "wb").write(record(p, command))
    p.close()
