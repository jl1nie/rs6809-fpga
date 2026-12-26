#!/usr/bin/env python3
"""fuzix_disk_test.py SCENARIO SIM_MC09 TN20K SYSTEM GAMES - FUZIX from disks on
the PC, on the simulated board: is the second disk mounted by itself?

  two     with the games disk: mounted, writable, clean after reboot
  one     without it: no error, no mount, a login
  dirty   the games disk was not unmounted: checked, then mounted writable
The images are copied, not changed. A simulated boot takes minutes. SHOW=1 prints
the console, LIMIT=SECONDS is how long to wait.
"""
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

LIMIT = int(os.environ.get("LIMIT", 900))
FMOD = 512 + 210        # s_fmod in the superblock: 1 dirty, 2 clean


def main():
    what, sim, tn20k, system, games = sys.argv[1:6]
    t0 = time.time()
    script = ""         # tn20k answers for the date and time
    if what == "dirty":
        script += "Continue? \ty\nRebuild free list? \ty\n"
    script += "login:\troot\nWelcome to FUZIX.\tmount; echo hello >/usr/games/t1; cat /usr/games/t1; echo end-$?\n"
    if what != "one":
        script += "end-0\treboot\n"
    until = "end-0" if what == "one" else "CamelForth"
    with tempfile.TemporaryDirectory() as d:
        a, b = shutil.copy(system, d + "/a.img"), shutil.copy(games, d + "/b.img")
        with open(b, "r+b") as f:
            f.seek(FMOD)
            assert f.read(1) != b"\1", "the games image is not clean"
            if what == "dirty":
                f.seek(FMOD)
                f.write(b"\1")
        with open(d + "/s.tsv", "w") as f:
            f.write(script)
        with socket.socket() as s, socket.socket() as t:
            s.bind(("127.0.0.1", 0))
            t.bind(("127.0.0.1", 0))
            port, ice = s.getsockname()[1], t.getsockname()[1]
        sim = os.path.abspath(sim)
        board = subprocess.Popen([sim, "-t", str(port)], cwd=os.path.dirname(sim), stderr=subprocess.DEVNULL)
        time.sleep(0.5)
        args = [tn20k, "--port", f"tcp:127.0.0.1:{port}", "--disk", a, "--ice-port", str(ice), "--script", d + "/s.tsv"]
        if what != "one":
            args += ["--disk2", b]
        p = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        text = b""

        def read():
            nonlocal text
            while c := os.read(p.stdout.fileno(), 4096):
                text += c

        r = threading.Thread(target=read)
        r.start()
        try:
            # the banner comes at the start too: the one after the login counts
            while until.encode() not in text.partition(b"login:")[2]:
                if time.time() - t0 > LIMIT or p.poll() is not None:
                    sys.exit(f"FAIL {what}: no {until!r}: {text[-3000:].decode(errors='replace')}")
                time.sleep(0.05)
        finally:
            for q in (p, board):
                q.kill()
                q.wait()
            r.join()
        text = text.decode(errors="replace").replace("\r", "")
        if os.environ.get("SHOW"):
            print(text)
        mounted = "/dev/hda2 mounted on /usr/games read-write" in text
        assert mounted == (what != "one"), text
        assert "forcing r/o" not in text, text
        assert "Invalid argument" not in text and "not found" not in text, text
        assert ("not cleanly" in text) == (what == "dirty"), text
        if what != "one":
            data = open(b, "rb").read()
            assert data[FMOD] == 2, f"the games disk is not clean: {data[FMOD]}"
            assert b"hello\n" in data, "the file is not on the games disk"
    print(f"{what}: ok, {time.time() - t0:.0f} s")


main()
