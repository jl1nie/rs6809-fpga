# rs6809-fpga: the Tang Nano 20K machines of rs6809.
#
#   make rom6809 ROM=path/to/6809M.bin   the 6809 boot ROM (NitrOS-9 kit) -> m6809/rom6809.hex
#   make rom68k                          the 68000 boot ROM and ICE stub   -> m68k/rom/*.hex
#   make sim                             Verilator models of both machines (sim/build/sim_mc09, sim_t68k)
#   make testfuzix6809 FUZIX6809=DIR     FUZIX (from fuzix6809/build.sh DIR) mounts its second disk, in the simulation
#   make testterm                        the HDMI console's terminal against pyte (pip install pyte)
#   make host                            the PC program (console, disk, ICE door): host/target/release/tn20k
#   make testdisk                        NitrOS-9 from a disk on the PC, in the simulation
#   make test6809 SD6809=...             NitrOS-9 + BASIC09 in the simulation (prints 42)
#   make test6809l2 SD6809L2=...         NitrOS-9 Level 2: mfree (952k), then cc1 hello.c (Hello from C: 42)
#   make test68k-tty2 SD68K=...          FUZIX: login and ps on the second terminal (DUART channel B)
#   make check6809 / check68k            open-source synthesis and place & route (fit and timing only)
#   gw_sh m6809/build.tcl / m68k/build.tcl   the bitstreams, with Gowin EDA
ROM ?= ../rs6809/artifacts/nitros9/6809M.bin
SD6809 ?= ../rs6809/artifacts/nitros9/multicomp09_sd.img
SD6809L2 ?= ../rs6809/artifacts/level2/multicomp09-level2.img
SD68K ?= sim/build/sd68k.img
FUZIX6809 ?= dist/fuzix6809
RS6809 ?= ../rs6809/target/release/rs6809

.PHONY: rom6809 rom68k sim testterm host testdisk testfuzix6809 test6809 test6809l2 test68k-tty2 check6809 check68k clean gui testhost

rom6809:
	python3 tools/bin2hex.py $(ROM) m6809/rom6809.hex 8192
	mkdir -p sim/build && cp m6809/rom6809.hex sim/build/

rom68k:
	$(MAKE) -C m68k/rom

sim: rom68k
	$(MAKE) -C sim mc09 term t68k

host:
	cd host && cargo build --release

# the same with a window: disk images, console, files
gui:
	cd host && cargo build --release --features gui

testhost:
	cd host && cargo test --features gui

testdisk: host
	$(MAKE) -C sim sdisk
	for s in 1 2 3; do sim/build/sim_sdisk $$s || exit 1; done
	for t in boot noise write ice; do python3 tests/serial_disk_test.py $$t sim/build/sim_mc09 host/target/release/tn20k $(SD6809) || exit 1; done

# the three at once: each waits for a simulator of its own
testfuzix6809: host
	for t in two one dirty; do python3 tests/fuzix_disk_test.py $$t sim/build/sim_mc09 host/target/release/tn20k $(FUZIX6809)/fuzix6809-system.img $(FUZIX6809)/fuzix6809-games.img & p="$$p $$!"; done; \
	r=0; for i in $$p; do wait $$i || r=1; done; exit $$r

testterm:
	$(MAKE) -C sim term
	python3 tests/term_test.py sim/build/sim_term

test6809:
	cd sim/build && ./sim_mc09 -s $(abspath $(SD6809)) -S ../../tests/nitros9-basic09.tsv -u "42"

test6809l2:
	cd sim/build && ./sim_mc09 -s $(abspath $(SD6809L2)) -S ../../tests/level2.tsv -u "Total:"
	cd sim/build && ./sim_mc09 -s $(abspath $(SD6809L2)) -S ../../tests/level2-cc1.tsv -u "Hello from C: 42"

test68k-tty2:
	cd sim/build && ./sim_t68k -s $(abspath $(SD68K)) -S ../../tests/fuzix-boot.tsv -B ../../tests/fuzix-tty2.tsv -V "tty2 "

check6809: m6809/rom6809.hex
	sh tools/oss-check.sh 6809

check68k: rom68k
	sh tools/oss-check.sh 68k

clean:
	rm -rf build sim/build
	$(MAKE) -C m68k/rom clean
