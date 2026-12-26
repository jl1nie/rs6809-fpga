FUZIX and NitrOS-9 on a Tang Nano 20K: the PC programs for macOS and Linux
==========================================================================
https://github.com/jl1nie/rs6809-fpga

  tn20k-gui    the window: boots images, shows the console, copies files
  tn20k        the same for the command line (./tn20k --help)

The bitstream, rs6809fpga_6809.fs, is a separate file of the same release.
Put it next to the programs. To write it to the board, once, install
openFPGALoader (macOS: brew install openfpgaloader), then use "Board flash..."
in tn20k-gui or:
  ./tn20k --save-flash before.bin
  ./tn20k --write-flash rs6809fpga_6809.fs

macOS: the programs are not signed. After unpacking, in Terminal:
  xattr -dr com.apple.quarantine tn20k-macos-arm64
Linux: your user needs access to the serial port (group dialout) and to USB
(openFPGALoader's udev rules).

These builds passed their automatic tests but were not tried with a board.

If the board was found before and stops answering: unplug its USB cable and
plug it in again. (Its USB chip can stop; the FPGA is not the cause.)

FUZIX, with the ku compiler and the editor TurboKu, is in fuzix6809.zip of the
same release:
  ./tn20k --disk fuzix6809-system.img --disk2 fuzix6809-games.img
The manual: https://github.com/jl1nie/rs6809-fpga/blob/main/docs/manual.md

NitrOS-9 is not included; see "Disk images" in the README of the project.

Licence: GPL-3.0-or-later (LICENSES/GPL-3.0.txt), source at the address above.
The Rust crates inside: LICENSES/THIRD-PARTY.txt. Console font: Spleen,
LICENSES/spleen.txt.
