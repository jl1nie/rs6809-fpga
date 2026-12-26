#!/bin/sh
# build.sh OUTDIR: FUZIX for the 6809 machine, from its source, in docker.
#   fuzix6809-system.img      boot sector at $30000, kernel at $30400, root
#                             file system at $31000
#   fuzix6809-games.img       the file system for /usr/games, at $41000
#   fuzix6809-source.tar.gz   the source it is made from
# FUZIX is as upstream has it, but for multicomp09.patch: the kernel's memory
# map switch is safe from interrupts, its reboot (a TODO there) works, the
# terminal is this board's, and the second disk is mounted at the start.
# FUZIX: a clone of https://github.com/EtchedPixels/FUZIX (default: rs6809's).
# WORK: where to build (a new directory; about 700 MB).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
FUZIX=${FUZIX:-$HERE/../../rs6809/reference/FUZIX}
COMMIT=776bfc942c0ce3f5b86e4c48848d154a60ff1cb6
mkdir -p "$1"
OUT=$(cd "$1" && pwd)
WORK=${WORK:-$(mktemp -d)}
T=$WORK/fuzix6809-source
[ ! -e "$T" ] || { echo "$T exists" >&2; exit 1; }
mkdir -p "$T"
git -C "$FUZIX" archive $COMMIT | tar xf - -C "$T"
cd "$T"
patch -s -p1 < "$HERE/multicomp09.patch"
# Not free software, or without a licence of their own: not on the disk, and
# not in the source.
rm -rf Applications/BCPL Applications/cave Applications/games/adv[0-9]* Applications/games/myst[0-9]*
sed -i -E '/\/(adv|myst)[0-9]/d; s/^if-file +adv01/if-file  startrek/' Applications/games/fuzix-games.pkg
sed -i -E 's/(adv|myst)[0-9]+[ab]?\.c//g' Applications/games/Makefile.common
sed -i -E '/^APPS =/s/ cave / /' Applications/Makefile
cp "$HERE/build.sh" "$HERE/split.py" "$HERE/Dockerfile" "$HERE/multicomp09.patch" .
cat > README.rs6809-fpga <<EOF
FUZIX at commit $COMMIT, changed by multicomp09.patch and
without BCPL, cave and the games adv* and myst*, as build.sh does it.
In this tree, build with the commands build.sh runs in docker.
Licences: LICENCE and CREDITS, and the files of each program.
EOF
tar czf "$OUT/fuzix6809-source.tar.gz" --owner=0 --group=0 -C "$WORK" fuzix6809-source

docker build -q -t fuzix6809 - < "$HERE/Dockerfile" > /dev/null
docker run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -v "$T:/f" -v "$WORK:/log" fuzix6809 bash -c '
set -e
export FUZIX_CCOPTS=-O2 PATH=/f/Build/tools:$PATH
cd /f
for t in tools stand ltools kernel libs; do echo "$t"; make TARGET=multicomp09 $t > /log/$t.log 2>&1; done
make -C Kernel/platform/platform-multicomp09 boot.bin > /log/boot.log 2>&1
# some programs do not build for the 6809; the disk goes without them
# The two yacc files of MWC share y.tab.c: one at a time, and first
echo apps
make -C Applications/MWC/cmd -k -f Makefile.6809 FUZIX_ROOT=/f USERCPU=6809 > /log/mwc.log 2>&1 || true
make -k -j6 TARGET=multicomp09 apps > /log/apps.log 2>&1 || true
cd Standalone/filesystem-src
TARGET=multicomp09 CPU=6809 FUZIX_ROOT=/f ./build-filesystem -X /tmp/one.img 256 65535 > /log/fs.log 2>&1
python3 /f/split.py ucp-tmp.txt system.txt games.txt
# 8 and 4 MB: the check after a power cut takes its time for every block
for d in system games; do
	if [ $d = system ]; then size="128 16384"; else size="32 8192"; fi
	../mkfs -X /f/$d.fs $size
	../ucp /f/$d.fs < $d.txt
	../fsck -y /f/$d.fs || [ $? = 1 ] # 1: it changed something
done > /log/disks.log 2>&1'
python3 - "$OUT/fuzix6809-system.img" <<'EOF'
import sys
r = lambda p: open(p, 'rb').read()
boot = r('Kernel/platform/platform-multicomp09/boot.bin')
assert len(boot) == 512 and boot[510:] == b'\x55\xaa'
with open(sys.argv[1], 'wb') as o:
    for lba, d in (0x30000, boot), (0x30400, r('Kernel/fuzix.bin')), (0x31000, r('system.fs')):
        o.seek(lba * 512)
        o.write(d)
    # up to where hda2 would be: there, and no disk
    o.truncate(0x41010 * 512)
EOF
cp games.fs "$OUT/fuzix6809-games.img"
chmod 644 "$OUT"/*
ls -l "$OUT"
