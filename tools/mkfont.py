#!/usr/bin/env python3
"""mkfont.py spleen-8x16.bdf OUT.hex - the HDMI console's font ROM.

256 characters in code page 437 order, 16 bytes each (top row first, bit 7
the leftmost pixel), one byte per line for $readmemh. Codes 0-31 and 127 are
blank: the terminal never stores them. The font is Spleen 8x16 (BSD-2-Clause,
common/LICENSE.spleen), https://github.com/fcambus/spleen
"""
import sys


def read_bdf(path):
    glyphs, code, rows, box, asc = {}, None, None, None, None
    for line in open(path, encoding="utf-8"):
        w = line.split()
        if not w:
            continue
        if w[0] == "FONT_ASCENT":
            asc = int(w[1])
        elif w[0] == "ENCODING":
            code = int(w[1])
        elif w[0] == "BBX":
            box = list(map(int, w[1:5]))
        elif w[0] == "BITMAP":
            rows = []
        elif w[0] == "ENDCHAR":
            cell = [0] * 16
            top = asc - box[3] - box[1]
            for i, r in enumerate(rows):
                if 0 <= top + i < 16:
                    cell[top + i] = (r >> box[2]) & 0xFF
            glyphs[code] = cell
            rows = None
        elif rows is not None:
            rows.append(int(w[0], 16))
    return glyphs


def main():
    glyphs = read_bdf(sys.argv[1])
    out, missing = [], []
    for c in range(256):
        cell = [0] * 16
        if c >= 32 and c != 127:
            u = ord(bytes([c]).decode("cp437"))
            if u in glyphs:
                cell = glyphs[u]
            else:
                missing.append(f"{c:02x}=U+{u:04X}")
        out += cell
    with open(sys.argv[2], "w") as f:
        f.write("".join(f"{b:02x}\n" for b in out))
    if missing:
        print("no glyph for", " ".join(missing), file=sys.stderr)


main()
