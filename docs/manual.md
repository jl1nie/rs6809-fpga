English | [日本語](ja/manual.md)

# Using the 6809 machine on a Tang Nano 20K

For the release: the board, a USB cable and a PC. No SD card and no FPGA tools are needed. An HDMI display is optional; it shows the same console in amber.

## 1. Write the machine to the board (once)

1. Connect the board by USB. Windows installs FTDI's driver by itself when it is online; if the board is not found, get it from <https://ftdichip.com/drivers/>.
2. Start `tn20k-gui`, press **Board flash…**, choose a file for what is in the flash now, and write. Keep that file: written back the same way, it restores the maker's design.

With the command line:

```sh
tn20k --save-flash before.bin
tn20k --write-flash rs6809fpga_6809.fs
```

On macOS and Linux this needs [openFPGALoader](https://github.com/trabucayre/openFPGALoader). From now on the board starts as the 6809 machine.

## 2. Start a system

1. FUZIX of the release is in the list at the first start, with its games as the second disk, if the images are in the directory of `tn20k-gui`: go to 3. For another system, **Add…** its disk image (or drop the file on the window).
2. Choose a **Second disk**, if you have one.
3. **Boot**. The program resets the machine, types the word that starts the system (`NITROS9` or `FUZIX`, as the image has it) and answers the questions for the date and time.

![tn20k-gui with FUZIX and its games](tn20k-gui.png)

```sh
tn20k --disk fuzix6809-system.img --disk2 fuzix6809-games.img
tn20k --disk multicomp09-level2-tools.img --disk2 data.dsk
```

| | In the window | Command line |
|---|---|---|
| Try something without changing the images | clear "Keep what the OS writes" | `--discard` |
| Reset | Reset | S2 on the board |
| End | Stop, or close the window | Ctrl-] |

F1-F12, Home, End, Ins, PgUp, PgDn and Alt with a letter send the codes of xterm (F1 `ESC O P`, F9 `ESC [ 2 0 ~`, Alt-F `ESC f`), for programs that use them. F1-F12 with Shift, Alt or Ctrl do so too (Ctrl-F9 `ESC [ 2 0 ; 5 ~`).

The program is the machine's disk: the system stops when it ends. Halt FUZIX first (below).

What each system comes with:

| | FUZIX | NitrOS-9 |
|---|---|---|
| In the release | yes | no, as it carries no explicit licence; [how to get it](../README.md#disk-images) |
| System disk | `fuzix6809-system.img` | an image of Level 1 or Level 2 |
| Second disk | `/dev/hda2`, for example `fuzix6809-games.img` | `/d1`; needs a Level 2 image made with rs6809 after December 25, 2026 |

## 3. FUZIX

FUZIX is a small Unix. Log in as `root`; there is no password.

```text
login: root
# ls /bin /usr/bin
# df
# vi /root/memo
```

**The games** are on the second disk. FUZIX mounts it on `/usr/games` when it starts:

```text
# ls /usr/games
# /usr/games/startrek
```

**Writing programs.** The disk has the compiler for [ku](https://github.com/jl1nie/turboku), a small language for the 6809, and TurboKu, its editor:

```text
# cd /usr/src/ku/examples
# tku hello.ku
```

F9 compiles, F4 runs, F1 shows the keys, Alt-X ends. Without the editor: `ku hello.ku`, then `./hello`. The compiler is written in ku and its source is on the disk: `sh /usr/src/ku/selfhost.sh` makes it anew with itself, twice, and compares (17 minutes from an SD card). `sh /usr/src/ku/race/race.sh` compiles six programs and runs them against the same ones from GCC. [A tour, in Japanese](https://github.com/jl1nie/turboku/blob/main/DEMO.md). Images of v0.1.2 and before do not have ku.

**Before you stop or reset the machine**, end properly:

```text
# reboot
```

When `CamelForth` appears again, everything is on both disks. The program starts FUZIX once more then; press Stop when it asks for the login, or before.

**If it was stopped without that**, the next start checks the disk and asks. Answer both questions with `y` and Enter:

```text
Filesystem was not cleanly unmounted.
Device 0 has fsize = 16384 and isize = 128. Continue? y
Rebuild free list? y
```

It takes about a minute; the machine then starts again by itself. The second disk is checked in the same way, after the questions for the time, and FUZIX then goes on without a new start.

A copy of `fuzix6809-games.img` can also hold your own files; as the second disk it is on `/usr/games` too.

The images of v0.1.1 and before do not mount the second disk by themselves: there, type `mount /dev/hda2 /usr/games` after logging in.

This is FUZIX's Multicomp09 port with four changes: the switch of the memory map is safe from interrupts, `reboot` works, the terminal is set to this console, and the second disk is mounted at the start. The change and the build are in [fuzix6809/](../fuzix6809). Some games of FUZIX are left out, as they are not free software or have no licence of their own.

## 4. NitrOS-9

```text
OS9:dir /dd/cmds
OS9:basic09
```

Ctrl-E stops a program. `edit` is a line editor; the [README](../README.md#nitros-9-without-an-sd-card-6809) has a short session and a BASIC09 demo.

**A disk for your files.** The system disk has only 720 KB. **New…** makes an empty disk of 4 MB (`tn20k --new-disk data.dsk`); choose it as the second disk:

```text
OS9:makdir /d1/WORK
OS9:copy /dd/SOURCES/mandel.c /d1/WORK/mandel.c
OS9:dir /d1/WORK
OS9:free /d1
```

`/d1` is not there on Level 1 images and on Level 2 images made earlier (`ERROR #221`): make a new Level 2 image in rs6809 with `python3 scripts/build-level2-disk.py --tools`. It replaces the old image, so copy your files out first. With your files on `/d1`, a new system image does not touch them.

**Files** shows what is in a NitrOS-9 image and copies files to and from the PC, for the second disk too. Stop the machine first. It cannot look into FUZIX disks.

## 5. When something is wrong

| | |
|---|---|
| "the board does not answer" | Try again once. If it stays, unplug the board's USB cable and plug it in again: its USB chip can stop. After that: is the bitstream written, and is another program using the port? |
| The board is not found | FTDI's driver; another USB cable (some only carry power); `tn20k --list` |
| `FUZIX` or `NITROS9` is typed, but nothing starts | The image is not for this machine; its line in the list must say "boots" |
| The screen stops while the PC program is closed | The machine waits for its disk. Start again |
| The ICE | `rs6809 --fpga tcp:127.0.0.1:6820 --ice` while the program runs |
