// canvas_test.cpp - how GPU Face finds its canvas on the screen (live_face.h findCanvas, adopt), on a
// made-up 1280 x 800 picture: whole, under MPC's notices, under the Q-Link panel, of a wrong size.
// Linux (WSL), no display:
//   g++ -std=c++17 -O1 -I src -o /tmp/canvas_test tools/live_face/canvas_test.cpp -ldl -lpthread && /tmp/canvas_test
#define private public
#include "live_face.h"
#undef private
#include <cstdio>
// the engine's drawer is not used here
extern "C" {
ChimeraLive* cm_live_new(const LiveSnapHandle*, double, double, double, double, int) { return nullptr; }
ChimeraLive* cm_live_new_rich(const LiveSnapHandle*, double, double) { return nullptr; }
void cm_live_free(ChimeraLive*) {}
int cm_live_build(ChimeraLive*, int) { return -1; }
int cm_live_build_at(ChimeraLive*, int, double) { return -1; }
int cm_live_build_static(ChimeraLive*) { return -1; }
int cm_live_static_dirty(const ChimeraLive*) { return 0; }
int cm_live_blend_max(const ChimeraLive*) { return 0; }
void cm_live_set_page(ChimeraLive*, int) {}
const ChimeraLiveCmd* cm_live_cmds(const ChimeraLive*) { return nullptr; }
const float* cm_live_points(const ChimeraLive*) { return nullptr; }
const float* cm_live_alphas(const ChimeraLive*) { return nullptr; }
}

static const int W = 1280, H = 800, TOP = 190;   // where the skin's page puts the canvas on the screen
struct Pic
{
    std::vector<uint32_t> px = std::vector<uint32_t>((size_t)W * H, 0x202020);
    void canvas(int x, int y, int w, int h)
    {
        for (int i = 0; i < h; ++i)
        {
            for (int k = 0; k < w; ++k) px[(size_t)(y + i) * W + x + k] = 0;
            px[(size_t)(y + i) * W + x - 1] = i & 1 ? lf::kMarkLB : lf::kMarkLA;
            px[(size_t)(y + i) * W + x + w] = i & 1 ? lf::kMarkRB : lf::kMarkRA;
        }
    }
    void cover(int x0, int y0, int x1, int y1) { for (int y = y0; y < y1; ++y) for (int x = x0; x < x1; ++x) px[(size_t)y * W + x] = 0x3A3A3A; }
    void dim(int y0, int y1) { for (int y = y0; y < y1; ++y) for (int x = 0; x < W; ++x) { uint32_t& p = px[(size_t)y * W + x]; p = (p >> 2) & 0x3F3F3F; } }
};

static int bad = 0;
// what GPU Face does with this picture, looking for `looks` half seconds: 'd' draws, 'w' waits, 'g' gives up
static void check(const char* name, Pic& p, int looks, char want)
{
    lf::Screen s;
    lf::Surf f; f.base = (uint8_t*)p.px.data(); f.len = p.px.size() * 4; f.pitch = W * 4; f.turn = 0; f.lw = W; f.lh = H;
    char got = 'w';
    for (int i = 0; i < looks && got == 'w'; ++i) got = s.look(f, 100.0 + 0.5 * i);
    const bool placed = got != 'd' || (s.cx_ == lf::kBoxX && s.cy_ == TOP && s.cw_ == lf::kBoxW && s.ch_ == lf::kBoxH && s.phase_ == 1);
    if (got != want || !placed) ++bad;
    std::printf("%-58s %s (%c, %d,%d %dx%d)\n", name, got == want && placed ? "ok" : "WRONG", got, s.cx_, s.cy_, s.cw_, s.ch_);
}

int main()
{
    const int X = lf::kBoxX, w = lf::kBoxW, h = lf::kBoxH;
    { Pic p; check("another page", p, 100, 'w'); }
    { Pic p; p.canvas(X, TOP, w, h); check("the whole canvas", p, 1, 'd'); }
    { Pic p; p.canvas(X, TOP, w, h); p.dim(600, 800); check("the recording notice over the lower rows", p, 1, 'd'); }
    { Pic p; p.canvas(X, TOP, w, h); p.cover(300, 560, 1000, 660); check("a notice over the left edge, low", p, 1, 'd'); }
    { Pic p; p.canvas(X, TOP, w, h); p.cover(300, 0, 1280, 260); check("a window over the top rows", p, 1, 'd'); }
    { Pic p; p.canvas(X, TOP, w, h); p.cover(0, 350, 1280, 800); check("a window over most of it: waits", p, 100, 'w'); }
    { Pic p; p.canvas(X, TOP, w, h); p.cover(1020, 0, 1280, 800); check("the Q-Link panel", p, 1, 'd'); }
    { Pic p; p.canvas(X, TOP, w, h); p.cover(1020, 0, 1280, 800); p.dim(600, 800); check("the Q-Link panel and the recording notice", p, 1, 'd'); }
    { Pic p; p.canvas(X, TOP, w, h); p.cover(1100, 500, 1280, 800); check("something over the right edge only", p, 1, 'd'); }
    { Pic p; p.canvas(400, 150, 438, 405); check("a canvas of another size: gives up", p, 100, 'g'); }
    { Pic p; p.canvas(400, 150, 438, 405); check("... but not at the first look", p, 2, 'w'); }
    std::printf(bad ? "%d WRONG\n" : "all ok\n", bad);
    return bad != 0;
}
