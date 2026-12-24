#!/usr/bin/env python3
"""term_test.py SIM_TERM [CASES] [SEED] - the HDMI console against pyte.

Random mixes of text, control codes and ANSI sequences go to the simulated
terminal and to pyte (pip install pyte); the text and attributes read off
the picture must be the same. A few fixed cases cover what pyte does not do
(FF clears, SCROLL up/down, DEC wrap details, code page 437).
"""
import os
import random
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

import pyte

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../tools"))
from screen import read_screen  # noqa: E402


def rand_stream(rng):
    out = []
    for _ in range(rng.randrange(20, 500)):
        k = rng.random()
        n = rng.choice(["", "0", "1", "2", "3", "5", "9", "24", "25", "26", "79", "80", "81", "200", "999"])
        if k < 0.35:
            out.append("".join(chr(rng.randrange(32, 127)) for _ in range(rng.choice([1, 3, 10, 40, 79, 80, 81, 170]))))
        elif k < 0.55:
            out.append(rng.choice(["\r\n", "\n", "\r", "\b", "\t", "\x0b", "\a", "\x7f"]))
        elif k < 0.72:
            out.append(f"\x1b[{rng.randrange(0, 28)};{rng.randrange(0, 84)}{rng.choice('Hf')}")
        elif k < 0.84:
            out.append(f"\x1b[{n}{rng.choice('ABCDEFGd@PXLM')}")
        elif k < 0.89:
            out.append(f"\x1b[{rng.choice(['', '0', '1', '2'])}{rng.choice('JK')}")
        elif k < 0.95:
            out.append(f"\x1b[{';'.join(rng.choice(['', '0', '1', '4', '7', '22', '24', '27', '31', '42', '38;5;1', '48;2;1;4;7']) for _ in range(rng.randrange(1, 4)))}m")
        elif k < 0.97:
            a, b = sorted(rng.sample(range(1, 26), 2))
            out.append(rng.choice(["\x1b[r", f"\x1b[{a};{b}r"]))
        else:
            out.append(rng.choice(["\x1bM", "\x1bD", "\x1b7", "\x1b8", "\x1b[?25l", "\x1b(B"]))
    # the cursor off, so that it does not cover a cell's attributes
    return "".join(out) + "\x1b[?25l"


class Screen(pyte.Screen):
    """pyte, with the rules of a VT100 and xterm where pyte has its own."""

    def __init__(self):
        super().__init__(80, 25)
        self.saved = None

    def _range(self):
        return self.margins or pyte.screens.Margins(0, 24)

    # up and down stop at a margin only when it is on the way
    def cursor_up(self, count=None):
        top = self._range().top
        self.cursor.y = max(self.cursor.y - (count or 1), top if self.cursor.y >= top else 0)

    def cursor_down(self, count=None):
        bottom = self._range().bottom
        self.cursor.y = min(self.cursor.y + (count or 1), bottom if self.cursor.y <= bottom else 24)

    # setting the region homes the cursor, also when it is the whole screen
    def set_margins(self, top=None, bottom=None):
        super().set_margins(top, bottom)
        self.cursor_position()

    # one saved cursor, which stays saved
    def save_cursor(self):
        self.saved = (self.cursor.x, self.cursor.y, self.cursor.attrs)

    def restore_cursor(self):
        self.cursor.x, self.cursor.y, self.cursor.attrs = self.saved or (0, 0, self.default_char)


def _erase(name):
    def f(self, *a, **k):         # erased cells have no attributes
        self.cursor.x = min(self.cursor.x, 79)
        attrs, self.cursor.attrs = self.cursor.attrs, self.default_char
        getattr(pyte.Screen, name)(self, *a, **k)
        self.cursor.attrs = attrs
    return f


def _move(name):
    base = getattr(Screen, name)

    def f(self, *a, **k):         # everything but text and SGR ends a pending wrap
        if name.endswith("_lines") and not self._range().top <= self.cursor.y <= self._range().bottom:
            return                # outside the region: nothing happens
        self.cursor.x = min(self.cursor.x, 79)
        for y in range(25):       # pyte's delete_lines misses rows never written
            self.buffer[y]
        base(self, *a, **k)
    return f


