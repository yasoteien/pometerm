# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 yasoteien
"""Runs pometerm in a pseudo terminal of its own, for the tests."""
import fcntl, os, pty, select, shutil, signal, struct, subprocess, sys, tempfile, termios, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
TARGET = os.path.join(ROOT, "target", os.environ.get("PROFILE", "debug"))
BIN = os.environ.get("POMETERM_BIN", os.path.join(TARGET, "pometerm"))
VTDUMP = os.path.join(ROOT, "target", os.environ.get("PROFILE", "debug"), "examples", "vtdump")
SINK = os.path.join(HERE, "sink.py")
MENU = b"\x01"
UTF8 = "C.UTF-8"


class Fail(Exception):
    pass


def check(ok, text):
    if not ok:
        raise Fail(text)


class Place:
    """A directory for the sockets and files of one test."""

    def __init__(self):
        self.dir = tempfile.mkdtemp(prefix="pmt")
        self.env = {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": self.dir, "SHELL": "/bin/sh", "LANG": UTF8, "LC_ALL": UTF8,
                    "TERM": "xterm-256color", "COLORTERM": "truecolor", "XDG_RUNTIME_DIR": self.dir, "PS1": "$ ", "ENV": ""}
        self.clients = []

    def file(self, name):
        return os.path.join(self.dir, name)

    def run(self, *args, **env):
        return subprocess.run([BIN, *args], env={**self.env, **env}, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=20)

    def client(self, *args, **kw):
        c = Client(self, args, **kw)
        self.clients.append(c)
        return c

    def servers(self):
        """Processes of sessions here (their parent is not a client)."""
        found = []
        for p in os.listdir("/proc"):
            try:
                if p.isdigit() and os.readlink(f"/proc/{p}/exe").split(" ")[0] == BIN:
                    if f"XDG_RUNTIME_DIR={self.dir}".encode() in open(f"/proc/{p}/environ", "rb").read().split(b"\0"):
                        found.append(int(p))
            except OSError:
                pass
        return [p for p in found if p not in [c.pid for c in self.clients]]

    def close(self):
        for c in self.clients:
            c.kill()
        for p in self.servers():
            os.kill(p, signal.SIGTERM)
        end = time.time() + 3
        while self.servers() and time.time() < end:
            time.sleep(0.02)
        for p in self.servers():
            os.kill(p, signal.SIGKILL)
        shutil.rmtree(self.dir, ignore_errors=True)


class Client:
    def __init__(self, place, args, cols=80, rows=25, command=None, env={}):
        self.place, self.cols, self.rows = place, cols, rows
        self.got = b""
        self.status = None
        self.pid, self.fd = pty.fork()
        if not self.pid:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("4H", rows, cols, 0, 0))
            argv = command or [BIN, *args]
            os.execvpe(argv[0], argv, {**place.env, **env})
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("4H", rows, cols, 0, 0))
        os.set_blocking(self.fd, False)

    def pump(self, seconds=0.0):
        """Takes what is drawn, at least once."""
        end = time.time() + seconds
        while True:
            left = max(0, end - time.time())
            try:
                if select.select([self.fd], [], [], left)[0]:
                    data = os.read(self.fd, 1 << 16)
                    if data:
                        self.got += data
                        continue
            except OSError:
                self.reap()
                return
            if left <= 0:
                return

    def reap(self, seconds=3):
        end = time.time() + seconds
        while self.status is None and time.time() < end:
            pid, st = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = st
            else:
                time.sleep(0.005)
        return self.status

    def send(self, data, pump=True):
        """Types, and keeps on drawing while the terminal is full."""
        data = data.encode() if isinstance(data, str) else data
        while data:
            try:
                n = os.write(self.fd, data)
                data = data[n:]
            except BlockingIOError:
                if pump:
                    self.pump(0.001)
                else:
                    time.sleep(0.001)

    def menu(self, key):
        """A command, as two strokes."""
        self.send(MENU)
        self.pump(0.03)
        self.send(key)
        self.pump(0.03)

    def screen(self, *args):
        r = subprocess.run([VTDUMP, str(self.cols), str(self.rows), *args], input=self.got, capture_output=True, timeout=60)
        return r.stdout.decode().split("\n")[: self.rows]

    def wait(self, text, seconds=5):
        """Until text is on the screen (or a function of the lines is true)."""
        test = text if callable(text) else lambda lines: any(text in l for l in lines)
        end = time.time() + seconds
        while time.time() < end:
            self.pump(0.02)
            lines = self.screen()
            if test(lines):
                return lines
        raise Fail(f"not on the screen: {text if not callable(text) else 'condition'}\n" + "\n".join(self.screen()))

    def resize(self, cols, rows):
        self.cols, self.rows = cols, rows
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("4H", rows, cols, 0, 0))

    def ended(self, seconds=5):
        end = time.time() + seconds
        while self.status is None and time.time() < end:
            self.pump(0.02)
            self.reap(0)
            pid, st = (0, 0) if self.status is not None else os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.status = st
                self.pump(0.02)
        return self.status is not None

    def kill(self, sig=signal.SIGKILL):
        if self.status is None:
            os.kill(self.pid, sig)
            os.kill(self.pid, signal.SIGCONT)
            self.reap()
        try:
            os.close(self.fd)
        except OSError:
            pass


def sink(client, name, *opts):
    """Starts the program that writes the keys down; returns its file."""
    path = client.place.file(name)
    client.send(f"{sys.executable} {SINK} {path} {' '.join(opts)}\r")
    end = time.time() + 10
    while not os.path.exists(path) and time.time() < end:
        client.pump(0.01)
    client.pump(0.2)
    return path


def content(client, path, size, seconds=30):
    """The file, once it has this many bytes (or has not grown for a time)."""
    have, end = 0, time.time() + seconds
    while have < size and time.time() < end:
        client.pump(0.02)
        if os.path.getsize(path) > have:
            have, end = os.path.getsize(path), time.time() + seconds
    client.pump(0.05)
    return open(path, "rb").read()


def compare(sent, got):
    """Lost, doubled and swapped ones of two lists of different things."""
    place = {k: i for i, k in enumerate(sent)}
    lost = len(set(sent) - set(got))
    doubled = len(got) - len(set(got))
    order = [place.get(k, -1) for k in got]
    swapped = sum(a > b for a, b in zip(order, order[1:])) + order.count(-1)
    return lost, doubled, swapped
