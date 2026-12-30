# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""For the tests on a real console: keyboards made with uinput, a program on a
console of its own, and what the display shows. Needs root."""
import ctypes, fcntl, grp, mmap, os, pwd, shutil, signal, struct, sys, tempfile, termios, time, zlib
from pm import BIN, SINK, Fail, check, compare

CARD = "/dev/dri/card0"
SHIFT, CTRL, ALT, MENU, ENTER, ESC, BS, TAB, SPACE = 42, 29, 56, 125, 28, 1, 14, 15, 57
# The key for Japanese: on the Pomera it is the one beside "1".
JAPANESE = 41 if os.environ.get("POMETERM_TEST_LAYOUT") == "jp" else 85
UP, DOWN, LEFT, RIGHT, F1 = 103, 108, 105, 106, 59
ROWS = [(2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'"), (44, "zxcvbnm,./"), (41, "`"), (43, "\\"), (57, " ")]
SHIFTED = [(2, "!@#$%^&*()_+"), (16, "QWERTYUIOP{}"), (30, 'ASDFGHJKL:"'), (44, "ZXCVBNM<>?"), (41, "~"), (43, "|")]
US = {c: (start + i, shift) for rows, shift in ((ROWS, False), (SHIFTED, True)) for start, row in rows for i, c in enumerate(row)}
# The Japanese keyboard, as on the Pomera.
J_ROWS = [(2, "1234567890-^"), (16, "qwertyuiop@["), (30, "asdfghjkl;:"), (43, "]"), (44, "zxcvbnm,./"), (89, "\\"), (124, "\\"), (57, " ")]
J_SHIFTED = [(2, "!\"#$%&'()"), (12, "=~"), (16, "QWERTYUIOP`{"), (30, "ASDFGHJKL+*"), (43, "}"), (44, "ZXCVBNM<>?"), (89, "_"), (124, "|")]
JP = {c: (start + i, shift) for rows, shift in ((J_ROWS, False), (J_SHIFTED, True)) for start, row in rows for i, c in enumerate(row)}
KEYS = JP if os.environ.get("POMETERM_TEST_LAYOUT") == "jp" else US
KEYS.update({"\r": (ENTER, False), "\t": (TAB, False), "\x1b": (ESC, False), "\x7f": (BS, False)})


class Keyboard:
    """A device of uinput. codes: the keys that it has."""

    def __init__(self, name, codes=range(1, 249), repeat=False):
        self.fd = os.open("/dev/uinput", os.O_WRONLY)
        io = lambda n, v: fcntl.ioctl(self.fd, n, v)
        io(0x40045564, 1)  # UI_SET_EVBIT EV_KEY
        if repeat:
            io(0x40045564, 0x14)
        for c in codes:
            io(0x40045565, c)
        os.write(self.fd, struct.pack("80sHHHHi", name.encode(), 3, 0x1209, 0x7070, 1, 0) + bytes(4 * 64 * 4))
        fcntl.ioctl(self.fd, 0x5501)
        time.sleep(0.05)
        give_rights()
        if os.environ.get("POMETERM_TEST_VIA") and len(codes) > 100:
            # Until keyd has taken it, the keys go another way.
            end = time.time() + 5
            while not self.taken(name) and time.time() < end:
                time.sleep(0.01)

    @staticmethod
    def taken(name):
        for n in os.listdir("/sys/class/input"):
            if n.startswith("event") and open(f"/sys/class/input/{n}/device/name").read().strip() == name:
                fd = os.open("/dev/input/" + n, os.O_RDONLY)
                try:
                    fcntl.ioctl(fd, 0x40044590, 1)
                    fcntl.ioctl(fd, 0x40044590, 0)
                except OSError:
                    return True
                finally:
                    os.close(fd)
        return False

    def key(self, code, value):
        e = lambda *a: struct.pack("llHHi", 0, 0, *a)
        os.write(self.fd, e(1, code, value) + e(0, 0, 0))

    def tap(self, code, *held):
        for h in held:
            self.key(h, 1)
        self.key(code, 1)
        self.key(code, 0)
        for h in reversed(held):
            self.key(h, 0)

    def type(self, text, gap=0.003):
        for c in text:
            code, shift = KEYS[c]
            self.tap(code, *([SHIFT] if shift else []))
            time.sleep(gap)

    def close(self):
        os.close(self.fd)


def give_rights():
    """What udev does, where it does not run."""
    if not os.path.exists("/run/udev"):
        for f in os.listdir("/dev/input"):
            if f.startswith("event"):
                os.chown("/dev/input/" + f, 0, grp.getgrnam("input").gr_gid)
                os.chmod("/dev/input/" + f, 0o660)


# ---- the display

class Display:
    """The planes, as another process sees them."""

    def __enter__(self):
        self.fd = os.open(CARD, os.O_RDWR)
        try:
            fcntl.ioctl(self.fd, 0x641F)  # not to be the master, if there was none
        except OSError:
            pass
        self.io(0x0D, struct.pack("<QQ", 2, 1), 0x40000000)
        return self

    def __exit__(self, *_):
        os.close(self.fd)

    def io(self, number, data, direction=0xC0000000):
        b = bytearray(data)
        fcntl.ioctl(self.fd, direction | len(b) << 16 | 0x6400 | number, b)
        return bytes(b)

    def planes(self):
        """The pictures on the planes that are on: (plane, picture)."""
        n = struct.unpack_from("<I", self.io(0xB5, bytes(16)), 8)[0]
        ids = (ctypes.c_uint32 * n)()
        self.io(0xB5, struct.pack("<QII", ctypes.addressof(ids), n, 0))
        shown = [(p, struct.unpack_from("<I", self.io(0xB6, struct.pack("<IIIIIIQ", p, 0, 0, 0, 0, 0, 0)), 8)[0]) for p in ids]
        return [s for s in shown if s[1]]

    def pixels(self, fb, only=None):
        """Width, height, format, bytes per line and the bytes. A picture of
        the chip's decoder becomes RG16, scaled and cut as on the screen
        (only: just these pixels of it)."""
        r = self.io(0xCE, struct.pack("<I", fb) + bytes(100))
        w, h, fmt = struct.unpack_from("<II4s", r, 4)
        handle, pitch = struct.unpack_from("<I", r, 20)[0], struct.unpack_from("<I", r, 36)[0]
        yuv = fmt in (b"NV12", b"NV16")
        colors = struct.unpack_from("<I", r, 56)[0]
        size = colors + pitch * (h if fmt == b"NV16" else h // 2) if yuv else pitch * h
        if yuv:  # memory of another device: only through a dmabuf
            memory, offset = struct.unpack_from("<i", self.io(0x2D, struct.pack("<IIi", handle, 0, -1)), 8)[0], 0
        else:
            memory, offset = self.fd, struct.unpack_from("<Q", self.io(0xB3, struct.pack("<IIQ", handle, 0, 0)), 8)[0]
        with mmap.mmap(memory, size, mmap.MAP_SHARED, mmap.PROT_READ, offset=offset) as m:
            data = m[:]
        if not yuv:
            return w, h, fmt.decode(), pitch, data
        os.close(memory)
        cw, ch = (h * 1024 // 600, h) if w * 600 > h * 1024 else (w, w * 600 // 1024)
        x0, y0 = (w - cw) // 2, (h - ch) // 2
        out = bytearray(1024 * 600 * 2)
        near = lambda v: 0 if v < 0 else 255 if v > 255 else int(v)
        for x, y in only or ((x, y) for y in range(600) for x in range(1024)):
            sx, sy = x0 + x * cw // 1024, y0 + y * ch // 600
            row = colors + (sy if fmt == b"NV16" else sy // 2) * pitch
            l, cb, cr = data[sy * pitch + sx], data[row + (sx & ~1)] - 128, data[row + (sx | 1)] - 128
            p = near(l + 1.402 * cr) >> 3 << 11 | near(l - 0.344 * cb - 0.714 * cr) >> 2 << 5 | near(l + 1.772 * cb) >> 3
            out[(y * 1024 + x) * 2] = p & 255
            out[(y * 1024 + x) * 2 + 1] = p >> 8
        return 1024, 600, "RG16", 2048, bytes(out)


def planes():
    with Display() as d:
        return d.planes()


def shot(path):
    """Both planes as one PNG, put together as the display does it."""
    with Display() as d:
        got = [d.pixels(fb) for _, fb in d.planes()]
    w, h = 1024, 600
    lines = [bytearray(3 * w) for _ in range(h)]
    for pw, ph, fmt, pitch, data in got:
        n = min(w, pw)
        for y in range(min(h, ph)):
            row, out = data[y * pitch:(y + 1) * pitch], lines[y]
            if fmt == "RG16":
                v = memoryview(row).cast("H")[:n]
                out[0:3 * n:3] = bytes((p >> 11) * 255 // 31 for p in v)
                out[1:3 * n:3] = bytes((p >> 5 & 63) * 255 // 63 for p in v)
                out[2:3 * n:3] = bytes((p & 31) * 255 // 31 for p in v)
            elif fmt == "AR24":
                a = row[3:4 * n:4]
                for i in range(3):
                    out[i:3 * n:3] = bytes((c * k + o * (255 - k)) // 255 for c, k, o in zip(row[2 - i:4 * n:4], a, out[i:3 * n:3]))
            else:
                for i in range(3):
                    out[i:3 * n:3] = row[2 - i:4 * n:4]
    chunk = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    data = zlib.compress(b"".join(b"\0" + bytes(l) for l in lines), 6)
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", data) + chunk(b"IEND", b""))


# ---- programs on a console

def activate(vt):
    fd = os.open("/dev/tty0", os.O_RDWR | os.O_NOCTTY)
    fcntl.ioctl(fd, 0x5606, vt)
    fcntl.ioctl(fd, 0x5607, vt)
    os.close(fd)


def active():
    return open("/sys/class/tty/tty0/active").read().strip()


def tty_state(vt):
    """Text or graphics, who switches, the mode of the keyboard, termios."""
    fd = os.open(f"/dev/tty{vt}", os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        get = lambda n, size: fcntl.ioctl(fd, n, bytes(size))
        a = termios.tcgetattr(fd)
        return get(0x4B3B, 4)[0], get(0x5601, 8)[0], get(0x4B44, 4)[0], a[:4], a[6][:17]
    finally:
        os.close(fd)


class Place:
    """A directory and an environment for one test, of a user without rights."""

    def __init__(self, user=None, dir=None):
        self.user = pwd.getpwnam(user) if user else pwd.getpwuid(1000)
        self.dir = tempfile.mkdtemp(prefix="pmt", dir=dir)
        os.chown(self.dir, self.user.pw_uid, self.user.pw_gid)
        # In memory: writing to a card can take a second.
        self.logs = tempfile.mkdtemp(prefix="pmt", dir="/dev/shm")
        os.chown(self.logs, self.user.pw_uid, self.user.pw_gid)
        self.env = {"PATH": f"{self.dir}/bin:/usr/local/bin:/usr/bin:/bin", "HOME": self.dir, "SHELL": "/bin/sh", "LANG": "C.UTF-8", "TERM": "linux",
                    "XDG_RUNTIME_DIR": self.dir, "PS1": "$ ", "ENV": "", "USER": self.user.pw_name, "POMETERM_KEYLOG": f"{self.logs}/log"}
        os.mkdir(f"{self.dir}/bin")
        # As on the Pomera, where Ctrl+Space is a key for this, too.
        self.file(".uim", "(define default-im-name 'mozc)\n" + "".join(f"(define-key generic-{o}-key? '(\"zenkaku-hankaku\" \"<Control> \"))\n" for o in ("on", "off")))
        self.children = []

    def become_user(self):
        os.setgroups([g.gr_gid for g in grp.getgrall() if g.gr_name in ("input", "video", "render", "audio")] + [self.user.pw_gid])
        os.setgid(self.user.pw_gid)
        os.setuid(self.user.pw_uid)

    def file(self, name, content=None, mode=0o644):
        path = os.path.join(self.dir, name)
        if content is not None:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            open(path, "wb").write(content.encode() if isinstance(content, str) else content)
            os.chmod(path, mode)
            p = path
            while p != self.dir:
                os.chown(p, self.user.pw_uid, self.user.pw_gid)
                p = os.path.dirname(p)
        return path

    def start(self, vt, *argv, **env):
        """Runs a program with this console as its terminal."""
        pid = os.fork()
        if not pid:
            try:
                os.setsid()
                fd = os.open(f"/dev/tty{vt}", os.O_RDWR)
                fcntl.ioctl(fd, termios.TIOCSCTTY, 1)
                for i in range(3):
                    os.dup2(fd, i)
                os.closerange(3, 256)
                os.fchown(0, self.user.pw_uid, -1)
                self.become_user()
                os.chdir(self.dir)
                os.execvpe(argv[0], argv, {**self.env, **env})
            finally:
                os._exit(99)
        self.children.append(pid)
        return pid

    def run(self, *args):
        """Runs pometerm without a console; returns what it prints."""
        r, w = os.pipe()
        pid = os.fork()
        if not pid:
            os.dup2(w, 1)
            os.dup2(w, 2)
            self.become_user()
            os.execve(BIN, [BIN, *args], self.env)
        os.close(w)
        out = b""
        while d := os.read(r, 65536):
            out += d
        os.close(r)
        os.waitpid(pid, 0)
        return out.decode()

    def close(self):
        """Ends everything that was started here."""
        mark = f"HOME={self.dir}".encode()
        for sig in (signal.SIGTERM, signal.SIGKILL):
            for p in filter(str.isdigit, os.listdir("/proc")):
                try:
                    if int(p) != os.getpid() and mark in open(f"/proc/{p}/environ", "rb").read().split(b"\0"):
                        os.kill(int(p), sig)
                except OSError:
                    pass
            time.sleep(0.3)
        for pid in self.children:
            ended(pid, 1)
        for d in (self.dir, self.logs):
            shutil.rmtree(d, ignore_errors=True)


def ended(pid, seconds=5):
    """The status of a child, or None: it still runs."""
    end = time.time() + seconds
    while True:
        try:
            p, status = os.waitpid(pid, os.WNOHANG)
        except ChildProcessError:
            return 0
        if p:
            return status
        if time.time() > end:
            return None
        time.sleep(0.005)


def until(test, seconds=5, text="condition"):
    end = time.time() + seconds
    while True:
        r = test()
        if r:
            return r
        if time.time() > end:
            raise Fail(f"not in {seconds} s: {text}")
        time.sleep(0.005)


def read(path):
    try:
        return open(path, "rb").read()
    except FileNotFoundError:
        return b""
