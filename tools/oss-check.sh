#!/bin/sh
# oss-check.sh 6809|68k: synthesis (Yosys) and place & route (nextpnr
# himbaechel, Apicula) of a machine for the GW2AR-18C, to see the
# resources and the timing without Gowin EDA. The bitstream for the board
# is made with Gowin EDA (m6809/build.tcl, m68k/build.tcl).
# Uses yowasp-yosys and yowasp-nextpnr-himbaechel-gowin (pip install
# yowasp-yosys yowasp-nextpnr-himbaechel-gowin), GHDL for cpu09p and sv2v
# for fx68k.
set -eu
cd "$(dirname "$0")/.."
R=$PWD
M=$1
OUT=build/oss$M
mkdir -p "$OUT"
COMMON="$R/common/sdram.v $R/common/uart.v $R/common/dbg_link.v $R/common/serial_disk.v $R/common/sd_rw.v $R/common/sdcmd_ctrl.v $R/common/sd_sector.v $R/common/pll_32m.v"
case $M in
6809)
	# cpu09p is VHDL: GHDL turns it into Verilog for Yosys
	mkdir -p "$OUT/ghdl"
	(cd "$OUT/ghdl" && ghdl -a --std=08 -fsynopsys "$R/m6809/cpu09p_dbg.vhd" &&
		ghdl synth --std=08 -fsynopsys --out=verilog cpu09p_dbg > ../cpu09p_dbg.v)
	cp m6809/rom6809.hex common/font8x16.hex "$OUT/"
	SRC="$R/$OUT/cpu09p_dbg.v $R/m6809/mc09_soc.v $R/m6809/mc_devices.v $R/m6809/dbg6809.v $R/m6809/tn20k_top.v \
		$R/common/term80x25.v $R/common/tmds_encoder.v $R/common/hdmi_out.v $R/common/pll_135m.v"
	CST=common/tn20k.cst
	;;
68k)
	mkdir -p "$OUT/rom"
	cp m68k/rom/*.hex "$OUT/rom/"
	cp m68k/fx68k/*.mem "$OUT/"
	# Yosys cannot read fx68k's SystemVerilog (unpacked structs): sv2v
	# (https://github.com/zachjs/sv2v) turns it into Verilog first.
	command -v sv2v >/dev/null || { echo "the 68000 check needs sv2v on PATH (or use Gowin EDA: gw_sh m68k/build.tcl)" >&2; exit 1; }
	sv2v "$R/m68k/fx68k/fx68k.sv" "$R/m68k/fx68k/fx68kAlu.sv" "$R/m68k/fx68k/uaddrPla.sv" > "$OUT/fx68k.v"
	SRC="$R/$OUT/fx68k.v $R/m68k/t68k_soc.v $R/m68k/duart.v $R/m68k/ide_sd.v $R/m68k/dbg68k.v $R/m68k/tn20k_top.v"
	CST=m68k/tn20k_68k.cst
	;;
*) echo "usage: $0 6809|68k" >&2; exit 1 ;;
esac
cd "$OUT"
yowasp-yosys -q -l yosys.log -p "read_verilog $SRC $COMMON; synth_gowin -top tn20k_top -json top.json; tee -q -o stat.txt stat"
# Gowin EDA takes a differential pair as one line, "x_p" 33,34; nextpnr wants
# a line for each pin.
sed 's/^IO_LOC "\(.*\)_p\(.*\)" \([0-9]*\),\([0-9]*\);/IO_LOC "\1_p\2" \3;\nIO_LOC "\1_n\2" \4;/' "$R/$CST" > pins.cst
yowasp-nextpnr-himbaechel-gowin --json top.json --write pnr.json --device GW2AR-LV18QN88C8/I7 \
	--vopt family=GW2A-18C --vopt cst=pins.cst --freq 32.4 > pnr.log 2>&1 || true
grep -A30 "Device utilisation" pnr.log | head -40
grep "Max frequency" pnr.log | tail -3
