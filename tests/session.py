# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""What a user does with sessions and windows, from outside.
session.py [name of a test ...]"""
import os, re, signal, socket, struct, subprocess, sys, time
import pm
from pm import *


class Skipped(Exception):
    pass


def t_start_and_exit(p):
    c = p.client("-S", "one")
    c.wait(" 1 sh")
    c.send("echo $TERM $COLORTERM $POMETERM; echo 日本語$((1+1))\r")
    lines = c.wait("日本語2")
    check("xterm-256color truecolor one" in "\n".join(lines), "environment")
    check(re.search(r"^ one +1 sh .*\d\d:\d\d", lines[0]), lines[0])
    check(p.run("-ls").stdout == "  one\tタブ 1\t接続中\n", p.run("-ls").stdout)
    c.send("exit\r")
    check(c.ended() and os.WEXITSTATUS(c.status) == 0, "did not end")
    check("[セッションが終了しました]".encode() in c.got, "last words: " + repr(c.got[-80:].decode()))
    check(b"\x1b[?1049l" in c.got and b"\x1b[<u" in c.got, "terminal not put back")
    check(not p.servers(), "session is still there")
    check("セッションはありません" in p.run("-ls").stdout, "list")
    check(sorted(os.listdir(p.file("pometerm"))) == [".bin", ".lock"], "socket is still there")


def t_detach_and_back(p):
    c = p.client("-S", "a")
    c.wait("$")
    c.send("X=kept; echo mark1; (sleep 1; echo later) &\r")
    c.wait("mark1")
    c.menu("d")
    check(c.ended() and "デタッチしました。再接続: pometerm -r a".encode() in c.got, "detach")
    server = p.servers()
    check(len(server) == 1, "session gone")
    st = open(f"/proc/{server[0]}/stat").read().rsplit(")", 1)[1].split()
    check(int(st[4]) == 0, "session has a terminal")  # tty_nr
    check("デタッチ中" in p.run("-ls").stdout, "list")
    time.sleep(1.2)
    c = p.client("-r")
    c.wait("later")
    c.send("echo $X\r")
    c.wait(lambda l: "kept" in [x.strip() for x in l])


def t_killed_ui(p):
    c = p.client("-S", "a")
    c.wait("$")
    c.send("X=kept; echo mark1\r")
    c.wait("mark1")
    for sig in (signal.SIGKILL, signal.SIGHUP, signal.SIGTERM, signal.SIGSEGV):
        c.kill(sig)
        c = p.client("-r", "a")
        c.wait("mark1")
        c.send("echo $X\r")
        c.wait(lambda l: "kept" in [x.strip() for x in l])
    os.close(c.fd)  # the outer terminal is closed
    c.status = None
    time.sleep(0.3)
    c.pid = c.reap() and c.pid
    c.fd = os.open("/dev/null", os.O_RDWR)
    c = p.client("-r", "a")
    c.wait("mark1")


def t_second_ui(p):
    c = p.client("-S", "a")
    c.wait("$")
    c.send("echo mark1\r")
    c.wait("mark1")
    d = p.client("-r", "a")
    check(d.ended() and os.WEXITSTATUS(d.status) == 1, "second one was let in")
    check("他の端末で接続中です。そちらをデタッチして再接続するには: pometerm -d -r a".encode() in d.got, d.got.decode())
    d = p.client("-r")
    check(d.ended() and "pometerm -d -r".encode() in d.got, d.got.decode())
    c.send("echo mark2\r")
    c.wait("mark2")
    d = p.client("-d", "-r", cols=60, rows=12)
    d.wait("mark2")
    check(c.ended() and "[他の端末へ接続が移りました]".encode() in c.got, "first one was not told")
    d.send("stty size\r")
    d.wait("11 60")


def t_frozen_ui(p):
    """A UI that stands still holds up nothing, and can be replaced."""
    c = p.client("-S", "a")
    c.wait("$")
    os.kill(c.pid, signal.SIGSTOP)
    c.send(f"seq 300000; echo end-$((1+1)) > {p.file('f')}\r")
    d = None
    os.kill(c.pid, signal.SIGCONT)
    time.sleep(0.05)
    os.kill(c.pid, signal.SIGSTOP)
    end = time.time() + 20
    while not os.path.exists(p.file("f")) and time.time() < end:
        time.sleep(0.05)
    check(os.path.exists(p.file("f")), "the program was held up")
    d = p.client("-d", "-r", "a")
    d.wait("300000")


def t_windows(p):
    c = p.client("-S", "a", cols=100)
    c.wait("$")
    c.send("echo in-one\r")
    c.wait("in-one")
    c.menu("c")
    c.wait(lambda l: " 2 sh" in l[0])
    c.send("echo in-two\r")
    c.wait("in-two")
    c.menu("c")
    c.wait(lambda l: " 3 sh" in l[0] and "in-two" not in "".join(l))
    c.send("echo in-three\r")
    c.wait("in-three")
    for key, mark in [("1", "in-one"), ("2", "in-two"), ("\x1bOR", "in-three"), ("\x1b[11~", "in-one"), ("n", "in-two"), ("\x0e", "in-three"),
                      (" ", "in-one"), ("p", "in-three"), ("\x10", "in-two"), ("\x7f", "in-one"), ("\x01", "in-two"), ("\x01", "in-one"),
                      ("\x1b[97;5u", "in-two"), ("\x1b[[A", "in-one"), ("\x1b[50u", "in-two"), ("\x1b[13~", "in-three")]:
        c.menu(key)
        c.wait(mark)
    c.menu("w")
    c.wait("1 sh  2 sh  3* sh")
    before = len(c.got)
    c.menu("l")
    check(b"\x1b[2J" in c.got[before:], "not drawn again")
    # What screen has and this does not: a note, nothing for the program.
    for key in "S|QX\t":
        c.menu(key)
        c.wait("割り当てられていないキーです")
    # No such window: a note, and nothing changes.
    c.menu("7")
    check("7 番のタブはありません" in "".join(c.wait("in-three")), "note")
    # Name, list, close.
    c.menu("2")
    c.wait("in-two")
    c.menu("A")
    c.wait("タブ名: sh")
    c.send("\x7f\x7f作業\r")
    c.wait(lambda l: " 2 作業 " in l[0])
    c.menu('"')
    c.wait("タブ一覧（")
    c.send("\x1b[B\r")
    c.wait("in-three")
    c.menu("2")
    c.menu("k")
    c.wait("タブ 2 作業 を閉じますか")
    c.send("n")
    c.wait("in-two")
    c.menu("k")
    c.send("y")
    c.wait(lambda l: "作業" not in l[0] and "in-three" in "".join(l))
    c.menu("c")
    c.wait(lambda l: " 2 sh" in l[0])  # the free number is used again
    c.menu("?")
    c.wait("指定番号のタブへ切り替え")
    c.send("x")
    # Ten windows and more.
    for i in range(8):
        c.menu("c")
    c.send("echo in-ten\r")  # 1 3 2 4 5 6 7 8 9 10 11: the last is 11
    c.wait("in-ten")
    c.menu("0")
    c.send("tty; echo ten-too\r")
    c.wait("ten-too")
    c.menu("\x1b[21~")
    c.wait("ten-too")
    c.menu("1")
    lines = c.wait("in-one")
    check(re.search(r"\d>", lines[0]), "tabs that do not fit: " + lines[0])


def t_program_name_and_bell(p):
    c = p.client("-S", "a")
    c.wait("$")
    c.send("cat\r")
    c.wait(lambda l: " 1 cat" in l[0])
    c.send("\x04")
    c.wait(lambda l: " 1 sh" in l[0])
    c.send("sleep 0.7; printf '\\a'\r")
    c.menu("c")
    c.wait(lambda l: " 1 sh *" in l[0])
    check(b"\x07" not in c.got, "bell of another window")
    c.menu("1")
    c.wait(lambda l: "*" not in l[0])
    c.send("printf '\\a'\r")
    c.pump(0.5)
    check(b"\x07" in c.got, "bell")


def t_prefix_only(p):
    """Only the prefix is taken away; every other key arrives as it was."""
    c = p.client("-S", "a")
    c.wait("$")
    f = sink(c, "k", )
    want = b""
    keys = [bytes([b]) for b in range(0x80) if b not in (0x01, 0x1b, 0x04)]
    keys += [b"\x1b" + bytes([b]) for b in range(0x20, 0x7f) if b not in b"[O"] + [b"\x1b\x02", b"\x1b\x7f", b"\x1b\r"]
    for m in range(2, 9):
        keys += [f"\x1b[1;{m}{x}".encode() for x in "ABCDHF"] + [f"\x1b[{n};{m}~".encode() for n in (3, 5, 6, 15, 21)]
    keys += [b"\x1b[A", b"\x1b[B", b"\x1b[C", b"\x1b[D", b"\x1b[H", b"\x1b[F", b"\x1b[Z", b"\x1bOP", b"\x1bOQ", b"\x1bOR", b"\x1bOS"]
    keys += [f"\x1b[{n}~".encode() for n in (2, 3, 5, 6, 15, 17, 18, 19, 20, 21, 23, 24)] + ["あ".encode(), "😀".encode(), b"\xff", b"\x1b"]
    for k in keys:
        c.send(k)
        want += k
        c.pump(0.08 if k == b"\x1b" else 0.002)
    c.send(MENU)
    c.pump(0.02)
    c.send("a")  # the prefix itself
    want += MENU
    c.send("z")
    want += b"z"
    got = content(c, f, len(want), 5)
    check(got == want, f"{len(keys)} keys: {got[:200]!r}\n{want[:200]!r}" if got != want else "")
    print(f"    {len(keys)} different keys", end="")


def t_configured_prefix(p):
    os.makedirs(p.file(".config/pometerm"))
    open(p.file(".config/pometerm/config"), "w").write("prefix = ctrl-b\n")
    c = p.client("-S", "a")
    c.wait("$")
    c.send("\x02")
    c.wait(" Ctrl+b  c 新規")
    c.send("c")
    c.wait(lambda l: " 2 sh" in l[0])
    open(p.file(".config/pometerm/config"), "w").write("prefix = b\n")
    d = p.client("-S", "b")
    d.wait("1 行目")  # told, and the rest works
    d.menu("c")
    d.wait(lambda l: " 2 sh" in l[0])


def t_kitty_keys(p):
    c = p.client("-S", "a")
    c.wait("$")
    check(b"\x1b[>5u" in c.got, "protocol not asked for")
    f = sink(c, "legacy")
    c.send("\x1b[13;2u\x1b[98;5u\x1b[97;3u\x1b[98:66;2u\x1b[27u")
    check(content(c, f, 6, 3) == b"\r\x02\x1ba" + b"B\x1b", repr(content(c, f, 6, 1)))
    c.send("\x04\x04")
    c.wait("DONE")
    f = sink(c, "kitty", "'send=\\x1b[>1u'")
    c.send("\x1b[13;2u\r\x1b[98;5ub\x1b[1;3D\x1b")
    want = b"\x1b[13;2u\r\x1b[98;5ub\x1b[1;3D\x1b[27u"
    check(content(c, f, len(want), 3) == want, repr(content(c, f, len(want), 1)))
    # The prefix in the protocol's forms.
    for prefix in ("\x1b[97;5u", "\x1b[97;69u", "\x1b[27;5;97~", "\x01"):
        c.send(prefix)
        c.wait(" Ctrl+a ")
        c.send("a")
    want += b"\x1b[97;5u" * 4
    check(content(c, f, len(want), 3) == want, repr(content(c, f, len(want), 1)))
    # Releases, for a program that wants them; not those of a command.
    c.menu("c")
    c.wait(lambda l: " 2 sh" in l[0])
    f = sink(c, "events", "'send=\\x1b[>3u'")
    c.pump(0.1)
    check(b"\x1b[=7;1u" in c.got, "events not asked for")
    c.send("a\x1b[97;1:3u\x1b[97;5u\x1b[97;5:3uz\x1b[122;1:3u\x1b[1;1:1A\x1b[1;1:3A")
    want = b"a\x1b[97;1:3u\x1b[A\x1b[1;1:3A"
    check(content(c, f, len(want), 3) == want, repr(content(c, f, len(want), 1)))


def t_paste(p):
    c = p.client("-S", "a")
    c.wait("$")
    f = sink(c, "plain")
    c.send("\x1b[200~a\nb\x1b[201~")
    check(content(c, f, 3) == b"a\nb", "plain paste")
    c.send("\x04\x04")
    c.wait("DONE")
    f = sink(c, "marked", "'send=\\x1b[?2004h'")
    text = "".join(f"{i} 行目の文\r" for i in range(20000))
    c.send("\x1b[200~" + text + "\x1b[201~z")
    want = ("\x1b[200~" + text + "\x1b[201~z").encode()
    check(content(c, f, len(want)) == want, "marked paste")
    # The UI dies in the middle: the paste is closed.
    c.send("\x1b[200~half")
    c.pump(0.2)
    c.kill()
    c = p.client("-r")
    got = content(c, f, len(want) + 16)
    check(got[len(want):] == b"\x1b[200~half\x1b[201~", repr(got[len(want):]))
    print(f"    {len(want)} bytes", end="")


def t_full_input(p):
    """A program that reads nothing: the UI is slowed down, then stopped,
    and everything arrives when the program reads again."""
    c = p.client("-S", "a")
    c.wait("$")
    f = sink(c, "slow", "stop=6")
    data = b"".join(b"%07d\r" % i for i in range(700000))  # 5.6 MB
    at, start = 0, time.time()
    seen = False
    while time.time() - start < 5:
        try:
            at += os.write(c.fd, data[at:at + 4096])
        except BlockingIOError:
            seen = True
            c.pump(0.01)
    taken = at
    check(seen and at < 5 << 20, f"never held up: {at}")
    check("入力を受け付けていません" in "".join(c.screen()), "no note about it")
    while at < len(data):
        try:
            at += os.write(c.fd, data[at:at + 65536])
        except BlockingIOError:
            c.pump(0.002)
    got = content(c, f, len(data), 60)
    check(got == data, f"{len(got)} of {len(data)}")
    print(f"    {taken} bytes taken while it slept, {len(data)} arrived", end="")


def t_stopped_input(p):
    """Over the second limit nothing more is read from the terminal at all."""
    c = p.client("-S", "a")
    c.wait("$")
    c.send("head -c 135000 /dev/zero | tr '\\0' y | base64 -w0 > b; printf '\\033]52;c;%s\\007' \"$(cat b)\"; echo co''pied\r")
    c.wait("copied")
    f = sink(c, "k", "stop=9")
    for i in range(34):
        c.send(MENU + b"]")
        c.pump(0.03)
    c.pump(0.5)
    before = p.run("--stats").stdout
    c.send("after")
    c.pump(1)
    check(p.run("--stats").stdout == before, "input was still read")
    want = b"y" * 135000 * 34 + b"after"
    got = content(c, f, len(want), 12)
    check(got == want, f"{len(got)} of {len(want)}")


def t_history_and_copy(p):
    c = p.client("-S", "a", cols=60, rows=12)
    c.wait("$")
    c.send("i=0; while [ $i -lt 3000 ]; do i=$((i+1)); echo 行$i あ; done\r")
    c.wait("行3000 あ")
    c.menu("[")
    c.wait("スクロールバック 0 行前")
    c.send("\x1b[5~\x1b[5~")
    c.wait("行2985 あ")
    c.send("g")
    c.wait(lambda l: "echo 行$i" in l[1] or "$" in l[1])
    c.send("jj0 ")
    top = c.wait("Enter コピー")
    c.send("j$ ")
    c.wait("文字をコピーしました")
    check(b"\x1b]52;c;" in c.got, "clipboard of the terminal")
    f = sink(c, "copied")
    c.menu("]")
    got = content(c, f, 10, 3).decode()
    check(re.fullmatch(r"行(\d+) あ\r行(\d+) あ", got), repr(got))
    c.send("\x04\x04")
    c.wait("DONE")
    # OSC 52 of a program does the same.
    c.send("printf '\\033]52;c;5pel5pys6Kqe\\007'\r")
    f = sink(c, "copied2")
    c.menu("]")
    check(content(c, f, 9, 3).decode() == "日本語", "OSC 52")


def t_marked_line_gone(p):
    """What was marked has left the history before it is copied."""
    for gone in "printf '\\033[3J'", "seq 1 20000":
        c = p.client(cols=60, rows=12)
        c.wait("$")
        c.send(f"seq 1 8500; echo READY; sleep 2; {gone}; sleep 9\r")
        c.wait("READY")
        c.menu("[")
        c.wait("スクロールバック 0 行前")
        c.send("g ")
        c.wait("Enter コピー")
        c.pump(3.5)
        c.send("G ")
        c.wait("文字をコピーしました")
        c.kill()


def t_updated_while_running(p):
    """The scripts for programs with a screen of their own still work."""
    mine, old = p.file("program"), pm.BIN
    app = p.file("fdtp")
    with open(app, "w") as f:
        f.write("#!/bin/sh\necho RAN $1\n")
    os.chmod(app, 0o755)
    p.env["PATH"] = p.dir + ":" + p.env["PATH"]
    shutil.copy(old, mine)
    pm.BIN = mine
    try:
        c = p.client("-S", "a")
        c.wait("$")
        shutil.copy(old, mine + ".new")
        os.rename(mine + ".new", mine)
        c.menu("c")
        c.wait("2 ")
        c.send("fdtp x$((40+2))\r")
        c.wait("RAN x42")
    finally:
        p.close()
        pm.BIN = old


def t_terminal_of_somebody_else(p):
    """Its name cannot be opened, as after startx or su."""
    c = p.client(command=["/bin/sh"], cols=60, rows=12)
    c.wait("$")
    c.send(f"chmod 0 $(tty); {pm.BIN} -S a\r")
    c.wait("1 sh")
    c.send("echo x$((40+2))\r")
    c.wait("x42")
    c.menu("d")
    c.wait("pometerm -r a")
    c.send(f"{pm.BIN} -r\r")
    c.wait("x42")


def t_resize(p):
    c = p.client("-S", "a")
    c.wait("$")
    c.menu("c")
    c.wait(lambda l: " 2 sh" in l[0])
    c.send("echo " + "日本語" * 20 + "\r")
    c.wait("日本語")
    for cols, rows in [(40, 10), (1, 1), (2, 2), (200, 60), (3, 50), (700, 300), (80, 2), (100, 30)]:
        c.resize(cols, rows)
        c.pump(0.15)
    c.send("stty size\r")
    c.wait("29 100")
    c.menu("1")
    c.send("stty size\r")
    c.wait("29 100")
    # Many at once while there is output.
    c.send("seq 200000\r")
    for i in range(300):
        c.resize(20 + i % 90, 5 + i % 40)
        c.pump(0.003)
    c.resize(80, 25)
    c.wait("200000", 20)
    check(len(p.servers()) == 1, "session gone")


def t_synchronized(p):
    c = p.client("-S", "a")
    c.wait("$")
    c.send("printf '\\033[?2026h\\033[2Jhalf'; sleep 0.6; printf ' whole\\033[?2026l'; sleep 0.2\r")
    end = time.time() + 1.2
    seen = set()
    while time.time() < end:
        c.pump(0.01)
        seen |= {w for l in c.screen() for w in ("half whole", "half") if l.startswith(w)}
        if "half" in seen and "half whole" not in seen:
            raise Fail("half a picture was shown")
    check("half whole" in seen, "nothing was shown")
    c.send("clear; printf '\\033[?2026hforgot''ten'; sleep 3\r")
    start = time.time()
    c.wait("forgotten", 3)
    check(time.time() - start > 0.7, "shown too early")


def t_messages_from_strangers(p):
    import random
    c = p.client("-S", "a")
    c.wait("$")
    path = p.file("pometerm/a")

    def talk(*messages):
        s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        s.settimeout(2)
        s.connect(path)
        try:
            for m in messages:
                s.send(m)
            return s.recv(65536)
        except (TimeoutError, ConnectionError):
            return b""
        finally:
            s.close()

    hello = struct.pack("<BII", 1, 0x504D5452, 99)
    answer = talk(hello + b"whatever")
    check("異なるバージョンの pometerm で実行中です（通信バージョン: セッション 2、現在の pometerm 99）".encode() in answer, repr(answer))
    r = random.Random(7)
    good = struct.pack("<BIIIIII", 1, 0x504D5452, 2, 0, 1, 80, 24) + struct.pack("<II", 0, 0)
    for i in range(400):
        m = bytes(r.randrange(256) for _ in range(r.randrange(60)))
        talk(*( [m] if i % 2 else [struct.pack("<BIII", 1, 0x504D5452, 2, r.randrange(6)) + m]))
    # As the UI itself: any message may come.
    s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    s.settimeout(2)
    s.connect(path)
    s.send(good)
    check(s.recv(4096)[:1] == b"\x40", "not let in")
    s.setblocking(False)
    for i in range(20000):
        kind = r.choice([2, 3, 4, 5, 6, 8, 9, 0, 11, 255] + [7] * 3)
        body = b"".join(struct.pack("<I", r.choice([0, 1, 2, 3, 5, 8, 80, 65535, 0xFFFFFFFF])) for _ in range(r.randrange(8)))
        if kind == 7 and body[:4] == b"\x06\0\0\0":
            continue  # closing the last window would be right
        try:
            s.send(bytes([kind]) + body)
        except BlockingIOError:
            time.sleep(0.001)
        try:
            while s.recv(65536):
                pass
        except BlockingIOError:
            pass
    s.close()
    c = p.client("-d", "-r", "a")
    c.menu("c")
    c.send("echo al''ive\r")
    c.wait("alive")
    out = p.run("--stats", "a").stdout
    check("画面処理の失敗 0" in out, out)


def t_last_words(p):
    """Keys that a UI sent just before it went away still arrive, although
    it left messages of the session unread."""
    c = p.client("-S", "a")
    c.wait("$")
    f = sink(c, "k", "flood")
    server = p.servers()[0]
    want = b""
    for i in range(20):
        s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        s.connect(p.file("pometerm/a"))
        s.send(struct.pack("<BIIIIIIII", 1, 0x504D5452, 2, 0, 1, 80, 24, 0, 0))
        time.sleep(0.03)  # pictures and states arrive, and are not read
        os.kill(server, signal.SIGSTOP)
        for k in range(50):
            text = b"%02d%02d " % (i, k)
            s.send(struct.pack("<BIIIIII", 2, k, 0, 0, 0, 0, len(text)) + text)
            want += text
        s.close()
        os.kill(server, signal.SIGCONT)
        time.sleep(0.02)
    c = p.client("-r", "a")
    got = content(c, f, len(want), 3)
    check(got == want, f"{len(got) // 5} of {len(want) // 5} keys")


def t_leaving_with_more(p):
    """What is typed together with the command to leave goes to the program."""
    c = p.client("-S", "a")
    c.wait("$")
    f = sink(c, "k")
    c.send(b"ab" + MENU + b"dcd\x1b")
    check(c.ended(), "did not leave")
    c = p.client("-r", "a")
    got = content(c, f, 5, 2)
    check(got == b"abcd\x1b", repr(got))


def t_directory(p):
    c = p.client("-S", "a")
    c.wait("$")
    d = p.file("pometerm")
    check(os.stat(d).st_mode & 0o777 == 0o700, "mode")
    c.menu("d")
    check(c.ended(), "detach")
    # A login's directory is cleaned up and made anew.
    shutil.rmtree(d)
    end = time.time() + 8
    while not os.path.exists(d + "/a") and time.time() < end:
        time.sleep(0.1)
    c = p.client("-r", "a")
    c.wait("$")
    c.menu("d")
    c.ended()
    os.chmod(d, 0o755)
    r = p.run("-ls")
    check(r.returncode == 1 and "パーミッションが適切ではありません" in r.stderr, r.stderr)
    os.chmod(d, 0o700)
    # A socket that nobody listens to does not get in the way.
    for s in p.servers():
        os.kill(s, signal.SIGKILL)
    time.sleep(0.2)
    c = p.client("-S", "a")
    c.wait("$")


def t_names_and_errors(p):
    for args, text in [(["-r"], "セッションはありません"), (["-r", "x"], "セッション x が見つかりません"), (["-S", "a/b"], "セッション名に使用できません"),
                       (["-S"], "セッション名を指定"), (["-x"], "-x（複数端末"), (["-q"], "不明な引数"), (["-d"], "-r と併用"), (["claude"], "claude_command")]:
        r = p.run(*args)
        check(r.returncode == 1 and text in r.stderr, f"{args}: {r.stderr}")
    r = p.run()
    check("端末上で" in r.stderr and not p.servers(), r.stderr)
    c = p.client()
    c.wait("$")
    d = p.client()
    d.wait("$")
    names = re.findall(r"^  (\S+)\t", p.run("-ls").stdout, re.M)
    check(len(names) == 2 and names[1] == names[0] + "-2", str(names))
    p.client("-S", names[0]).wait("すでに存在します")
    c.menu("d")
    d.menu("d")
    check(c.ended() and d.ended(), "detach")
    check("セッションが複数" in "".join(p.client("-r").wait("複数")), "several")
    d = p.client("-r", names[1])
    d.wait("$")
    d.send(f"{BIN}\r")
    d.wait("すでに pometerm 内で実行中です")


def t_plain_terminals(p):
    """No special characters, and the tab shown can be told without colours."""
    for term in ("vt100", "linux", "xterm-256color"):
        c = p.client("-S", term, env={"TERM": term, "COLORTERM": ""})
        c.wait("$")
        c.menu("c")
        lines = c.wait(lambda l: " 2 sh" in l[0])
        c.send(MENU)
        lines += c.wait("新規")
        special = [x for x in "".join(lines) if 0xE000 <= ord(x) < 0xF900 or 0x2500 <= ord(x) < 0x2600]
        check(not special, f"{term}: {special}")
        cells = c.screen("--style")[0]
        one, two = (re.search(r"\[\d+ (\S+)\][^\[]*%d sh" % n, cells) for n in (1, 2))
        check(one and two and one[1] != two[1], f"{term}: {cells}")
        check(term != "vt100" or (one[1], two[1]) == ("0/0/0", "0/0/21"), cells)
        c.kill()


def t_claude(p):
    os.makedirs(p.file(".config/pometerm"))
    open(p.file(".config/pometerm/config"), "w").write("claude_command = echo talk-$((1+1)); exit 3\n")
    c = p.client("claude")
    c.wait(lambda l: " 1 claude" in l[0])
    c.wait("talk-2")
    c.wait("終了しました（ステータス 3）。Enter で閉じます")
    c.menu("c")
    c.wait(lambda l: " 2 sh" in l[0])
    c.send(f"{BIN} claude\r")
    c.wait(lambda l: " 3 claude" in l[0] and "talk-2" in "".join(l))
    c.send("\r")
    c.wait(lambda l: " 3 claude" not in l[0])


def t_background_program(p):
    """A program that keeps the terminal does not hold the window."""
    c = p.client("-S", "a")
    c.wait("$")
    c.send("trap '' HUP; (trap '' HUP; sleep 5) & exit\r")
    start = time.time()
    check(c.ended() and time.time() - start < 2, "the window stayed")


def t_one_panic_one_window(p):
    if "fault" not in BIN:
        raise Skipped("needs a build with the feature fault")
    c = p.client("-S", "a")
    c.wait("$")
    c.send("X=kept; echo mark1\r")
    c.wait("mark1")
    c.menu("c")
    c.wait(lambda l: " 2 sh" in l[0])
    c.send("Y=still\r")
    for i in range(3):
        c.send("printf '\\033]7777;\\007'\r")
        c.wait("この画面を再初期化しました")
        c.send("echo $Y$Y\r")
        c.wait("stillstill")
    c.menu("1")
    c.wait("mark1")
    check("画面処理の失敗 3" in p.run("--stats", "a").stdout, p.run("--stats", "a").stdout)


def main():
    tests = {k[2:]: v for k, v in globals().items() if k.startswith("t_")}
    failed = skipped = 0
    for name in sys.argv[1:] or tests:
        p = Place()
        start = time.time()
        print(f"  {name}", end="", flush=True)
        try:
            tests[name](p)
            print(f"    ok {time.time() - start:.1f} s")
        except Skipped as e:
            skipped += 1
            print(f"    SKIPPED: {e}")
        except (Fail, AssertionError, OSError, subprocess.TimeoutExpired) as e:
            failed += 1
            print(f"    FAILED: {type(e).__name__} {e}")
        finally:
            p.close()
    print(f"{len(sys.argv[1:] or tests) - failed - skipped} passed, {failed} failed, {skipped} skipped")
    sys.exit(failed != 0)


if __name__ == "__main__":
    main()
