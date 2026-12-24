// tb_term.cpp - sim_term IN OUT.ppm [IN OUT.ppm ...]: feed the terminal the
// bytes of each IN (after a reset) and write the picture, decoded from the
// TMDS symbols as a monitor would. The two clocks run at 32.4 and 27 MHz.
// GPL-3.0-or-later.
#include <verilated.h>
#include <cstdlib>
#include "Vtb_term.h"
#include "video.h"

static Vtb_term *top;
static uint64_t t_sys = 0, t_pix = 0;
static Frame *frame = nullptr;
static int disp[3];
static bool known[3];                              // disp counts from a control symbol
static bool tmds_bad = false;

static int decode(int ch, unsigned q, bool &ctl, int &c) {
    static const unsigned tok[4] = {0x354, 0x0ab, 0x154, 0x2ab};
    for (int i = 0; i < 4; i++) if (q == tok[i]) { ctl = true; c = i; disp[ch] = 0; known[ch] = true; return 0; }
    ctl = false;
    disp[ch] += 2 * __builtin_popcount(q) - 10;
    if (known[ch] && abs(disp[ch]) > 10) tmds_bad = true;      // the line must stay balanced
    unsigned m = q & 0xff, d;
    if (q & 0x200) m ^= 0xff;
    d = m ^ (m << 1);
    if (!(q & 0x100)) d ^= 0xfe;
    return d & 0xff;
}

static void step() {                               // to the next clock edge pair
    if (t_sys * 5 <= t_pix * 6) { t_sys++; top->clk = 1; top->eval(); top->clk = 0; top->eval(); return; }
    t_pix++;
    top->pclk = 1; top->eval(); top->pclk = 0; top->eval();
    if (!frame) return;
    bool k[3]; int c[3] = {0, 0, 0}; unsigned d[3];
    unsigned q[3] = {top->q0, top->q1, top->q2};
    for (int i = 0; i < 3; i++) d[i] = decode(i, q[i], k[i], c[i]);
    if (k[0] != k[1] || k[1] != k[2] || c[1] || c[2]) tmds_bad = true;
    static int sync = 3;
    if (k[0]) sync = c[0];
    frame->tick(d[2] << 16 | d[1] << 8 | d[0], sync & 1, sync & 2, !k[0]);
}
static void sys_clock() { uint64_t t = t_sys; while (t_sys == t) step(); }

int main(int argc, char **argv) {
    top = new Vtb_term;
    int rc = 0;
    for (int a = 1; a + 1 < argc; a += 2) {
        FILE *f = fopen(argv[a], "rb");
        if (!f) { perror(argv[a]); return 1; }
        top->in_valid = 0; top->rst_n = 0;
        for (int i = 0; i < 10; i++) sys_clock();
        top->rst_n = 1;
        long worst = 0;
        for (int b; (b = fgetc(f)) != EOF;) {
            long n = 0;
            while (!top->in_ready) { sys_clock(); if (++n > 100000) { fprintf(stderr, "terminal hangs\n"); return 1; } }
            if (n > worst) worst = n;
            top->in_data = b; top->in_valid = 1; sys_clock(); top->in_valid = 0; top->eval();
        }
        fclose(f);
        while (!top->in_ready) sys_clock();
        for (int i = 0; i < 3; i++) known[i] = false;
        Frame settle; frame = &settle;             // the picture follows one frame later
        while (!settle.done) step();
        Frame fr; frame = &fr;
        while (!fr.done) step();
        frame = nullptr;
        if (!fr.timing_ok() || !fr.write(argv[a + 1])) rc = 1;
        if (tmds_bad) { fprintf(stderr, "bad TMDS symbols\n"); rc = 1; }
        if (worst > 2810) { fprintf(stderr, "a byte took %ld clocks, longer than a byte at 115200 baud\n", worst); rc = 1; }
    }
    top->final();
    delete top;
    return rc;
}
