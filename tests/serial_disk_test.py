#!/usr/bin/env python3
"""serial_disk_test.py SCENARIO SIM_MC09 TN20K IMAGE - NitrOS-9 from a disk on
the PC (the program in host/), on the simulated board without an SD card.

  boot    boots and runs tests/nitros9-basic09.tsv: 42
  noise   the same with frames damaged and lost in both directions
  write   writes a file; the PC program is killed in between and started again;
          the file must be there after a new boot from the image
  ice     the ICE's commands through the TCP door while the disk is in use
IMAGE is a NitrOS-9 Level 1 image; it is copied, not changed.
"""
import os
import random
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
LIMIT = 120
DATE = "Time ?\t2026/10/30 12:00:00\n"


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def frame(code, data=b""):
    return bytes([0x10, code, len(data)]) + data


class Parser:
    """-> [(code, data)], code None for console bytes"""

    def __init__(self):
        self.buf = b""

    def feed(self, d):
        self.buf += d
        out = []
        while self.buf:
            b = self.buf
            if b[0] != 0x10:
                n = (b + b"\x10").index(b"\x10")
                out.append((None, b[:n]))
            elif len(b) < 2 or b[1] != 0x10 and (len(b) < 3 or len(b) < 3 + b[2]):
                break
            elif b[1] == 0x10:
                n = 2
                out.append((None, b"\x10"))
            else:
                n = 3 + b[2]
                out.append((b[1], b[3:n]))
            self.buf = b[n:]
        return out


class Sim:
    def __init__(self, path):
        self.port = free_port()
        path = os.path.abspath(path)
        self.p = subprocess.Popen([path, "-t", str(self.port)], cwd=os.path.dirname(path), stderr=subprocess.DEVNULL)
        time.sleep(0.5)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.p.kill()
        self.p.wait()


class Noise:
    """A line that damages and loses the disk's frames, one in 33."""

    def __init__(self, to):
        self.rng, self.hurt = random.Random(1), 0
        self.s = socket.create_server(("127.0.0.1", 0))
        self.port, self.to = self.s.getsockname()[1], to
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        a, _ = self.s.accept()
        b = socket.create_connection(("127.0.0.1", self.to))
        for x, y in ((a, b), (b, a)):
            x.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            threading.Thread(target=self.copy, args=(x, y), daemon=True).start()

    def copy(self, x, y):
        parser = Parser()
        try:
            while d := x.recv(4096):
                for code, data in parser.feed(d):
                    if code is None:
                        y.sendall(data.replace(b"\x10", b"\x10\x10"))
                        continue
                    f = bytearray(frame(code, data))
                    k = self.rng.random() if code in (0x81, 0x82, 0x91, 0x92) else 1
                    self.hurt += k < 0.03
                    if k < 0.02:
                        f[self.rng.randrange(3, len(f))] ^= 1 << self.rng.randrange(8)
                    if not 0.02 <= k < 0.03:
                        y.sendall(f)
        except OSError:
            pass


