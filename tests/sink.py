# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""A program for a window: writes down every byte that it gets.
sink.py FILE [flood | lines] [wide] [stop=SECONDS] [send=ESCAPED]   ends with Ctrl+D twice
flood: output as fast as it goes; lines: two lines for each picture"""
import os, sys, termios, time, tty

path, *opts = sys.argv[1:]
old = termios.tcgetattr(0)
tty.setraw(0)
flood = 0
out = open(path, "wb", buffering=0)
for o in opts:
    if o.startswith("send="):
        os.write(1, o[5:].encode().decode("unicode_escape").encode("latin-1"))
os.write(1, b"READY\r\n")
if "flood" in opts or "lines" in opts:
    flood = os.fork()
    if not flood:
        n = 0
        while True:
            n += 1
            if "lines" in opts and n % 2:
                time.sleep(1 / 60)
            if "wide" in opts:
                os.write(1, b"wide " * 9)
            os.write(1, ("%08d 大量の出力の間もキーは届く \x1b[3%dmabcdef\x1b[m\r\n" % (n, n % 8)).encode())
for o in opts:
    if o.startswith("stop="):
        time.sleep(float(o[5:]))
last = b""
while last[-2:] != b"\x04\x04":
    data = os.read(0, 65536)
    if not data:
        break
    out.write(data)
    last = (last + data)[-2:]
if flood:
    os.kill(flood, 9)
termios.tcsetattr(0, termios.TCSADRAIN, old)
os.write(1, b"\r\nDONE\r\n")
