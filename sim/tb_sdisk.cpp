// The serial disk (common/serial_disk.v) alone against a model of the PC:
// random reads and writes, frames lost and damaged, late answers, machine
// resets and other images. Every byte read must be the last one written.
//   sim_sdisk [seed] [operations]
#include "Vserial_disk.h"
#include "verilated.h"
#include <array>
#include <cstdio>
#include <cstdlib>
#include <deque>
#include <map>
#include <random>
#include <vector>
typedef std::vector<uint8_t> Bytes;
typedef std::array<uint8_t, 512> Sector;

static Vserial_disk *t;
static uint64_t now = 0;
static std::mt19937 rng;
static unsigned rnd(unsigned n) { return rng() % n; }

static std::map<uint32_t, Sector> disk;     // what the PC has
static Sector blank(uint32_t lba, unsigned image) {
    Sector s;
    bool twice = lba % 5 != 0;
    for (int i = 0; i < 512; i++) s[i] = (twice ? i & 255 : i * 3 + (i >> 8)) * 7 + lba * 13 + image * 101;
    return s;
}
static unsigned image = 0;
static Sector &at(uint32_t lba) {
    auto i = disk.find(lba);
    return i != disk.end() ? i->second : disk[lba] = blank(lba, image);
}

static uint16_t crc(const Bytes &d) {
    uint16_t c = 0xffff;
    for (uint8_t b : d) {
        c ^= b << 8;
        for (int i = 0; i < 8; i++) c = c & 0x8000 ? c << 1 ^ 0x1021 : c << 1;
    }
    return c;
}

struct Frame { uint64_t at; uint8_t code; Bytes d; };
static std::deque<Frame> line;              // to the board, in order
static unsigned hurt = 0, noise = 0, requests = 0;
static void send(uint8_t code, Bytes d, unsigned delay = 0) {
    uint16_t c = crc(d);
    d.push_back(c >> 8); d.push_back(c);
    if (rnd(1000) < noise) {
        hurt++;
        if (rnd(2)) return;
        d[rnd(d.size())] ^= 1 << rnd(8);
    }
    line.push_back({now + delay, code, d});
}

static std::array<Bytes, 4> wr;
static int wr_tag = -1;
static uint32_t wr_lba;
static bool version_ok = false;
static void pc(uint8_t code, Bytes d) {     // a frame from the board
    if (d.size() < 3 || crc(d)) return;
    d.resize(d.size() - 2);
    if (rnd(1000) < noise) { hurt++; return; }
    if (code == 0x90) version_ok = d[0] == 2;
    if (code == 0x91 && d.size() == 6) {
        requests++;
        uint32_t lba = d[1] << 24 | d[2] << 16 | d[3] << 8 | d[4];
        unsigned delay = 200 + rnd(3) * 400;
        for (int n = 0; n < d[5]; n++) {
            Sector s = at(lba + n);
            bool twice = std::equal(s.begin(), s.begin() + 256, s.begin() + 256);
            for (int i = 0; i < (twice ? 2 : 4); i++) {
                Bytes f{d[0], uint8_t(twice << 7 | n << 2 | i)};
                f.insert(f.end(), s.begin() + i * 128, s.begin() + i * 128 + 128);
                send(0x81, f, delay);
            }
        }
    }
    if (code == 0x92 && d.size() == 134) {
        uint32_t lba = d[2] << 24 | d[3] << 16 | d[4] << 8 | d[5];
        if (wr_tag != d[0] || wr_lba != lba) { for (auto &c : wr) c.clear(); wr_tag = d[0]; wr_lba = lba; }
        wr[d[1]] = Bytes(d.begin() + 6, d.end());
        for (auto &c : wr) if (c.empty()) return;
        Sector &s = at(lba);
        for (int i = 0; i < 512; i++) s[i] = wr[i / 128][i % 128];
        wr_tag = -1;
        send(0x82, {d[0], 0}, 100);
    }
}