for n in ("erase_in_line", "erase_in_display", "erase_characters"):
    setattr(Screen, n, _erase(n))
for n in ("cursor_up", "cursor_down", "cursor_to_line", "index", "reverse_index", "linefeed", "tab", "backspace",
          "insert_characters", "delete_characters", "insert_lines", "delete_lines"):
    setattr(Screen, n, _move(n))


def by_pyte(text):
    s = Screen()
    pyte.Stream(s).feed(text)
    return [[(ord(c.data), c.bold, c.underscore, c.reverse) for c in (s.buffer[y][x] for x in range(80))] for y in range(25)]


def visible(code, bold, ul, inv):
    if code == 95 and ul:         # looks the same as an underlined space
        code = 32
    if code == 32 and not ul and not inv:
        bold = False              # nothing there to be bright
    return code, bold, ul, inv


def plain(*lines):
    return [[(b, False, False, False) for b in (ln.ljust(80))] for ln in list(lines) + [b""] * (25 - len(lines))]


FIXED = {
    "ff": (b"junk\r\nmore\x0cclean", plain(b"clean")),
    "wrap": (b"x" * 80 + b"\r\nnext", plain(b"x" * 80, b"next")),
    "nowrap": (b"\x1b[?7l" + b"a" * 90 + b"z\x1b[?7h", plain(b"a" * 79 + b"z")),
    "scroll": (b"\r\n".join(b"%d" % i for i in range(30)), plain(*[b"%d" % i for i in range(5, 30)])),
    "su": (b"1\r\n2\r\n3\x1b[2S", plain(b"3")),
    "sd": (b"1\r\n2\r\n3\x1b[2T", plain(b"", b"", b"1", b"2", b"3")),
    "cp437": (bytes(range(128, 208)) + bytes(range(208, 255)), None),
    "osc": (b"\x1b]0;title\x07A\x1bPxx\x1b\\B\x1b[>1cC\x1b[cD", plain(b"ABCD")),
    "nel": (b"ab\x1bEcd", plain(b"ab", b"cd")),
    "many": (b"\x1b[" + b"1;" * 15 + b"0;7mA", plain(b"A")),
}


def main():
    sim = os.path.abspath(sys.argv[1])
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 400
    seed = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    cases = [(n, b + b"\x1b[?25l", w) for n, (b, w) in FIXED.items()]
    for i in range(count):
        t = rand_stream(random.Random(f"{seed}/{i}"))
        cases.append((f"random {seed}/{i}", t.encode(), by_pyte(t)))
    with tempfile.TemporaryDirectory() as d:
        def run(chunk):
            args = []
            for i in chunk:
                open(f"{d}/{i}.in", "wb").write(cases[i][1])
                args += [f"{d}/{i}.in", f"{d}/{i}.ppm"]
            p = subprocess.run([sim] + args, cwd=os.path.dirname(sim), capture_output=True, text=True)
            return p.returncode, p.stderr
        jobs = min(8, os.cpu_count() or 1)
        with ThreadPoolExecutor(jobs) as ex:
            for rc, err in ex.map(run, [range(k, len(cases), jobs) for k in range(jobs)]):
                if rc:
                    sys.exit(f"simulation failed: {err}")
        bad = 0
        for i, (name, data, want) in enumerate(cases):
            got = read_screen(f"{d}/{i}.ppm")
            want = want and [[visible(*c) for c in r] for r in want]
            if name == "cp437":      # glyphs that look the same share a code
                ok = sum(c[0] != 32 for r in got for c in r) >= 126 - 3
            else:
                ok = got == want
            if not ok:
                bad += 1
                print("FAIL", name)
                if bad <= 3 and want:
                    for y in range(25):
                        diff = [x for x in range(80) if got[y][x] != want[y][x]]
                        if diff:
                            print(f"  row {y} col {diff[0]} ({len(diff)}): got {got[y][diff[0]]} want {want[y][diff[0]]}")
                    print("  tail", data[-200:])
    print(f"{len(cases) - bad} of {len(cases)} screens as expected")
    sys.exit(bad != 0)


main()
