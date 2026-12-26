English | [日本語](docs/ja/README.md)

# rs6809-fpga

The machines of [rs6809](https://github.com/jl1nie/rs6809) on a Sipeed Tang Nano 20K (Gowin GW2AR-18), with rs6809's ICE driving the real CPU on the FPGA.

| Machine | CPU | Memory | Devices | Software |
|---|---|---|---|---|
| Multicomp09-compatible | cpu09p (6809), with debug ports | 8 KiB boot ROM, 1 MiB RAM in the SDRAM behind the Multicomp MMU | 6850 ACIA (console: USB serial and 80x25 amber text on HDMI), SD controller, 50 Hz timer | NitrOS-9 Level 1 and Level 2 (1 MiB), FUZIX 0.5 (512 KiB of it); from the PC over USB or the SD card |
| Tiny68K-compatible | fx68k (68000), 8 MHz | 8 MiB RAM in the SDRAM, boot ROM at `$FF0000` | MC68681 DUART (console, second port on GPIO), IDE registers on the SD card | FUZIX 0.5 (kernel built for 8 MiB), CP/M-68K 1.3 |

rs6809's machine models are the specification (`src/machine.rs`, `src/m68k/tiny68k.rs`); the hardware follows them. The plan is in [docs/PLAN.md](docs/PLAN.md) (Japanese), the register tables in [docs/spec-6809.md](docs/spec-6809.md) and [docs/spec-68k.md](docs/spec-68k.md).

## Status

Verified in simulation (Verilator, with models of the SDRAM and of an SD card in 4-bit mode, running the same RTL as the bitstream):

- 6809: CamelForth → NitrOS-9 Level 1 from the kit's SD image → BASIC09, `RUN test` prints `42`.
- 6809: NitrOS-9 Level 2 from rs6809's Level 2 disk (`scripts/build-level2-disk.py`) → `mfree` shows `$FFFFF` and 952k free, the same as rs6809 with `--ram-kb 1024`; `cc1 hello.c` compiles with Microware C on the guest and the program prints `Hello from C: 42` (`make test6809l2`).
- 68000: boot ROM → FUZIX 0.5 kernel built for 8 MiB (`8192KiB total RAM, 8094KiB available to processes`) → `login: root`, shell; CP/M-68K 1.3 from slot 1 → `A>`, `DIR`.
- 68000: FUZIX's second terminal on DUART channel B (`/dev/tty2`): `login: root` there, and `ps` shows the shell on `tty2` (`make test68k-tty2`).
- 6809: the HDMI picture: the text read off the simulated 720x480 frames shows the boot, BASIC09 and `mfree`; the terminal gives the same screens as pyte on random ANSI streams, with the picture decoded from the TMDS symbols (`make testterm`).
- 6809: NitrOS-9 Level 1 from a disk on the PC, without an SD card: boot, writing a file, damaged frames, the PC program killed and restarted, ICE commands at the same time; and `serial_disk.v` alone with random reads and writes on a bad line (`make testdisk`).
- ICE: rs6809 `--fpga tcp:...` against the simulation: console, stop, step, breakpoint in hardware, NitrOS-9 process table (6809) — see `tests/ice_test.py`.

Gowin EDA 1.9.11.03 Education, 6809 machine: 9,080 logic (44%), 2,550 registers (17%), 20 of 46 block RAMs, 36.8 MHz for the 32.4 MHz clock and 117 MHz for the 27 MHz pixel clock. Four endpoints are reported as violated, by 0.6 ns: the release of the HDMI serializers' reset, which happens once at the start. cpu09p's registers change at most every second clock; `m6809/tn20k_6809.sdc` says so.

Earlier, open-source place and route without the HDMI console and the serial disk for the GW2AR-18C (`make check6809`; Yosys and nextpnr-himbaechel): 8,151 LUT4 (39%), 1,976 flip-flops (12%), 7 of 46 block RAMs, maximum 39.6 MHz for the 32.4 MHz clock. The 68000 machine needs sv2v for that check (Yosys cannot read fx68k); MiSTeryNano runs fx68k on this FPGA at 32 MHz with a whole Atari ST around it.

On a Tang Nano 20K (December 24, 2026; the 6809 bitstream loaded into SRAM, no SD card, disk on a Windows PC):

- NitrOS-9 Level 2 boots over the USB serial port; `mfree` shows 952k. From starting `tn20k` to that output: 3.0 s at 921600 baud, 5.7 s at 115200. With read-ahead (four sectors per request, the last 32 kept on the board) `dir` takes 0.24 s instead of 0.49 and `cc1 hello.c` 16 s instead of 27: the board's USB chip hands data to the PC only about every 16 ms, so every request counts.
- NitrOS-9 Level 2 with a second disk (`--disk2`, `/d1`), and FUZIX with its games as `/dev/hda2`: files written there are intact after a reset; `reboot` and the check after an unclean stop work. FUZIX's kernel as upstream has it crashed within a minute of steady disk reads, three times out of three: a timer interrupt between the write to the MMU and the note of it. With the patch it ran 9 minutes.
- NitrOS-9 Level 1: a file written with `echo` and a copy of `basic09` (23 KB) are intact after a reset, the copy byte for byte.
- The console appears in amber on HDMI.

- `tn20k --write-flash` on Windows: the bitstream written to the flash and read back in 37 s; the FPGA then started from the flash and booted NitrOS-9 Level 2.

Not yet tried on the board: the ICE, writing a saved flash back, and the 68000 machine.

## Layout

```
host/     the PC program: console, disk, ICE door (Rust)
common/   the disk on the PC (serial_disk.v), HDMI text console (term80x25.v, tmds_encoder.v, hdmi_out.v, font), SDRAM controller, UART, the ICE link (console + debugger on one serial port), SD (MiSTeryNano's sd_rw.v), PLL, pins
m6809/    cpu09p_dbg.vhd (cpu09p with debug ports), Multicomp devices, ICE engine (dbg6809.v), SoC, top, build.tcl
m68k/     fx68k (vendored), DUART, IDE-on-SD bridge, ICE debug unit and engine, SoC, top, build.tcl, rom/ (boot ROM, ICE stub)
sim/      Verilator testbenches, SDRAM model, SD card model, serial port on stdio or TCP
fuzix6809/ FUZIX for the 6809 machine: the patch and the build
tools/    make-release.sh, patch-cpu09p.py, bin2hex.py, mksd68k.py (68000 SD card image), oss-check.sh
examples/ mandelbrot.tsv, a demo for tn20k --script
tests/    console scripts, ice_test.py
```

## Without building anything (Windows)

**[The manual](docs/manual.md)** goes from the first connection to FUZIX and NitrOS-9 with a second disk. In short:

A [release](https://github.com/jl1nie/rs6809-fpga/releases) has the 6809 machine's bitstream and the PC programs. Neither Gowin EDA nor other tools are needed:

1. Connect the board by USB. Windows installs FTDI's driver by itself when it is online; if no board is found, get it from [FTDI](https://ftdichip.com/drivers/).
2. In `tn20k-gui`, "Board flash…" saves what is in the board's flash and writes the bitstream there. From then on the board starts as the 6809 machine. The saved file, chosen as the bitstream, puts the old contents back.
3. Add a disk image and press "Boot". The release has FUZIX with the [ku](https://github.com/jl1nie/turboku) compiler and its editor TurboKu: `fuzix6809-system.img`, and the games as a second disk.

The same with the command line: `tn20k --save-flash before.bin`, then `tn20k --write-flash rs6809fpga_6809.fs`. For macOS (Apple silicon) and Linux the release has the programs without the bitstream, which is a file of its own there; they write the flash with [openFPGALoader](https://github.com/trabucayre/openFPGALoader). These two have not been tried with a board.

### Disk images

FUZIX for the 6809 machine is in the release, with its source; `sh fuzix6809/build.sh OUTDIR` makes it from upstream's (in docker, about a minute). It is FUZIX's Multicomp09 port with one patch, `fuzix6809/multicomp09.patch`. `tools/make-release.sh` puts ku and TurboKu on that disk with `demo/disk.sh` of [turboku](https://github.com/jl1nie/turboku).

NitrOS-9 carries no explicit licence, so it is not in the release. A Level 1 disk with BASIC09 is in the [NitrOS-9 kit](https://raw.githubusercontent.com/kyo-ta04/nitros9-basic09-starter-kit/bf60370cfa180636cde3ee305d089d94872de82a/nitros9-runtime/NOS9_mc09_basic09.dsk); the Level 2 disk is built in rs6809 with `python3 scripts/build-level2-disk.py --tools`.

## Building

Tools: Gowin EDA (Education edition is enough, `gw_sh`), Python 3, binutils for m68k (`apt install binutils-m68k-linux-gnu`) for the 68000 ROMs. For the simulation: Verilator 5, GHDL 4 and a C++ compiler.

```sh
# 6809: the boot ROM is CamelForth, the NitrOS-9 kit's 6809M.bin (rs6809's setup.sh fetches it)
make rom6809 ROM=../rs6809/artifacts/nitros9/6809M.bin
gw_sh m6809/build.tcl          # impl/pnr/rs6809fpga_6809.fs

# 68000
make rom68k
gw_sh m68k/build.tcl           # impl/pnr/rs6809fpga_68k.fs

openFPGALoader -b tangnano20k impl/pnr/rs6809fpga_6809.fs        # SRAM (or -f for flash)
```

With Gowin's `programmer_cli` on Windows, name the JTAG side of the board's USB port: `--scan-cables` lists two locations, and the tool hangs on the UART's (433 was JTAG and 434 the UART here):

```sh
programmer_cli --device GW2AR-18C --cable-index 4 --location 433 --operation_index 0                      # must show ID 0x0000081B
programmer_cli --device GW2AR-18C --cable-index 4 --location 433 --operation_index 2 --fsFile FILE.fs     # SRAM
```

`make check6809` / `make check68k` synthesize and place both designs with the open-source tools (Yosys, nextpnr-himbaechel) to see the resources and timing without Gowin EDA.

## SD cards

6809: write the NitrOS-9 image from sector 0, as rs6809 uses it (Level 1 from the kit, or the Level 2 disk built in rs6809 with `python3 scripts/build-level2-disk.py --tools`):

```sh
sudo dd if=../rs6809/artifacts/nitros9/multicomp09_sd.img of=/dev/sdX bs=1M conv=fsync     # Level 1
sudo dd if=../rs6809/artifacts/level2-tools/multicomp09-level2-tools.img of=/dev/sdX bs=1M conv=fsync  # Level 2
```

Both boot from the same ROM: type `NITROS9` at CamelForth.

68000: the card has four slots of 512 MiB; the boot ROM asks which one (default 0 after 2 s). `tools/mksd68k.py` builds the image:

```sh
# in rs6809: the FUZIX kernel for 8 MiB, and the CP/M BIOS whose TPA ends at $800000
sh scripts/build-fuzix-tiny68k.sh --tn20k        # artifacts/fuzix68k-tn20k/disk.img (./setup.sh fetches it from the release)
python3 scripts/build-cpm68k-bios.py --tn20k     # examples/cpm68k/bios-tn20k.sr
# here
python3 tools/mksd68k.py sd68k.img \
  0=fuzix:../rs6809/artifacts/fuzix68k-tn20k/disk.img \
  1=cpm:../rs6809/artifacts/cpm68k/a.img:../rs6809/artifacts/cpm68k/dist/DISK8/CPM15000.SR,../rs6809/examples/cpm68k/bios-tn20k.sr
sudo dd if=sd68k.img of=/dev/sdX bs=1M conv=sparse,fsync
```

Disk writes go to the card. Keep a copy of the images to write back.

## Using it

### NitrOS-9 without an SD card (6809)

`host/` is a program for the PC (Rust; Windows and Linux) that is console, disk and ICE door at once, over the board's own USB serial port:

```sh
cd host && cargo build --release
./target/release/tn20k --disk ../../rs6809/artifacts/level2-tools/multicomp09-level2-tools.img
```

It finds the board, resets it, types `NITROS9` at the CamelForth prompt (also after S2) and serves the image in place of the SD card, 921600 baud by default. The guest sees the same SD controller, so ROM, drivers and images are unchanged. Writes go to the image (`--discard`: they do not). Damaged or lost transfers are repeated; if the program stops, the machine waits at its next disk access until it runs again (`--no-reset`). S1 returns to the SD card and 115200 baud. The ICE connects to the program: `rs6809 --fpga tcp:127.0.0.1:6820 --ice`. The protocol is described in `common/serial_disk.v`; this `tn20k` also serves a board with an older bitstream, but an older `tn20k` does not know the new one.

Use the Level 2 disk made in rs6809 with `python3 scripts/build-level2-disk.py --tools`: BASIC09, Microware C, the line editor `edit`, and `dir`, `list`, `copy`, `makdir`, `free` and others; `basic09`, `cc1`, `edit` and most of these were tried on the board. It asks for the time at boot, which `tn20k` answers from the PC's clock (`--no-clock`: it does not). Without `--tools` the disk has only a few commands. A short session with `edit` (a space before a line adds it):

```text
OS9:edit /dd/memo
E: first line
E:^
E:l*
E:c/first/FIRST/
E:q
```

### The window: `tn20k-gui`

The same as `tn20k` with a window (Windows and Linux; `make gui`, or `cargo build --release --features gui` in `host/`):

![tn20k-gui](docs/tn20k-gui.png)

- **Images**: a list of your NitrOS-9 and FUZIX images; boot any of them, make copies, give it a second disk (`--disk2`), make an empty one for NitrOS-9 (`--new-disk`). Both card images (`.img`) and bare OS-9 disks (`.dsk`, 256-byte sectors) work, also with `tn20k --disk`. Without "Keep what the OS writes" changes are lost at the end.
- **Screen**: the console, drawn with the font of the HDMI output. The question for the time at boot is answered from the PC's clock.
- **Files**: look into a NitrOS-9 image, copy files to and from the PC, make directories, delete. Line ends of texts are converted (OS-9 uses CR). The image the machine is using is locked; stop first. The changes go straight into the file: work on a copy.

Keys go to NitrOS-9 as they are: Ctrl-E stops a program (Ctrl-C too, but BASIC09 ignores it). Ctrl-S and Ctrl-Q do not hold the output, as the console's descriptor has flow control off.

### Demo: a Mandelbrot set in BASIC09

BASIC09 on NitrOS-9 draws a Mandelbrot set in characters, on the PC's terminal and in amber on HDMI. `tn20k` can do all of it: boot, start BASIC09, type the program in and run it. About 36 seconds on the board:

```sh
tn20k --disk multicomp09-level2-tools.img --discard --script examples/mandelbrot.tsv --until Ready
```

`--discard` leaves the disk image as it is. Without `--script` you type it yourself: start `tn20k --disk multicomp09-level2-tools.img`, wait for `OS9:`, and enter (BASIC09 prompts with `B:`, its editor with `E:`):

```text
OS9:basic09
B:e mandel
10 DIM X,Y,I:INTEGER
20 DIM A,B,T,CA,CB:REAL
30 FOR Y=-11 TO 11
40 FOR X=-39 TO 39
50 CA=X*.0458
60 CB=Y*.0909
70 A=CA
80 B=CB
90 FOR I=0 TO 15
100 T=A*A-B*B+CA
110 B=2.*A*B+CB
120 A=T
130 IF A*A+B*B>4. THEN 180
140 NEXT I
150 PRINT " ";
160 GOTO 210
180 IF I<=9 THEN 200
190 I=I+7
200 PRINT CHR$(48+I);
210 NEXT X
220 PRINT
230 NEXT Y
240 END
q
B:run mandel
```

What the real board drew:

```text
000000011111111111111111122222233347E7AA322222111100000000000000000000000000000
000001111111111111111122222222333568DF85433222211111100000000000000000000000000
0001111111111111111122222223334469      643333222111110000000000000000000000000
0111111111111111122222223344455679     C765444432211111100000000000000000000000
11111111111111122222333345C D9B          E 8778D5321111110000000000000000000000
111111111111222333333344569                    95332111111000000000000000000000
111111112224444333344456                       75432211111100000000000000000000
11222222334886569865566A                        E832211111110000000000000000000
2222233334568D F    D99D                        8532221111111000000000000000000
22233333466CF         E                         8432221111111000000000000000000
234444568 FE                                    5432221111111000000000000000000
                                              864332221111111000000000000000000
234444568 FE                                    5432221111111000000000000000000
22233333466CF         E                         8432221111111000000000000000000
2222233334568D F    D99D                        8532221111111000000000000000000
11222222334886569865566A                        E832211111110000000000000000000
111111112224444333344456                       75432211111100000000000000000000
111111111111222333333344569                    95332111111000000000000000000000
11111111111111122222333345C D9B          E 8778D5321111110000000000000000000000
0111111111111111122222223344455679     C765444432211111100000000000000000000000
0001111111111111111122222223334469      643333222111110000000000000000000000000
000001111111111111111122222222333568DF85433222211111100000000000000000000000000
000000011111111111111111122222233347E7AA322222111100000000000000000000000000000
```

The digits (0-9, then A-F) count the steps until a point escapes; blank points did not in 16. The picture is 79 x 23, so that it stays on the 80x25 screen together with the next prompt. For another part of the set, change the factors in lines 50 and 60 or add an offset, for example `CA=X*.02-.75`.

To keep the program, run `tn20k` without `--discard`, on a copy of the image. In BASIC09, `save` writes it to the disk; after a reset, `load` brings it back (`bye` leaves BASIC09):

```text
B:save mandel
B:bye
OS9:basic09
B:load mandel
B:run mandel
```

### Terminal, buttons and LEDs

The console is the Tang Nano 20K's USB serial port (the BL616's second interface, `/dev/ttyUSB1` on Linux), 115200 8N1. A terminal program works as it is; the one difference is that a byte 0x10 (Ctrl-P) is sent and shown doubled, because the same port also carries the debugger.

### HDMI console (6809)

The console's output also appears on the HDMI connector: 80x25 characters in amber, 720x480 at 60 Hz (DVI signalling, no audio). It is a terminal in hardware (`common/term80x25.v`), so NitrOS-9 needs no driver and the USB serial port and the ICE work as before. The keyboard is still the serial port: type in a terminal program on the PC.

- FF clears the screen, as BASIC09 and other OS-9 programs expect. VT100/ANSI: cursor movement and position, erase, insert/delete of lines and characters, scroll region, save/restore, bold (brighter), underline and reverse. Colours are ignored, and status requests are not answered.
- Codes 128-255 are code page 437. The font is Spleen 8x16; another 8x16 BDF font can be converted with `tools/mkfont.py`.

S2 resets the machine (RAM and the card keep their contents). LEDs: 6809 — running, stopped by the ICE, SD busy, MMU on, ROM off, console output; 68000 — running, ROM overlay, IDE busy, in the ICE stub, stepping, console output.

### ICE on the real CPU

rs6809's ICE (browser UI and VS Code/DAP) can use the CPU on the FPGA instead of its emulator:

```sh
cd ../rs6809
./target/release/rs6809 --fpga /dev/ttyUSB1 --ice                       # 6809, NitrOS-9 monitor
./target/release/rs6809 --cpu 68000 --fpga /dev/ttyUSB1 --os fuzix \
    --symbols artifacts/fuzix68k-tn20k/fuzix.sym --ice                    # 68000, FUZIX monitor
# then http://127.0.0.1:6809/ ; --dap for VS Code as usual
```

- Between stops the CPU runs at full speed on the FPGA. Breakpoints (8) and watchpoints (4, address ranges, read/write) are in hardware; conditions, hit counts and logpoints are evaluated by the ICE when the hardware stops.
- Stop, step, step over (a breakpoint on the return address), registers and memory (read and write), the disassembly, symbols, C variables and the OS views (processes, modules, memory) work as with the emulator.
- Source-line steps, step out, OS call breaks and the OS call record need every instruction; the ICE then steps the hardware one instruction at a time (slow, a few hundred instructions per second at 115200 baud).
- Not available on the board: stepping back (recording), saving and loading states, and the cycle counter (the ICE shows time instead). Reset restarts the machine from its ROM and stops at the first instruction.
- While stepping, interrupts are held off; while the CPU is stopped, the 6809's timer and the DUART's counter/timer stand still.

How it works: the 6809's cpu09p got ports for its registers, a breakpoint on the address of the next instruction and register writes (tools/patch-cpu09p.py). While halted, the debug unit reads and writes memory over the machine's bus. fx68k is used unchanged: a level-7 interrupt (stop, watchpoint), an ILLEGAL shown in place of a breakpoint's instruction, or the trace exception after a step takes the CPU into a stub monitor in a debug window that only exists while it is in use (`m68k/rom/stub.S`); the stub keeps the registers in a mailbox the host reads and writes.

### Simulation

```sh
make rom6809 && make sim
cd sim/build
./sim_mc09 -s ../../../rs6809/artifacts/nitros9/multicomp09_sd.img              # console on this terminal
./sim_mc09 -s IMAGE -S ../../tests/nitros9-basic09.tsv -u "42"                  # scripted, stops at 42
./sim_t68k -s sd68k.img -S ../../tests/fuzix-boot.tsv -u "Welcome to FUZIX"
./sim_t68k -s sd68k.img -S ../../tests/fuzix-boot.tsv -B ../../tests/fuzix-tty2.tsv -V "tty2 "   # channel B: script -B, stop at -V, or -T PORT for telnet
./sim_mc09 -s IMAGE -t 6820 &    # serial port on TCP: rs6809 --fpga tcp:127.0.0.1:6820 --ice
python3 ../../tests/ice_test.py 6809 ./sim_mc09 IMAGE ../../../rs6809/target/release/rs6809 --script ../../tests/nitros9-boot.tsv
```

The simulated UART runs at 1 Mbaud (32 clocks per bit) and the 68000 boot ROM hardly waits for the slot key; otherwise the RTL is the one in the bitstream.

### First run on the board

1. Program the 6809 bitstream with no card, and start `tn20k` with a disk image or a terminal program: CamelForth must print its banner on the USB serial port and on HDMI (check the pins and the BL616 firmware if not).
2. Insert the NitrOS-9 card, type `NITROS9`. If reads fail or data is wrong, look at the SDRAM read capture (`common/sdram.v`, phase 2 of `S_WAIT`) first.
3. Connect the ICE: `rs6809 --fpga /dev/ttyUSB1 --ice`.

## License

The console font (`common/font8x16.hex`) is Spleen, BSD-2-Clause (`common/LICENSE.spleen`).

GPL-3.0 (see [LICENSE](LICENSE)): the CPU cores (cpu09p, fx68k) and MiSTeryNano's SD controller (`sd_rw.v`, `sdcmd_ctrl.v`) are GPL-3.0, and the SD card model in `sim/sdcard.h` is adapted from MiSTeryNano's. Grant Searle's Multicomp files and Neal Crook's mem_mapper2 are not GPL-compatible and are not used; the Multicomp devices were written from rs6809's specification. rs6809 itself stays under the MIT license.
