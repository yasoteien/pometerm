# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""Are keys lost? Types COUNT different characters, one at a time, under
different loads, and compares what the program in the window got.
keys.py [COUNT] [name of a case ...]"""
import os, signal, struct, sys, termios, time
from pm import *

COUNT = int(sys.argv[1]) if len(sys.argv) > 1 else 10000
GAP = float(os.environ.get("GAP", "0.0002"))


def letters(n):
    """n different characters: lost, doubled and swapped ones can be told."""
    return [chr(0x4E00 + i) for i in range(n)]


def type_all(c, keys, between=None):
    for i, k in enumerate(keys):
        c.send(k)
        if between:
            between(i)
        c.pump(0)
        time.sleep(GAP)


def verdict(p, c, sent, got, note=""):
    lost, doubled, swapped = compare(sent, got)
    line = p.run("--stats", "a").stdout.split("\n")
    print(f"    {len(sent)} sent, {len(got)} got, lost {lost}, doubled {doubled}, swapped {swapped}; {line[0]}, {line[1]}{note}")
    check((lost, doubled, swapped) == (0, 0, 0) and len(sent) == len(got), "keys went wrong")


def received(c, path, n, seconds=10):
    return list(content(c, path, 3 * n, seconds).decode())


def k_quiet(p, c):
    f, keys = sink(c, "f"), letters(COUNT)
    type_all(c, keys)
    verdict(p, c, keys, received(c, f, COUNT))


def k_much_output(p, c):
    f, keys = sink(c, "f", "flood"), letters(COUNT)
    type_all(c, keys)
    got = received(c, f, COUNT)
    lines = [int(l[:8]) for l in c.screen() if l[:8].isdigit()]
    verdict(p, c, keys, got, f"; {max(lines)} lines of output meanwhile")


def k_output_in_other_windows(p, c):
    for i in range(3):
        sink(c, f"other{i}", "flood")
        c.menu("c")
        c.pump(0.2)
    f, keys = sink(c, "f"), letters(COUNT)
    type_all(c, keys)
    verdict(p, c, keys, received(c, f, COUNT))


def k_program_asleep(p, c):
    """The program does not read while all of it is typed."""
    f, keys = sink(c, "f", "stop=8"), letters(COUNT)
    type_all(c, keys)
    c.pump(0.5)
    early = os.path.getsize(f)
    verdict(p, c, keys, received(c, f, COUNT), f"; {early} bytes were read while typing")
    check(early == 0, "the program was not asleep")


def k_ui_not_drawn(p, c):
    """Nobody takes what the UI draws, while there is much to draw."""
    f, keys = sink(c, "f", "flood"), letters(COUNT)
    for k in keys:
        c.send(k, pump=False)
        time.sleep(GAP)
    verdict(p, c, keys, received(c, f, COUNT))


def k_switching(p, c):
    """Windows are switched all the time: each key arrives in one of them."""
    files = [sink(c, "w1")]
    for i in (2, 3):
        c.menu("c")
        c.pump(0.2)
        files.append(sink(c, f"w{i}", *(["flood"] if i == 3 else [])))
    keys = letters(COUNT)
    where = [2]
    parts = [[], [], []]
    for i, k in enumerate(keys):
        if i % 7 == 3:
            key, step = (("n", 1), ("p", -1), ("1", None), ("2", None))[i // 7 % 4]
            c.send(MENU + key.encode())
            where[0] = (where[0] + step) % 3 if step else int(key) - 1
        parts[where[0]].append(k)
        c.send(k)
        c.pump(0)
        time.sleep(GAP)
    got = [received(c, f, len(part)) for f, part in zip(files, parts)]
    for n, (part, g) in enumerate(zip(parts, got)):
        check(part == g, f"window {n + 1}: {len(part)} meant for it, {len(g)} got, {compare(part, g)}")
    verdict(p, c, sorted(keys), sorted(sum(got, [])), f"; {COUNT // 7} switches, every key in the window meant")


def k_coming_and_going(p, c):
    """Leaves and comes back while typing; also with SIGKILL between keys."""
    f, keys = sink(c, "f", "flood"), letters(COUNT)
    visits = 0
    part = max(1, COUNT // 20)
    for i in range(0, COUNT, part):
        type_all(c, keys[i:i + part])
        if visits % 4 == 3:
            # What a killed UI had not read yet stays with the terminal:
            # wait until it has passed everything on.
            content(c, f, 3 * (i + part), 20)
            c.kill()
        else:
            c.send(MENU + b"d")
            check(c.ended(), "did not leave")
        c = p.client("-r", "a")
        visits += 1
    verdict(p, c, keys, received(c, f, COUNT), f"; {visits} times left and back")


def k_resizing(p, c):
    f, keys = sink(c, "f", "flood"), letters(COUNT)
    type_all(c, keys, lambda i: i % 25 or c.resize(40 + i % 97, 5 + i % 31))
    verdict(p, c, keys, received(c, f, COUNT))


def k_mixed_keys(p, c):
    """Keys with sequences of several bytes, cut anywhere."""
    f = sink(c, "f", "flood")
    kinds = [b"\x1b[A", b"\x1b[1;5D", b"\x1b[15~", "漢".encode(), "😀".encode(), b"\x1bOP", b"\x02", b"\x1bx", b"\x7f", b"\r", b"\x1b[3~"]
    data = b"".join(b"%05d" % i + kinds[i % len(kinds)] for i in range(COUNT // 6))
    at, step = 0, 0
    while at < len(data):
        n = 1 + step * 7 % 5
        c.send(data[at:at + n])
        at, step = at + n, step + 1
        c.pump(0)
        time.sleep(GAP)
    got = content(c, f, len(data), 10)
    print(f"    {COUNT // 6 * 6} keys in {step} pieces, {len(data)} bytes sent, {len(got)} got")
    check(got == data, "bytes differ")


def main():
    cases = {k[2:]: v for k, v in globals().items() if k.startswith("k_")}
    names = sys.argv[2:] or list(cases)
    failed = 0
    for name in names:
        p = Place()
        print(f"  {name}", flush=True)
        start = time.time()
        try:
            c = p.client("-S", "a", env={k: v for k, v in os.environ.items() if k == "POMETERM_LOSE"})
            c.wait("$")
            cases[name](p, c)
            print(f"    ok {time.time() - start:.1f} s")
        except (Fail, OSError) as e:
            failed += 1
            print(f"    FAILED: {type(e).__name__} {e}")
        finally:
            p.close()
    print(f"{len(names) - failed} passed, {failed} failed")
    sys.exit(failed != 0)


if __name__ == "__main__":
    main()