// The board's USB chip: while data comes in it keeps 32 bytes of what goes out.
static int out = 0;
static unsigned clashes = 0;
static int rx_i = -1, rx_wait = 0, tx_wait = 0;
static Bytes tx;
static void tick() {
    t->x_we = t->x_valid = t->x_next = t->x_done = 0;
    if (rx_wait) rx_wait--;
    else if (!line.empty() && line.front().at <= now) {
        Frame &f = line.front();
        t->code = f.code; t->len = f.d.size();
        t->x_we = 1; t->x_wdata = f.d[++rx_i];
        if (rx_i + 1 == (int)f.d.size()) { t->x_valid = 1; rx_i = -1; line.pop_front(); }
        rx_wait = 4;
    }
    if (t->x_req) {
        if (tx_wait) tx_wait--;
        else if (tx.size() < t->x_len) { tx.push_back(t->x_rdata); if (rx_i >= 0) out++; t->x_next = 1; tx_wait = 4; }
        else { t->x_done = 1; if (out > 32) clashes++; else pc(t->x_code, tx); tx.clear(); tx_wait = 4; }
    }
    if (rx_i < 0 && line.empty()) out = 0;
    t->clk = 1; t->eval();
    t->clk = 0; t->eval();
    now++;
}

static void fail(const char *what, uint32_t lba, int i, int got, int want) {
    printf("FAIL: %s, sector %u byte %d: %02x, not %02x (clock %llu)\n", what, lba, i, got, want, (unsigned long long)now);
    exit(1);
}
static void wait_idle(const char *what, uint32_t lba) {
    for (int n = 0; t->busy; n++) { if (n > 4000000) fail(what, lba, -1, 0, 0); tick(); }
}

int main(int argc, char **argv) {
    unsigned seed = argc > 1 ? atoi(argv[1]) : 1, ops = argc > 2 ? atoi(argv[2]) : 20000;
    rng.seed(seed);
    t = new Vserial_disk;
    t->por_n = 0; t->rst_n = 1; t->off = 0; t->tx_idle = 1; t->eval();
    for (int i = 0; i < 5; i++) tick();
    t->por_n = 1;
    send(0x80, {1});
    for (int i = 0; i < 3000; i++) tick();
    if (!t->attached || !version_ok) { printf("FAIL: no hello\n"); return 1; }
    uint32_t lba = 0;
    unsigned reads = 0, writes = 0, resets = 0;
    std::vector<uint32_t> recent{0};
    for (unsigned op = 0; op < ops; op++) {
        if (noise || op % 1000 < 5) clashes = 0;       // lost frames may end the wait too early
        if (clashes) { printf("FAIL: sent while the answer came in\n"); return 1; }
        if (op % 1000 == 0) noise = op / 1000 % 3 == 2 ? 30 : 0;
        switch (rnd(8)) {
        case 0: lba = rnd(400); break;
        case 1: lba = recent[rnd(recent.size())]; break;
        case 2: lba = lba + 32 * rnd(3); break;   // the same place in the store
        case 3: lba = lba - (lba ? 1 : 0); break;
        default: lba++;
        }
        if (rnd(50) == 0) lba += 0x7000000;
        lba &= 0x70003ff;
        recent.push_back(lba);
        if (recent.size() > 12) recent.erase(recent.begin());
        t->lba = lba;
        if (rnd(4) == 0) {
            Sector s;
            bool twice = rnd(3);
            for (int i = 0; i < 512; i++) s[i] = twice && i > 255 ? s[i - 256] : rng();
            for (int i = 0; i < 512; i++) { t->baddr = i; t->bwdata = s[i]; t->bwe = 1; tick(); }
            t->bwe = 0;
            t->wr_start = 1; tick(); t->wr_start = 0;
            wait_idle("write", lba);
            if (at(lba) != s) fail("the PC has another sector after a write", lba, 0, 0, 0);
            writes++;
        } else {
            t->rd_start = 1; tick(); t->rd_start = 0;
            if (rnd(200) == 0) {                  // reset in between
                for (unsigned i = rnd(1500); i; i--) tick();
                t->rst_n = 0; tick(); tick(); t->rst_n = 1; tick();
                resets++;
                continue;
            }
            wait_idle("read", lba);
            const Sector &s = at(lba);
            for (int i = 0; i < 512; i++) {
                t->baddr = i; tick();
                if (t->brdata != s[i]) fail("read", lba, i, t->brdata, s[i]);
            }
            reads++;
        }
        for (unsigned i = rnd(3) ? 0 : rnd(4000); i; i--) tick();
        if (rnd(300) == 0) {                      // another image: as the PC program does
            unsigned old = noise;
            noise = 0;
            disk.clear(); image++;
            send(0x80, {1});
            while (!line.empty()) tick();
            for (int i = 0; i < 200; i++) tick();
            noise = old;
        }
    }
    printf("ok: seed %u, %u reads with %u requests, %u writes, %u resets, %u images, %u frames hurt\n", seed, reads, requests, writes, resets, image + 1, hurt);
    return 0;
}
