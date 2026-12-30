# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""How long a window takes to swallow a file: speed.py FILE"""
import sys, time
from pm import *

p = Place()
size = os.path.getsize(sys.argv[1])
for what in ("watched", "nobody there"):
    c = p.client("-S", "a", cols=113, rows=30)
    c.wait("$")
    done = p.file("done")
    c.send(f"cat {os.path.abspath(sys.argv[1])}; touch {done}\r")
    start = time.time()
    if what != "watched":
        c.menu("d")
        c.ended()
    before = len(c.got)
    while not os.path.exists(done):
        c.pump(0.001) if c.status is None else time.sleep(0.001)
    took = time.time() - start
    cpu = [sum(map(int, open(f"/proc/{s}/stat").read().rsplit(")", 1)[1].split()[11:13])) for s in p.servers()]
    print(f"{what}: {size / 1e6:.1f} MB in {took:.3f} s, {size / 1e6 / took:.0f} MB/s; CPU of the session {cpu[0] * 10} ms; drawn {len(c.got) - before} bytes")
    p.close()
    p = Place()
p.close()
