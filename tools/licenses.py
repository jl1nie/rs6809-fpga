#!/usr/bin/env python3
"""licenses.py: the licence texts of the Rust crates in the PC programs.
usage: licenses.py [TARGET] > THIRD-PARTY.txt   (in host/, after a build)"""
import json
import pathlib
import subprocess
import sys

ARGS = ["--features", "gui", "--locked"]
TARGET = sys.argv[1] if len(sys.argv) > 1 else "x86_64-pc-windows-msvc"
tree = subprocess.check_output(["cargo", "tree", *ARGS, "--target", TARGET, "-e", "normal", "--prefix", "none", "-f", "{p}"], text=True)
used = {tuple(l.split()[:2]) for l in tree.splitlines() if l.strip()}
meta = json.loads(subprocess.check_output(["cargo", "metadata", *ARGS, "--format-version", "1", "--filter-platform", TARGET]))
texts, bare = {}, []
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if (p["name"], "v" + p["version"]) not in used or p["source"] is None:
        continue
    d = pathlib.Path(p["manifest_path"]).parent
    label = f"{p['name']} {p['version']} ({p['license'] or p['license_file']}) {p['repository'] or ''}"
    found = [f for f in d.rglob("*") if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "OFL", "UFL")) and f.suffix != ".rs"]
    if not found:
        bare.append(label)
    for f in sorted(found):
        texts.setdefault(f.read_text(errors="replace").strip(), []).append(label)
print("The programs contain these Rust crates, each under its own licence.\n")
for t, who in texts.items():
    print("=" * 78 + "\n" + "\n".join(sorted(set(who))) + "\n" + "-" * 78 + "\n" + t + "\n")
if bare:
    print("=" * 78 + "\nNo licence file in the package; the licence is the one named here:\n" + "\n".join(bare))
print(len(used), "crates,", len(bare), "without a text", file=sys.stderr)
