FUZIX and NitrOS-9 on a Tang Nano 20K
=====================================
https://github.com/jl1nie/rs6809-fpga

  tn20k-gui.exe          the window: writes the board's flash, boots images,
                         shows the console, copies files
  tn20k.exe              the same for the command line (tn20k --help)
  rs6809fpga_6809.fs     the 6809 machine for the FPGA (GW2AR-18C)
  fuzix6809-system.img   FUZIX, a small Unix, with the ku compiler and
                         the editor TurboKu
  fuzix6809-games.img    its games, a second disk
  manual.md, manual-ja.md    how to use it all, in English and Japanese

First time
1. Connect the board by USB. Windows installs FTDI's driver by itself when it
   is online; otherwise: https://ftdichip.com/drivers/
2. Start tn20k-gui.exe, press "Board flash...", choose where to save what is
   in the flash now, and press "Write to the board". Keep the saved file: it
   puts the maker's design back.
   With the command line:
     tn20k --save-flash before.bin
     tn20k --write-flash rs6809fpga_6809.fs
3. Press "Boot": FUZIX is in the list, with its games as "Second disk" (if
   you had other images in the list, "Add..." the two). Log in as root. The
   console also appears on HDMI. End with "reboot", then "Stop": see the
   manual.

If the board was found before and stops answering: unplug its USB cable and
plug it in again. (Its USB chip can stop; the FPGA is not the cause.)

NitrOS-9 is not included, as it carries no explicit licence. See "Disk
images" in the README of the project for how to get one.

The programs are not signed, so Windows may ask before it starts them.

The bitstream and the tn20k programs of one release belong together.

Licences: LICENSES\README.txt
