// video.h - what a monitor makes of the picture: Frame collects one frame
// from its syncs, checks the 720x480p60 timing and writes a PPM.
// GPL-3.0-or-later.
#pragma once
#include <cstdint>
#include <cstdio>
#include <vector>

struct Frame {
    std::vector<uint8_t> rgb;
    bool seen_vs = false, done = false, last_vs = false, last_hs = false;   // low: wait for a real edge
    long clocks = 0, active = 0, hs_low = 0, vs_low = 0, hs_falls = 0;
    int x = 0;
    bool bad_line = false;
    // once per pixel clock; a frame runs from one start of vsync to the next
    void tick(uint32_t c, bool hs, bool vs, bool de) {
        if (done) return;
        bool vs_fall = last_vs && !vs;
        bool hs_fall = last_hs && !hs;
        last_vs = vs; last_hs = hs;
        if (vs_fall) { if (seen_vs) { done = true; return; } seen_vs = true; }
        if (!seen_vs) return;
        clocks++; hs_low += !hs; vs_low += !vs; hs_falls += hs_fall;
        if (de) {
            active++; x++;
            rgb.push_back(c >> 16); rgb.push_back(c >> 8); rgb.push_back(c);
        } else { if (x && x != 720) bad_line = true; x = 0; }
    }
    bool timing_ok() const {
        bool ok = done && !bad_line && clocks == 858 * 525 && active == 720 * 480 &&
                  hs_low == 62 * 525 && vs_low == 6 * 858 && hs_falls == 525;
        if (!ok) fprintf(stderr, "video: bad timing: clocks %ld active %ld hsync %ld vsync %ld lines %ld\n",
                         clocks, active, hs_low, vs_low, hs_falls);
        return ok;
    }
    bool write(const char *path) const {
        FILE *f = fopen(path, "wb");
        if (!f) { perror(path); return false; }
        fprintf(f, "P6\n720 480\n255\n");
        fwrite(rgb.data(), 1, rgb.size(), f);
        return fclose(f) == 0;
    }
};
