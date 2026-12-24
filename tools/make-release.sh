#!/bin/sh
# make-release.sh VERSION: dist/ with the files of a GitHub release.
# Run in WSL after Gowin EDA made the bitstream (m6809/build.tcl). Uses
# Windows' cargo, and the boot ROM and its source from the NitrOS-9 kit (KIT).
set -eu
cd "$(dirname "$0")/.."
V=$1
KIT=${KIT:-../rs6809/reference/nitros9-basic09-starter-kit}
FS=impl/pnr/rs6809fpga_6809.fs
[ -z "$(git status --porcelain)" ] || { echo "commit first: the release names its source" >&2; exit 1; }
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
rm -rf dist
mkdir -p dist/$N/LICENSES
D=dist/$N
cp $BIN/tn20k.exe $BIN/tn20k-gui.exe $FS $D/
sed 's/$/\r/' tools/release-readme.txt > $D/README.txt
sed "s/@TAG@/$V/; s/@COMMIT@/$(git rev-parse HEAD)/; s/\$/\r/" tools/release-licenses.txt > $D/LICENSES/README.txt
cp LICENSE $D/LICENSES/GPL-3.0.txt
cp common/LICENSE.spleen $D/LICENSES/spleen.txt
(cd host && python3 ../tools/licenses.py) > $D/LICENSES/THIRD-PARTY.txt
cp -r $KIT/multicomp6809/camelforth $D/LICENSES/camelforth-6809
cp $KIT/nitros9-runtime/6809M.bin $D/LICENSES/camelforth-6809/
chmod -R u+w,a+rX,a-x+X $D
cp $D/$(basename $FS) dist/
(cd dist && python3 -m zipfile -c $N.zip $N && sha256sum $N.zip rs6809fpga_6809.fs > SHA256SUMS && cat SHA256SUMS)
