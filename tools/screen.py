#!/usr/bin/env python3
"""screen.py PICTURE.ppm - read the text off a picture of the HDMI console.

Prints the 25 lines. As a module: read_screen(path) -> 25 rows of 80
of (code, bold, underline, reverse) cells.
"""
import os
import sys

FONT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../common/font8x16.hex")
AMBER, BRIGHT, BLACK = b"\xff\xb0\x00", b"\xff\xe0\x90", b"\0\0\0"


def shapes():
    f = [int(x, 16) for x in open(FONT)]
    table = {}
    for c in list(range(32, 127)) + list(range(128, 256)):
        for ul in (False, True):
            rows = []
            for y in range(16):
                v = f[c * 16 + y] << 1
                if 0xC0 <= c <= 0xDF:
                    v |= v >> 1 & 1
                rows.append(0x1FF if ul and y == 14 else v)
            for inv in (False, True):
                key = tuple(r ^ 0x1FF for r in rows) if inv else tuple(rows)
                table.setdefault(key, (c, ul, inv))
    return table


SHAPES = shapes()


def read_screen(path):
    data = open(path, "rb").read()
    head = b"P6\n720 480\n255\n"
    assert data.startswith(head) and len(data) == len(head) + 720 * 480 * 3, "not a 720x480 picture"
    px = data[len(head):]
    assert not any(px[:40 * 2160]) and not any(px[440 * 2160:]), "the borders are not black"
    rows = []
    for r in range(25):
        line = []
        for c in range(80):
            key, colours = [], set()
            for y in range(16):
                o = (40 + r * 16 + y) * 2160 + c * 27
                v = 0
                for x in range(9):
                    p = px[o + x * 3:o + x * 3 + 3]
                    if p != BLACK:
                        colours.add(p)
                    v = v << 1 | (p != BLACK)
                key.append(v)
            assert colours <= {AMBER} or colours <= {BRIGHT}, f"colours {colours}"
            code, ul, inv = SHAPES[tuple(key)]
            line.append((code, BRIGHT in colours, ul, inv))
        rows.append(line)
    return rows


if __name__ == "__main__":
    for row in read_screen(sys.argv[1]):
        print(bytes(c[0] for c in row).decode("cp437").rstrip())
