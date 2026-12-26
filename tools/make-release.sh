#!/bin/sh
# make-release.sh VERSION: dist/ with the files of a GitHub release.
# Run in WSL after Gowin EDA made the bitstream (m6809/build.tcl). Uses
# Windows' cargo, the boot ROM and its source from the NitrOS-9 kit (KIT), and
# what fuzix6809/build.sh made (FUZIX_OUT). The ku compiler and TurboKu go onto
# FUZIX's disk from TURBOKU, a clone of https://github.com/jl1nie/turboku, with
# FUZIX's ucp and fsck (FUZIX_TOOLS, its directory Standalone after a build).
# FUZIX_SRC is WORK/fuzix6809-source of that build.sh run: its library and docker
# image make the C programs that ku runs against.
# DIST: another directory than dist, which is made anew.
set -eu
cd "$(dirname "$0")/.."
V=$1
KIT=${KIT:-../rs6809/reference/nitros9-basic09-starter-kit}
FUZIX_OUT=${FUZIX_OUT:?the output directory of fuzix6809/build.sh}
FUZIX_SRC=${FUZIX_SRC:?WORK/fuzix6809-source of fuzix6809/build.sh}
TURBOKU=${TURBOKU:-../turboku}
FUZIX_TOOLS=$(realpath "${FUZIX_TOOLS:-../rs6809/reference/FUZIX/Standalone}")
DIST=${DIST:-dist}
FS=impl/pnr/rs6809fpga_6809.fs
[ -z "$(git status --porcelain)" ] || { echo "commit first: the release names its source" >&2; exit 1; }
[ -z "$(git -C "$TURBOKU" status --porcelain)" ] && [ -n "$(git -C "$TURBOKU" branch -r --contains HEAD)" ] || { echo "commit and push $TURBOKU first: the release names its source" >&2; exit 1; }
# FUZIX must come from the files here
for f in build.sh split.py Dockerfile multicomp09.patch; do
	tar xzOf "$FUZIX_OUT/fuzix6809-source.tar.gz" fuzix6809-source/$f | cmp - fuzix6809/$f
	cmp "$FUZIX_SRC/$f" fuzix6809/$f
done
# the bitstream must be newer than all that goes into it
NEW=$(find common m6809 -name '*.v' -newer $FS -o -name '*.vhd' -newer $FS -o -name '*.hex' -newer $FS -o -name '*.cst' -newer $FS -o -name '*.sdc' -newer $FS -o -name '*.tcl' -newer $FS)
[ -z "$NEW" ] || [ -n "${FS_CHECKED:-}" ] || { echo "newer than the bitstream: $NEW" >&2; exit 1; }
python3 tools/bin2hex.py $KIT/nitros9-runtime/6809M.bin build/rom.check 8192
cmp build/rom.check m6809/rom6809.hex

CARGO=${CARGO_EXE:-$(ls /mnt/c/Users/*/.cargo/bin/cargo.exe | head -1)}
M=$(wslpath -w host/Cargo.toml)
T=$(wslpath -w host)'\target\release-windows'
H=$(wslpath -w "$(dirname "$(dirname "$(dirname "$CARGO")")")")
# The C runtime goes in, as not every PC has it; this PC's paths stay out.
FLAGS="'-Ctarget-feature=+crt-static', '--remap-path-prefix=$H=home', '--remap-path-prefix=$(wslpath -w host)=host'"
(cd /mnt/c && "$CARGO" build --release --locked --features gui --bins --manifest-path "$M" --target-dir "$T" \
	--target x86_64-pc-windows-msvc --config "target.x86_64-pc-windows-msvc.rustflags=[$FLAGS]")
BIN=host/target/release-windows/x86_64-pc-windows-msvc/release

for u in "$(id -un)" "$(basename "$(dirname "$(dirname "$(dirname "$CARGO")")")")"; do
	! grep -qaiF -e "\\$u\\" -e "/$u/" $BIN/tn20k.exe $BIN/tn20k-gui.exe || { echo "the programs name the user $u" >&2; exit 1; }
done

N=tn20k-$V-windows-x64
rm -rf "$DIST"
mkdir -p $DIST/$N/LICENSES
D=$DIST/$N
cp $BIN/tn20k.exe $BIN/tn20k-gui.exe $FS $D/
sed 's/$/\r/' tools/release-readme.txt > $D/README.txt
sed "s/@TAG@/$V/; s/@COMMIT@/$(git rev-parse HEAD)/; s/@KU@/$(git -C "$TURBOKU" rev-parse HEAD)/; s/\$/\r/" tools/release-licenses.txt > $D/LICENSES/README.txt
cp LICENSE $D/LICENSES/GPL-3.0.txt
cp common/LICENSE.spleen $D/LICENSES/spleen.txt
(cd host && python3 ../tools/licenses.py) > $D/LICENSES/THIRD-PARTY.txt
cp -r $KIT/multicomp6809/camelforth $D/LICENSES/camelforth-6809
cp $KIT/nitros9-runtime/6809M.bin $D/LICENSES/camelforth-6809/
chmod -R u+w,a+rX,a-x+X $D
cp $D/$(basename $FS) $DIST/

# FUZIX, in the Windows archive and alone for the others
Z=$DIST/fuzix6809
G=https://github.com/jl1nie/rs6809-fpga
mkdir $Z
cp "$FUZIX_OUT/fuzix6809-games.img" $Z/
SYS=$(realpath "$FUZIX_OUT/fuzix6809-system.img")
IMG=$(realpath $Z)/fuzix6809-system.img
RACE=$(mktemp -d)
trap 'rm -rf "$RACE"' EXIT
sh "$TURBOKU/demo/race/c/build.sh" "$FUZIX_SRC" "$RACE"
(cd "$TURBOKU" && cargo build --release --locked && sh demo/disk.sh "$SYS" "$FUZIX_TOOLS" "$IMG" "$RACE")
cp "$TURBOKU/LICENSE" $Z/TURBOKU-LICENSE.txt
for f in LICENCE CREDITS; do tar xzOf "$FUZIX_OUT/fuzix6809-source.tar.gz" fuzix6809-source/$f > $Z/FUZIX-$f.txt; done
# the manuals' links to each other, and those into the project
sed "s|(ja/manual.md)|(manual-ja.md)|; s|(\.\./README.md|($G/blob/$V/README.md|g; s|(\.\./fuzix6809)|($G/tree/$V/fuzix6809)|; s|(\(\.\./\)*tn20k-gui.png)|($G/raw/$V/docs/tn20k-gui.png)|" docs/manual.md > $Z/manual.md
sed "s|(\.\./manual.md)|(manual.md)|; s|(README.md|($G/blob/$V/docs/ja/README.md|g; s|(\.\./\.\./fuzix6809)|($G/tree/$V/fuzix6809)|; s|(\(\.\./\)*tn20k-gui.png)|($G/raw/$V/docs/tn20k-gui.png)|" docs/ja/manual.md > $Z/manual-ja.md
cp $Z/*.img $Z/manual*.md $D/
cp $Z/FUZIX-*.txt $Z/TURBOKU-LICENSE.txt $D/LICENSES/
cp "$FUZIX_OUT/fuzix6809-source.tar.gz" $DIST/
(cd $DIST && python3 -m zipfile -c $N.zip $N && python3 -m zipfile -c fuzix6809.zip fuzix6809 && sha256sum $N.zip fuzix6809.zip fuzix6809-source.tar.gz rs6809fpga_6809.fs > SHA256SUMS && cat SHA256SUMS)