class Program:
    """tn20k on the image, its console kept."""

    def __init__(self, path, port, image, script, *args):
        self.text, self.script = b"", tempfile.NamedTemporaryFile("w", suffix=".tsv")
        self.script.write(script)
        self.script.flush()
        self.ice_port = free_port()
        self.p = subprocess.Popen([path, "--port", f"tcp:127.0.0.1:{port}", "--disk", image, "--ice-port", str(self.ice_port),
                                   "--script", self.script.name, *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.err = b""
        self.threads = [threading.Thread(target=self.read_out), threading.Thread(target=self.read_err)]
        for t in self.threads:
            t.start()

    def read_out(self):
        while d := os.read(self.p.stdout.fileno(), 4096):
            self.text += d

    def read_err(self):
        while d := os.read(self.p.stderr.fileno(), 4096):
            self.err += d

    def wait(self, what):
        end = time.time() + LIMIT
        while what not in self.text:
            if time.time() > end or self.p.poll() is not None and what not in self.text:
                self.kill()
                sys.exit(f"FAIL: no {what!r}: {self.err!r} console {self.text[-600:]!r}")
            time.sleep(0.02)

    def ends(self):
        try:
            rc = self.p.wait(LIMIT)
        except subprocess.TimeoutExpired:
            rc = "timeout"
        self.kill()
        if rc != 0:
            sys.exit(f"FAIL: exit {rc}: {self.err!r} console {self.text[-600:]!r}")
        assert b"921600 baud" in self.err, self.err
        return self.err.decode().split("[")[-1].strip("]\n")

    def kill(self):
        self.p.kill()
        self.p.wait()
        for t in self.threads:
            t.join()


def ice(p):
    for _ in range(50):             # the program is still starting
        try:
            c = socket.create_connection(("127.0.0.1", p.ice_port))
            break
        except ConnectionRefusedError:
            time.sleep(0.1)
    c.settimeout(20)
    parser, kept = Parser(), []

    def get(want):
        while True:
            for i, (k, d) in enumerate(kept):
                if k == ord(want):
                    del kept[i]
                    return d
            d = c.recv(4096)
            assert d, "the door closed"
            kept.extend(e for e in parser.feed(d) if e[0] is not None)

    def ask(code, data=b"", want="k"):
        c.sendall(frame(ord(code), data))
        return get(want)

    assert ask("I", want="i")[0] == 0x09
    for n in range(20):             # stop, look, step and go on, all through the boot
        ask("H")
        assert get("S")[0] == 1
        r = ask("R", want="r")
        pc = r[12:14]
        assert len(r) == 14 and ask("Q", want="q")[2:4] == pc
        assert len(ask("M", b"\0\0" + pc + b"\x40", "m")) == 64
        if n % 4 == 0:
            ask("T")
            assert get("S")[0] == 3
        ask("G")
        time.sleep(0.3)
    p.wait(b"OS9:")
    ask("H")
    get("S")
    pc = ask("R", want="r")[12:14]
    ask("B", b"\0\1\0" + pc)        # a breakpoint where the CPU idles
    ask("G")
    c.sendall(b"\r")
    assert get("S")[:3] == b"\2" + pc
    ask("B", b"\0\0\0\0\0")
    ask("G")
    for b in b"echo still alive\r":  # typed through the door
        c.sendall(bytes([b]))
        time.sleep(0.03)
    p.wait(b"\nstill alive")


def main():
    what, sim_path, tn20k, src = sys.argv[1:5]
    t0, extra = time.time(), ""
    with tempfile.TemporaryDirectory() as d:
        img = f"{d}/disk.img"
        shutil.copy(src, img)
        with Sim(sim_path) as sim:
            if what in ("boot", "noise"):
                script = "".join(ln for ln in open(f"{HERE}/nitros9-basic09.tsv") if not ln.startswith("CamelForth"))
                noise = Noise(sim.port) if what == "noise" else None
                extra = Program(tn20k, noise.port if noise else sim.port, img, script, "--until", "\n42").ends()
                if noise:
                    assert noise.hurt > 5
                    extra += f", {noise.hurt} frames damaged"
            elif what == "ice":
                p = Program(tn20k, sim.port, img, DATE)
                try:
                    ice(p)
                finally:
                    p.kill()
            elif what == "write":
                p = Program(tn20k, sim.port, img, DATE + "OS9:\techo hello from the pc disk >t1\n")
                p.wait(b">t1")
                time.sleep(0.3)     # in the middle of it
                p.kill()
                time.sleep(1)
                extra = Program(tn20k, sim.port, img, "\t\nOS9:\tlist t1\n", "--no-reset", "--until", "\nhello from the pc disk").ends()
            else:
                sys.exit(__doc__)
        if what == "write":
            with Sim(sim_path) as sim:
                Program(tn20k, sim.port, img, DATE + "OS9:\tlist t1\n", "--until", "\nhello from the pc disk").ends()
        same = open(img, "rb").read() == open(src, "rb").read()
        assert same == (what != "write"), "the image"
    print(f"{what}: ok ({extra}), {time.time() - t0:.0f} s")


main()
