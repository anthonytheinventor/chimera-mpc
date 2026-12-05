// live_face.h - GPU Face (EXPERIMENTAL, branch exp-live-face): CHIMERA's head drawn straight onto
// the MPC's screen as the voice moves, in place of the skin's film strips.
//
// How it works
//   * The engine's drawer (engine/src/live.rs, cm_live_*) turns the voice's posture into a draw list
//     in screen pixels, with the skin's colors, widths and layer order. The parts of the head that
//     never move come once (the static list), the rest every frame (the moving list).
//   * Raster (below, plain C++) draws the lists with antialiased lines, the tongue's opaque inside,
//     and the skin's glow (tools/make_skin.py Ink.render: the lines + 0.55 x a 1.1 px blur + 0.6 x a
//     3.6 px blur). The static picture is drawn and glowed once; a frame redraws only the box the
//     moving parts cover, now and in the last frame.
//   * The picture is drawn on the GPU when Mesa drives one (live_gpu.h), else by Raster.
//   * Screen (Linux only) puts the picture on the display. It opens the DRM card without becoming
//     master, follows the CRTC's framebuffer through page flips, and finds the skin's black canvas by
//     its marker columns. Then, best first:
//     1. Layer mode (planeSetup): the head on a spare hardware overlay plane over the canvas, through
//        MPC's own display handle, as sunskiefer's VADER and reMixXXL do on the Force (same chip);
//        written from scratch. MPC's repaints, the accelerator's copies and its flips never touch
//        it, and MPC's buffers are only read (the markers). Shown while most canvas rows have
//        their left marker on screen, cut at the Q-Link panel's edge, see-through where MPC draws
//        over the rest (a notice such as "Overdubbing to arrangement"), hidden on other pages and
//        under popups. "gpu_face_layer.off" in the plugin folder keeps it off.
//     2. Source mode (findSource): on a portrait panel MPC paints its UI into one buffer of its own
//        and has the 2D accelerator rotate it into the screen at every flip; the head goes into that
//        buffer (as mpc-vst-tuner's SOURCE mode does, MIT; written from scratch), guarded so MPC's
//        own drawing on the canvas is left alone.
//     3. Screen buffers (Gen 2, or nothing else found): the head is written into the shown and the
//        hidden screen buffers and put back after every repaint (witness pixels tell).
//   * Only the instance that switched GPU Face on last draws.
// Nothing here runs on the audio thread: process() only calls cm_live_publish (atomic stores).
// Statistics go to "<plugin folder>/live_face.log" every 5 s while it draws.
#pragma once
#ifndef LF_RASTER_ONLY
#include "chimera_mpc.h"
#else
#include <stdint.h>
typedef struct ChimeraLiveCmd { uint8_t kind, closed, r, g, b, pad[3]; float width, o0, o1; uint32_t first, count; } ChimeraLiveCmd;
#endif
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#if defined(__linux__)
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#define LF_LINUX 1
#else
#define LF_LINUX 0
#endif

namespace lf {

// Where the head sits (tools/make_skin.py: HEAD_BOX, FACE_SCALE, VIEW_X0, VIEW_Y1, FACE_LEFT). The
// skin's canvas covers HEAD_BOX exactly, with a marker column on each side.
constexpr int kBoxX = 682, kBoxY = 80, kBoxW = 584, kBoxH = 540;
// MPC's Q-Link panel slides in from the right edge of the screen, its left edge near x 1025
// (mpc-vst-tuner's layout notes). On a canvas row whose right marker it covers, GPU Face draws only
// left of kQlinkX, so the panel stays exactly as MPC draws it.
constexpr int kQlinkX = 1020;
constexpr double kScale = 27.0, kViewX0 = -6.2, kViewY1 = 18.6;
constexpr bool kMirror = true;
// frames a second at most (the skin's face moves 20 times a second too); a held posture is not redrawn
constexpr double kFps = 20.0;
// the canvas's marker columns (make_skin.py LIVE_MARK_*), alternating row by row from its top
constexpr uint32_t kMarkLA = 0x000010, kMarkLB = 0x100000, kMarkRA = 0x001000, kMarkRB = 0x0B0B0B;   // near black: they do not show

// engine/src/live.rs Cmd (repr(C))
enum { kLine = 0, kHot = 1, kFill = 2, kClipped = 3 };

struct Rect
{
    int x0 = 0, y0 = 0, x1 = 0, y1 = 0;   // [x0, x1) x [y0, y1)
    bool empty() const { return x1 <= x0 || y1 <= y0; }
    Rect unite(const Rect& o) const
    {
        if (empty()) return o;
        if (o.empty()) return *this;
        return {std::min(x0, o.x0), std::min(y0, o.y0), std::max(x1, o.x1), std::max(y1, o.y1)};
    }
    Rect clip(int w, int h) const { return {std::max(x0, 0), std::max(y0, 0), std::min(x1, w), std::min(y1, h)}; }
};

// ---- the picture ---------------------------------------------------------------------------------
// The static picture is drawn once with the skin's glow as a blur over the whole canvas (exact).
// A frame draws only the moving parts, and their glow without a blur: a long line blurred is the
// same line with a soft profile across it, so each segment is drawn with its own profile (the line
// itself, plus 0.55 x its 1.1 px blur, at full size; 0.6 x its 3.6 px blur at quarter size, added back
// bilinearly). Work is kept to 8 x 8 tiles the moving parts reach, now or in the last frame.
class Raster
{
public:
    int W = 0, H = 0;
    std::vector<uint32_t> pic;    // the picture, XRGB (0 = the canvas's black)
    Rect dirty;                   // what the last frame() changed in pic

    void init(int w, int h)
    {
        W = w; H = h;
        const size_t n = (size_t)w * h;
        for (auto* p : {&R, &G, &B}) p->assign(n, 0.0f);
        mask.assign(n, 0.0f);
        tmp.assign(n, 0.0f);
        tmp2.assign(n, 0.0f);
        QW = (w + 3) / 4; QH = (h + 3) / 4;
        HW = (w + 1) / 2; HH = (h + 1) / 2;
        HS = HW + 4; QS = QW + 4;   // rows padded: one zero before, three after (compose reads 4 around a pixel group)
        for (auto* p : {&HR, &HG, &HB}) p->assign((size_t)HS * HH + 8, 0.0f);
        for (auto* p : {&QR, &QG, &QB}) p->assign((size_t)QS * QH + 8, 0.0f);
        half.assign((size_t)((w + 1) / 2) * ((h + 1) / 2) + 4, 0.0f);
        half2.assign(half.size(), 0.0f);
        stat.assign(n, 0);
        pic.assign(n, 0);
        TW = (w + 7) / 8; TH = (h + 7) / 8;
        tileNow.assign((size_t)TW * TH, 0);
        tilePrev.assign((size_t)TW * TH, 0);
    }

    // The static picture: drawn and glowed once, over the whole canvas (the blur, as the skin's).
    void buildStatic(const ChimeraLiveCmd* c, int n, const float* pts)
    {
        const Rect all{0, 0, W, H};
        clearPlanes(all);
        for (int k = 0; k < n; ++k)
        {
            const ChimeraLiveCmd& d = c[k];
            if (d.kind == kFill) continue;
            const float* p = pts + 2 * d.first;
            const float cr = d.r / 255.0f, cg = d.g / 255.0f, cb = d.b / 255.0f;
            sharpLine(p, (int)d.count, d.closed != 0, d.width, cr, cg, cb, d.o0, d.o1);
            if (d.kind == kHot) sharpLine(p, (int)d.count, d.closed != 0, d.width * 0.42f, cr + (1 - cr) * 0.55f, cg + (1 - cg) * 0.55f, cb + (1 - cb) * 0.55f, d.o0, d.o1);
        }
        glowPlane(R, all); glowPlane(G, all); glowPlane(B, all);
        for (int i = 0; i < W * H; ++i) stat[(size_t)i] = pack(R[(size_t)i], G[(size_t)i], B[(size_t)i]);
        clearPlanes(all);
        pic = stat;
        std::fill(tilePrev.begin(), tilePrev.end(), 0);
        dirty = all;
    }

#ifdef LF_PROFILE
    double tClear = 0, tFill = 0, tLines = 0, tCompose = 0; int composed = 0; long long evals = 0, segsDone = 0;
    static double clk() { return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now().time_since_epoch()).count(); }
#define LF_T(v) v = clk()
#else
#define LF_T(v) (void)0
#endif
    // One frame of the moving parts over the static picture.
    void frame(const ChimeraLiveCmd* c, int n, const float* pts)
    {
        double q0 = 0, q1 = 0, q2 = 0, q3 = 0, q4 = 0; (void)q0; (void)q1; (void)q2; (void)q3; (void)q4;
        LF_T(q0);
        // clear what the last frame drew
        for (int t = 0; t < TW * TH; ++t)
            if (tilePrev[(size_t)t]) clearTile(t % TW, t / TW);
        std::fill(tileNow.begin(), tileNow.end(), 0);
        LF_T(q1);
        // the tongue's inside first: the lines under it are hidden inside it as they are drawn
        int fillAt = n;
        for (int k = 0; k < n; ++k)
            if (c[k].kind == kFill) { fillAt = k; fill(pts + 2 * c[k].first, (int)c[k].count); break; }
        LF_T(q2);
        for (int k = 0; k < n; ++k)
        {
            const ChimeraLiveCmd& d = c[k];
            if (d.kind == kFill) continue;
            const int maskMode = d.kind == kClipped ? 1 : (k < fillAt ? 2 : 0);
            const float* p = pts + 2 * d.first;
            const float cr = d.r / 255.0f, cg = d.g / 255.0f, cb = d.b / 255.0f;
            glowLine(p, (int)d.count, d.closed != 0, d.width, cr, cg, cb, d.o0, d.o1, maskMode);
            if (d.kind == kHot)
                glowLine(p, (int)d.count, d.closed != 0, d.width * 0.42f, cr + (1 - cr) * 0.55f, cg + (1 - cg) * 0.55f, cb + (1 - cb) * 0.55f, d.o0, d.o1, maskMode);
        }
        LF_T(q3);
        // together, over the tiles drawn now or last time
        Rect box;
        for (int ty = 0; ty < TH; ++ty)
            for (int tx = 0; tx < TW; ++tx)
            {
                const size_t t = (size_t)ty * TW + tx;
                if (!tileNow[t] && !tilePrev[t]) continue;
                compose(tx, ty);
#ifdef LF_PROFILE
                ++composed;
#endif
                box = box.unite(Rect{tx * 8, ty * 8, std::min(tx * 8 + 8, W), std::min(ty * 8 + 8, H)});
            }
        LF_T(q4);
#ifdef LF_PROFILE
        tClear += q1 - q0; tFill += q2 - q1; tLines += q3 - q2; tCompose += q4 - q3;
#endif
        dirty = box;
        tilePrev.swap(tileNow);
    }

private:
    std::vector<float> R, G, B, mask, tmp, tmp2, half, half2, QR, QG, QB, HR, HG, HB;
    std::vector<uint32_t> stat;
    std::vector<uint8_t> tileNow, tilePrev;
    int QW = 0, QH = 0, HW = 0, HH = 0, TW = 0, TH = 0, HS = 0, QS = 0;
    float* hp(std::vector<float>& v) { return v.data() + 1; }   // a padded plane's (0, 0)
    std::vector<float> tmpXs;

    // a profile across a line by the square of the distance (px): LUT_N steps out to reach
    static constexpr int kLutN = 128;
    struct Lut { float v[kLutN + 1]; float r2 = 0, inv = 0; };
    static float bandErf(float d, float w, float sigma)
    {
        const float s = sigma * 1.41421356f;
        return 0.5f * (std::erf((d + w * 0.5f) / s) - std::erf((d - w * 0.5f) / s));
    }
    // the line itself, antialiased, with round ends
    static void makeNear(Lut& l, float w)
    {
        const float hw = std::max(w, 1.0f) * 0.5f, thin = std::min(w, 1.0f), reach = hw + 0.5f;
        l.r2 = reach * reach; l.inv = (float)kLutN / l.r2;
        for (int i = 0; i <= kLutN; ++i)
        {
            const float d = std::sqrt((float)i / l.inv);
            float cov = hw + 0.5f - d;
            l.v[i] = (cov < 0 ? 0 : cov > 1 ? 1 : cov) * thin;
        }
        l.v[kLutN] = 0.0f;
    }
    // 0.55 x the line blurred by 1.1 px (drawn at half size)
    static void makeSmall(Lut& l, float w)
    {
        const float reach = w * 0.5f + 3.3f;
        l.r2 = reach * reach; l.inv = (float)kLutN / l.r2;
        for (int i = 0; i <= kLutN; ++i) l.v[i] = 0.55f * bandErf(std::sqrt((float)i / l.inv), w, 1.1f);
        l.v[kLutN] = 0.0f;
    }
    // 0.6 x the line blurred by 3.6 px
    static void makeFar(Lut& l, float w)
    {
        const float reach = w * 0.5f + 11.0f;
        l.r2 = reach * reach; l.inv = (float)kLutN / l.r2;
        for (int i = 0; i <= kLutN; ++i) l.v[i] = 0.6f * bandErf(std::sqrt((float)i / l.inv), w, 3.6f);
        l.v[kLutN] = 0.0f;
    }

    static uint32_t pack(float r, float g, float b)
    {
        auto q = [](float v) { int i = (int)(v * 255.0f + 0.5f); return (uint32_t)(i < 0 ? 0 : i > 255 ? 255 : i); };
        return q(r) << 16 | q(g) << 8 | q(b);
    }

    void clearPlanes(const Rect& r)
    {
        for (int y = r.y0; y < r.y1; ++y)
        {
            const size_t a = (size_t)y * W + r.x0, k = (size_t)(r.x1 - r.x0);
            std::fill_n(&R[a], k, 0.0f); std::fill_n(&G[a], k, 0.0f); std::fill_n(&B[a], k, 0.0f); std::fill_n(&mask[a], k, 0.0f);
        }
    }
    void clearTile(int tx, int ty)
    {
        clearPlanes(Rect{tx * 8, ty * 8, std::min(tx * 8 + 8, W), std::min(ty * 8 + 8, H)});
        for (int hy = ty * 4; hy < std::min(ty * 4 + 4, HH); ++hy)
            for (int hx = tx * 4; hx < std::min(tx * 4 + 4, HW); ++hx)
            {
                const size_t i = (size_t)hy * HS + hx + 1;
                HR[i] = HG[i] = HB[i] = 0.0f;
            }
        for (int qy = ty * 2; qy < std::min(ty * 2 + 2, QH); ++qy)
            for (int qx = tx * 2; qx < std::min(tx * 2 + 2, QW); ++qx)
            {
                const size_t i = (size_t)qy * QS + qx + 1;
                QR[i] = QG[i] = QB[i] = 0.0f;
            }
    }
    void markTiles(float x0, float y0, float x1, float y1)
    {
        const int a = std::max(0, ifloor(x0) >> 3), b = std::min(TW - 1, ifloor(x1) >> 3);
        const int c = std::max(0, ifloor(y0) >> 3), d = std::min(TH - 1, ifloor(y1) >> 3);
        for (int ty = c; ty <= d; ++ty)
            for (int tx = a; tx <= b; ++tx) tileNow[(size_t)ty * TW + tx] = 1;
    }

    // the profiles for a width, made once (a few widths are used)
    struct Luts { float w; Lut nearL, smallL, farL; };
    std::vector<Luts> luts;
    const Luts& lutsFor(float w)
    {
        for (const Luts& l : luts) if (l.w == w) return l;
        luts.push_back(Luts{w, {}, {}, {}});
        makeNear(luts.back().nearL, w);
        makeSmall(luts.back().smallL, w);
        makeFar(luts.back().farL, w);
        return luts.back();
    }
    // the polyline with points it can do without (closer than 0.35 px to the line through their
    // neighbors kept) left out: the smooth curves come with many short segments
    std::vector<float> simp;
    std::vector<uint8_t> keepPt;
    void simplify(const float* p, int n, bool closed)
    {
        keepPt.assign((size_t)n, 0);
        keepPt[0] = keepPt[(size_t)n - 1] = 1;
        dp(p, 0, n - 1);
        simp.clear();
        for (int i = 0; i < n; ++i) if (keepPt[(size_t)i]) { simp.push_back(p[2 * i]); simp.push_back(p[2 * i + 1]); }
        (void)closed;
    }
    void dp(const float* p, int a, int b)
    {
        if (b <= a + 1) return;
        const float ax = p[2 * a], ay = p[2 * a + 1], dx = p[2 * b] - ax, dy = p[2 * b + 1] - ay, l2 = dx * dx + dy * dy;
        float worst = 0.0f; int at = -1;
        for (int i = a + 1; i < b; ++i)
        {
            const float rx = p[2 * i] - ax, ry = p[2 * i + 1] - ay;
            float d2;
            if (l2 < 1e-9f) d2 = rx * rx + ry * ry;
            else { const float c = rx * dy - ry * dx; d2 = c * c / l2; }
            if (d2 > worst) { worst = d2; at = i; }
        }
        if (worst > 0.1225f) { keepPt[(size_t)at] = 1; dp(p, a, at); dp(p, at, b); }
    }

    void glowLine(const float* p0, int n0, bool closed, float w, float r, float g, float b, float o0, float o1, int maskMode)
    {
        const Luts& L = lutsFor(w);
        const bool faded = o0 != o1;
        // a fading line keeps every point (its opacity runs segment by segment)
        const float* p = p0;
        int n = n0;
        if (!faded && n0 > 2) { simplify(p0, n0, closed); p = simp.data(); n = (int)simp.size() / 2; }
        // faint lines (the tongue's fibres) have a glow too faint to see beyond the near profile
        const bool reachFar = std::max(o0, o1) > 0.4f;
        const float reach = reachFar ? std::sqrt(L.farL.r2) : std::sqrt(L.smallL.r2);
        const int segs = closed ? n : n - 1;
#ifdef LF_PROFILE
        segsDone += segs;
#endif
        for (int i = 0; i < segs; ++i)
        {
            const int j = (i + 1) % n;
            const float o = o0 + (o1 - o0) * ((float)i + 0.5f) / (float)std::max(segs, 1);
            const float ax = p[2 * i], ay = p[2 * i + 1], bx = p[2 * j], by = p[2 * j + 1];
            segLut(R.data(), G.data(), B.data(), W, H, W, 1.0f, ax, ay, bx, by, L.nearL, r * o, g * o, b * o, maskMode);
            segLut(hp(HR), hp(HG), hp(HB), HW, HH, HS, 2.0f, ax, ay, bx, by, L.smallL, r * o, g * o, b * o, maskMode);
            if (reachFar) segLut(hp(QR), hp(QG), hp(QB), QW, QH, QS, 4.0f, ax, ay, bx, by, L.farL, r * o, g * o, b * o, maskMode);
            markTiles(std::min(ax, bx) - reach, std::min(ay, by) - reach, std::max(ax, bx) + reach, std::max(ay, by) + reach);
        }
    }

    // One segment's profile into planes of w x h pixels, each `scale` canvas px wide; the brighter
    // value kept. maskMode 1: only inside the tongue; 2: hidden inside it. Each row visits only the
    // pixels of the segment's capsule (its band and the round ends), not its whole box.
    void segLut(float* PR, float* PG, float* PB, int w, int h, int stride, float scale, float ax, float ay, float bx, float by, const Lut& l,
                float r, float g, float b, int maskMode)
    {
        if (maskMode == 1) segLutT<1>(PR, PG, PB, w, h, stride, scale, ax, ay, bx, by, l, r, g, b);
        else if (maskMode == 2) segLutT<2>(PR, PG, PB, w, h, stride, scale, ax, ay, bx, by, l, r, g, b);
        else segLutT<0>(PR, PG, PB, w, h, stride, scale, ax, ay, bx, by, l, r, g, b);
    }
    // the largest integer not above v, without a library call
    static inline int ifloor(float v) { const int i = (int)v; return (float)i > v ? i - 1 : i; }
    template <int M>
    void segLutT(float* PR, float* PG, float* PB, int w, int h, int stride, float scale, float ax, float ay, float bx, float by, const Lut& l,
                 float r, float g, float b)
    {
        const float reach = std::sqrt(l.r2);
        const float is = 1.0f / scale;
        const int y0 = std::max(0, ifloor((std::min(ay, by) - reach) * is)), y1 = std::min(h, ifloor((std::max(ay, by) + reach) * is) + 1);
        const float dx = bx - ax, dy = by - ay, l2 = dx * dx + dy * dy, inv = l2 > 1e-12f ? 1.0f / l2 : 0.0f;
        const float len = std::sqrt(l2), ux = len > 1e-6f ? dx / len : 1.0f, uy = len > 1e-6f ? dy / len : 0.0f;
        for (int y = y0; y < y1; ++y)
        {
            const float py = ((float)y + 0.5f) * scale;
            const float ry = py - ay;
            // the capsule's x range on this row: the two end discs and the band between them
            float lo = 1e9f, hi = -1e9f;
            auto disc = [&](float cx, float cy) {
                const float e = py - cy, q = l.r2 - e * e;
                if (q > 0.0f) { const float s = std::sqrt(q); lo = std::min(lo, cx - s); hi = std::max(hi, cx + s); }
            };
            disc(ax, ay);
            disc(bx, by);
            if (len > 1e-6f)
            {
                // along = (x - ax) ux + ry uy in [0, len]; across = -(x - ax) uy + ry ux in (-reach, reach)
                float bl = -1e9f, bh = 1e9f;
                auto within = [&](float k, float c, float a0, float a1) {   // a0 < k x + c < a1
                    if (std::fabs(k) < 1e-9f) { if (c <= a0 || c >= a1) { bl = 1e9f; bh = -1e9f; } return; }
                    float x0 = (a0 - c) / k, x1 = (a1 - c) / k;
                    if (x0 > x1) std::swap(x0, x1);
                    bl = std::max(bl, x0); bh = std::min(bh, x1);
                };
                within(ux, -ax * ux + ry * uy, 0.0f, len);
                within(-uy, ax * uy + ry * ux, -reach, reach);
                if (bl < bh) { lo = std::min(lo, bl); hi = std::max(hi, bh); }
            }
            if (hi < lo) continue;
            const int x0 = std::max(0, ifloor(lo * is - 0.5f)), x1 = std::min(w, ifloor(hi * is + 0.5f) + 1);
            for (int x = x0; x < x1; ++x)
            {
                const float px = ((float)x + 0.5f) * scale, rx = px - ax;
                float t = (rx * dx + ry * dy) * inv;
                t = t < 0.0f ? 0.0f : t > 1.0f ? 1.0f : t;
                const float qx = rx - t * dx, qy = ry - t * dy, d2 = qx * qx + qy * qy;
#ifdef LF_PROFILE
                ++evals;
#endif
                if (d2 >= l.r2) continue;
                const float f = d2 * l.inv;
                const int k = (int)f;
                float v = l.v[k] + (l.v[k + 1] - l.v[k]) * (f - (float)k);
                if (M)
                {
                    const int mx = std::min((int)px, W - 1), my = std::min((int)py, H - 1);
                    const float m = mask[(size_t)my * W + mx];
                    v *= M == 1 ? m : 1.0f - m;
                }
                const size_t i = (size_t)y * stride + x;
                PR[i] = std::max(PR[i], r * v);
                PG[i] = std::max(PG[i], g * v);
                PB[i] = std::max(PB[i], b * v);
            }
        }
    }

    // the picture in one tile: the static picture (hidden inside the tongue), the line itself, and the
    // two glows brought up from half and quarter size (bilinear, their pixels centered), four pixels at a
    // time: in a group of four the half-size samples are h[2k-1 .. 2k+2] and the quarter-size ones
    // q[k-1 .. k+2] (k = x / 4 or x / 2 ... see below), so each is one read and two shuffles
    typedef float F4 __attribute__((vector_size(16)));
    typedef int32_t I4 __attribute__((vector_size(16)));
    static F4 ld(const float* p) { F4 v; std::memcpy(&v, p, 16); return v; }
    void compose(int tx, int ty)
    {
        const F4 one = {1, 1, 1, 1}, zero = {0, 0, 0, 0};
        // weights of the right-hand sample in a group: half size .75 .25 .75 .25; quarter .625 .875 .125 .375
        const F4 hu = {0.75f, 0.25f, 0.75f, 0.25f}, qu = {0.625f, 0.875f, 0.125f, 0.375f};
        const int xEnd = std::min(tx * 8 + 8, W);
        for (int y = ty * 8; y < std::min(ty * 8 + 8, H); ++y)
        {
            // half rows: (y + 0.5) / 2 - 0.5 = (y - 0.5) / 2; quarter rows: (y - 1.5) / 4
            const int jy = (y >= 1) ? (y - 1) >> 1 : -1;
            const float hv = (y & 1) ? 0.25f : 0.75f;
            const int ha = std::max(jy, 0), hb = std::min(jy + 1, HH - 1);
            const int iy = (y >= 2) ? (y - 2) >> 2 : -1;
            static const float qvt[4] = {0.625f, 0.875f, 0.125f, 0.375f};
            const float qv = qvt[y & 3];
            const int qa = std::max(iy, 0), qb = std::min(iy + 1, QH - 1);
            const float* H0[3] = {&HR[(size_t)ha * HS + 1], &HG[(size_t)ha * HS + 1], &HB[(size_t)ha * HS + 1]};
            const float* H1[3] = {&HR[(size_t)hb * HS + 1], &HG[(size_t)hb * HS + 1], &HB[(size_t)hb * HS + 1]};
            const float* Q0[3] = {&QR[(size_t)qa * QS + 1], &QG[(size_t)qa * QS + 1], &QB[(size_t)qa * QS + 1]};
            const float* Q1[3] = {&QR[(size_t)qb * QS + 1], &QG[(size_t)qb * QS + 1], &QB[(size_t)qb * QS + 1]};
            const float* P[3] = {&R[(size_t)y * W], &G[(size_t)y * W], &B[(size_t)y * W]};
            for (int x = tx * 8; x < xEnd; x += 4)
            {
                if (x + 4 > W) { composeTail(x, y, xEnd); break; }
                const size_t i = (size_t)y * W + x;
                I4 st; std::memcpy(&st, &stat[i], 16);
                const F4 keep = (one - ld(&mask[i])) * (1.0f / 255.0f);
                const int k2 = x >> 1, k4 = x >> 2;   // half: samples 2k-1 .. 2k+2 = k2-1 .. k2+2; quarter: k4-1 .. k4+2
                F4 out[3];
                for (int c = 0; c < 3; ++c)
                {
                    const F4 h0 = ld(H0[c] + k2 - 1), h1 = ld(H1[c] + k2 - 1);
                    const F4 hrow = h0 + (h1 - h0) * hv;
                    const F4 hl = __builtin_shufflevector(hrow, hrow, 0, 1, 1, 2), hr = __builtin_shufflevector(hrow, hrow, 1, 2, 2, 3);
                    const F4 q0 = ld(Q0[c] + k4 - 1), q1 = ld(Q1[c] + k4 - 1);
                    const F4 qrow = q0 + (q1 - q0) * qv;
                    const F4 ql = __builtin_shufflevector(qrow, qrow, 0, 0, 1, 1), qr = __builtin_shufflevector(qrow, qrow, 1, 1, 2, 2);
                    const I4 sc = (st >> (16 - 8 * c)) & 255;
                    out[c] = __builtin_convertvector(sc, F4) * keep + ld(P[c] + x) + hl + (hr - hl) * hu + ql + (qr - ql) * qu;
                    out[c] = out[c] < zero ? zero : out[c];
                    out[c] = out[c] > one ? one : out[c];
                }
                const F4 half = {0.5f, 0.5f, 0.5f, 0.5f};
                const I4 r = __builtin_convertvector(out[0] * 255.0f + half, I4), g = __builtin_convertvector(out[1] * 255.0f + half, I4),
                         b = __builtin_convertvector(out[2] * 255.0f + half, I4);
                const I4 px = r << 16 | g << 8 | b;
                std::memcpy(&pic[i], &px, 16);
            }
        }
    }
    // a group at the canvas's right edge that is not four wide: one pixel at a time
    void composeTail(int x0, int y, int x1)
    {
        for (int x = x0; x < x1; ++x)
        {
            const float fx = ((float)x + 0.5f) * 0.5f - 0.5f, fy = ((float)y + 0.5f) * 0.5f - 0.5f;
            const float gx = ((float)x + 0.5f) * 0.25f - 0.5f, gy = ((float)y + 0.5f) * 0.25f - 0.5f;
            auto bil = [](const std::vector<float>& v, int stride, int w, int h, float fx, float fy) {
                const int ix = ifloor(fx), iy = ifloor(fy);
                const float tx = fx - (float)ix, ty = fy - (float)iy;
                auto at = [&](int xx, int yy) { xx = std::min(std::max(xx, 0), w - 1); yy = std::min(std::max(yy, 0), h - 1); return v[(size_t)yy * stride + xx + 1]; };
                return (at(ix, iy) * (1 - tx) + at(ix + 1, iy) * tx) * (1 - ty) + (at(ix, iy + 1) * (1 - tx) + at(ix + 1, iy + 1) * tx) * ty;
            };
            const size_t i = (size_t)y * W + x;
            const uint32_t s = stat[i];
            const float keep = (1.0f - mask[i]) * (1.0f / 255.0f);
            pic[i] = pack((float)(s >> 16 & 255) * keep + R[i] + bil(HR, HS, HW, HH, fx, fy) + bil(QR, QS, QW, QH, gx, gy),
                          (float)(s >> 8 & 255) * keep + G[i] + bil(HG, HS, HW, HH, fx, fy) + bil(QG, QS, QW, QH, gx, gy),
                          (float)(s & 255) * keep + B[i] + bil(HB, HS, HW, HH, fx, fy) + bil(QB, QS, QW, QH, gx, gy));
        }
    }

    // the polygon's coverage into mask (even-odd, 4 rows a pixel, exact along each row)
    void fill(const float* p, int n)
    {
        float yMin = 1e9f, yMax = -1e9f, xMin = 1e9f, xMax = -1e9f;
        for (int i = 0; i < n; ++i)
        {
            yMin = std::min(yMin, p[2 * i + 1]); yMax = std::max(yMax, p[2 * i + 1]);
            xMin = std::min(xMin, p[2 * i]); xMax = std::max(xMax, p[2 * i]);
        }
        const int y0 = std::max(0, (int)std::floor(yMin)), y1 = std::min(H, (int)std::ceil(yMax));
        markTiles(xMin, yMin, xMax, yMax);
        std::vector<float>& xs = tmpXs;
        for (int y = y0; y < y1; ++y)
        {
            for (int s = 0; s < 4; ++s)
            {
                const float sy = (float)y + ((float)s + 0.5f) * 0.25f;
                xs.clear();
                for (int i = 0; i < n; ++i)
                {
                    const int j = (i + 1) % n;
                    const float ay = p[2 * i + 1], by = p[2 * j + 1];
                    if ((ay <= sy) == (by <= sy)) continue;
                    const float ax = p[2 * i], bx = p[2 * j];
                    xs.push_back(ax + (sy - ay) / (by - ay) * (bx - ax));
                }
                std::sort(xs.begin(), xs.end());
                for (size_t k = 0; k + 1 < xs.size(); k += 2)
                {
                    const float xa = std::max(xs[k], 0.0f), xb = std::min(xs[k + 1], (float)W);
                    if (xb <= xa) continue;
                    for (int x = (int)std::floor(xa); x < (int)std::ceil(xb); ++x)
                    {
                        const float cover = std::min(xb, (float)x + 1.0f) - std::max(xa, (float)x);
                        if (cover > 0.0f) { float& m = mask[(size_t)y * W + x]; m = std::min(1.0f, m + cover * 0.25f); }
                    }
                }
            }
        }
    }

    // ---- the static picture's exact pieces: sharp lines and the blur ----
    void sharpLine(const float* p, int n, bool closed, float w, float r, float g, float b, float o0, float o1)
    {
        const int segs = closed ? n : n - 1;
        for (int i = 0; i < segs; ++i)
        {
            const int j = (i + 1) % n;
            const float o = o0 + (o1 - o0) * ((float)i + 0.5f) / (float)std::max(segs, 1);
            sharpSeg(p[2 * i], p[2 * i + 1], p[2 * j], p[2 * j + 1], w, r * o, g * o, b * o);
        }
    }
    void sharpSeg(float ax, float ay, float bx, float by, float w, float r, float g, float b)
    {
        const float hw = std::max(w, 1.0f) * 0.5f, thin = std::min(w, 1.0f), reach = hw + 0.5f;
        const int x0 = std::max(0, (int)std::floor(std::min(ax, bx) - reach)), x1 = std::min(W, (int)std::ceil(std::max(ax, bx) + reach));
        const int y0 = std::max(0, (int)std::floor(std::min(ay, by) - reach)), y1 = std::min(H, (int)std::ceil(std::max(ay, by) + reach));
        const float dx = bx - ax, dy = by - ay, l2 = dx * dx + dy * dy, inv = l2 > 1e-12f ? 1.0f / l2 : 0.0f;
        for (int y = y0; y < y1; ++y)
            for (int x = x0; x < x1; ++x)
            {
                const float px = (float)x + 0.5f, py = (float)y + 0.5f;
                float t = ((px - ax) * dx + (py - ay) * dy) * inv;
                t = t < 0 ? 0 : t > 1 ? 1 : t;
                const float qx = ax + t * dx - px, qy = ay + t * dy - py;
                float cov = reach - std::sqrt(qx * qx + qy * qy);
                if (cov <= 0) continue;
                cov = (cov > 1 ? 1 : cov) * thin;
                const size_t i = (size_t)y * W + x;
                R[i] = std::max(R[i], r * cov); G[i] = std::max(G[i], g * cov); B[i] = std::max(B[i], b * cov);
            }
    }
    // the skin's glow on one plane, in place: v + 0.55 x a 5-tap binomial blur (sigma 1.0) + 0.6 x a
    // blur at half size (box passes 3, 5, 3: sigma 3.65 at full size), back up bilinearly
    void glowPlane(std::vector<float>& P, const Rect& r)
    {
        const int w = r.x1 - r.x0, h = r.y1 - r.y0;
        for (int y = r.y0; y < r.y1; ++y)
        {
            const float* s = &P[(size_t)y * W];
            float* d = &tmp[(size_t)y * W];
            for (int x = r.x0; x < r.x1; ++x)
            {
                auto at = [&](int xx) { return (xx >= r.x0 && xx < r.x1) ? s[xx] : 0.0f; };
                d[x] = (at(x - 2) + at(x + 2) + 4.0f * (at(x - 1) + at(x + 1)) + 6.0f * s[x]) * (1.0f / 16.0f);
            }
        }
        for (int y = r.y0; y < r.y1; ++y)
        {
            auto row = [&](int yy) -> const float* { return (yy >= r.y0 && yy < r.y1) ? &tmp[(size_t)yy * W] : nullptr; };
            const float *m2 = row(y - 2), *m1 = row(y - 1), *c0 = row(y), *p1 = row(y + 1), *p2 = row(y + 2);
            float* d = &tmp2[(size_t)y * W];
            for (int x = r.x0; x < r.x1; ++x)
                d[x] = ((m2 ? m2[x] : 0.0f) + (p2 ? p2[x] : 0.0f) + 4.0f * ((m1 ? m1[x] : 0.0f) + (p1 ? p1[x] : 0.0f)) + 6.0f * c0[x]) * (1.0f / 16.0f);
        }
        const int hw = (w + 1) / 2, hh = (h + 1) / 2;
        for (int y = 0; y < hh; ++y)
            for (int x = 0; x < hw; ++x)
            {
                float s = 0.0f;
                for (int dy = 0; dy < 2; ++dy)
                    for (int dx = 0; dx < 2; ++dx)
                    {
                        const int xx = r.x0 + 2 * x + dx, yy = r.y0 + 2 * y + dy;
                        if (xx < r.x1 && yy < r.y1) s += P[(size_t)yy * W + xx];
                    }
                half[(size_t)y * hw + x] = s * 0.25f;
            }
        boxH(half, half2, hw, hh, 1); boxH(half2, half, hw, hh, 2); boxH(half, half2, hw, hh, 1);
        boxV(half2, half, hw, hh, 1); boxV(half, half2, hw, hh, 2); boxV(half2, half, hw, hh, 1);
        for (int y = r.y0; y < r.y1; ++y)
        {
            const float fy = ((float)(y - r.y0) + 0.5f) * 0.5f - 0.5f;
            const int iy = (int)std::floor(fy);
            const float ty = fy - (float)iy;
            const int ya = std::min(std::max(iy, 0), hh - 1), yb = std::min(std::max(iy + 1, 0), hh - 1);
            for (int x = r.x0; x < r.x1; ++x)
            {
                const float fx = ((float)(x - r.x0) + 0.5f) * 0.5f - 0.5f;
                const int ix = (int)std::floor(fx);
                const float tx = fx - (float)ix;
                const int xa = std::min(std::max(ix, 0), hw - 1), xb = std::min(std::max(ix + 1, 0), hw - 1);
                const float a = half[(size_t)ya * hw + xa] * (1 - tx) + half[(size_t)ya * hw + xb] * tx;
                const float b = half[(size_t)yb * hw + xa] * (1 - tx) + half[(size_t)yb * hw + xb] * tx;
                const size_t i = (size_t)y * W + x;
                P[i] = P[i] + 0.55f * tmp2[i] + 0.6f * (a * (1 - ty) + b * ty);
            }
        }
    }
    static void boxH(const std::vector<float>& s, std::vector<float>& d, int w, int h, int rad)
    {
        const float k = 1.0f / (float)(2 * rad + 1);
        for (int y = 0; y < h; ++y)
        {
            const float* a = &s[(size_t)y * w];
            float* o = &d[(size_t)y * w];
            float sum = 0.0f;
            for (int x = -rad; x <= rad; ++x) if (x >= 0 && x < w) sum += a[x];
            for (int x = 0; x < w; ++x)
            {
                o[x] = sum * k;
                const int add = x + rad + 1, sub = x - rad;
                if (add < w) sum += a[add];
                if (sub >= 0) sum -= a[sub];
            }
        }
    }
    static void boxV(const std::vector<float>& s, std::vector<float>& d, int w, int h, int rad)
    {
        const float k = 1.0f / (float)(2 * rad + 1);
        for (int x = 0; x < w; ++x)
        {
            float sum = 0.0f;
            for (int y = -rad; y <= rad; ++y) if (y >= 0 && y < h) sum += s[(size_t)y * w + x];
            for (int y = 0; y < h; ++y)
            {
                d[(size_t)y * w + x] = sum * k;
                const int add = y + rad + 1, sub = y - rad;
                if (add < h) sum += s[(size_t)add * w + x];
                if (sub >= 0) sum -= s[(size_t)sub * w + x];
            }
        }
    }
};

} // namespace lf
#include "live_gpu.h"
namespace lf {

#ifndef LF_RASTER_ONLY
// ---- the log ---------------------------------------------------------------------------------------
inline void logf(const char* fmt, ...)
#if defined(__GNUC__)
    __attribute__((format(printf, 1, 2)))
#endif
    ;
inline void logf(const char* fmt, ...)
{
#if LF_LINUX
    static std::mutex mu;
    static FILE* f = nullptr;
    std::lock_guard<std::mutex> lock(mu);
    if (!f)
    {
        Dl_info di;
        if (dladdr((void*)&cm_live_new, &di) && di.dli_fname)
        {
            std::string p = di.dli_fname;   // <folder>/VST/<slug>.so
            for (int k = 0; k < 2; ++k) { const size_t s = p.rfind('/'); if (s != std::string::npos) p.resize(s); }
            p += "/live_face.log";
            f = std::fopen(p.c_str(), "a");
        }
        if (!f) f = std::fopen("/tmp/live_face.log", "a");
        if (!f) return;
    }
    timespec t; clock_gettime(CLOCK_MONOTONIC, &t);
    std::fprintf(f, "%10.3f ", (double)t.tv_sec + t.tv_nsec * 1e-9);
    va_list ap; va_start(ap, fmt); std::vfprintf(f, fmt, ap); va_end(ap);
    std::fputc('\n', f);
    std::fflush(f);
#else
    (void)fmt;
#endif
}

// ---- the display ----------------------------------------------------------------------------------
#if LF_LINUX
// the few libdrm types used (xf86drmMode.h layout); the functions are looked up at run time, so the
// plugin links nothing new (MPC has libdrm loaded)
struct ModeInfo { uint32_t clock; uint16_t hdisplay, hsync_start, hsync_end, htotal, hskew; uint16_t vdisplay, vsync_start, vsync_end, vtotal, vscan; uint32_t vrefresh, flags, type; char name[32]; };
struct ModeRes { int count_fbs; uint32_t* fbs; int count_crtcs; uint32_t* crtcs; int count_connectors; uint32_t* connectors; int count_encoders; uint32_t* encoders; uint32_t min_width, max_width, min_height, max_height; };
struct ModeCrtc { uint32_t crtc_id, buffer_id, x, y, width, height; int mode_valid; ModeInfo mode; int gamma_size; };
struct ModeFB2 { uint32_t fb_id, width, height, pixel_format; uint64_t modifier; uint32_t flags; uint32_t handles[4], pitches[4], offsets[4]; };
struct MapDumb { uint32_t handle, pad; uint64_t offset; };
struct GemClose { uint32_t handle, pad; };
#define LF_IOCTL_MAP_DUMB    _IOWR('d', 0xB3, lf::MapDumb)
#define LF_IOCTL_GEM_CLOSE   _IOW('d', 0x09, lf::GemClose)
#define LF_IOCTL_DROP_MASTER _IO('d', 0x1f)
// the hardware layer (see Screen::planeSetup): libdrm's plane structures, and the kernel's for dumb
// buffers and the vertical-blank wait
struct PlaneRes { uint32_t count_planes; uint32_t* planes; };
struct ModePlane { uint32_t count_formats; uint32_t* formats; uint32_t plane_id, crtc_id, fb_id, crtc_x, crtc_y, x, y, possible_crtcs, gamma_size; };
struct ObjProps { uint32_t count_props; uint32_t* props; uint64_t* prop_values; };
struct PropRes { uint32_t prop_id, flags; char name[32]; };   // the rest of libdrm's struct is not read
struct CreateDumb { uint32_t height, width, bpp, flags, handle, pitch; uint64_t size; };
struct DestroyDumb { uint32_t handle; };
union VBlank
{
    struct { uint32_t type, sequence; unsigned long signal; } request;
    struct { uint32_t type, sequence; long tval_sec, tval_usec; } reply;
};
#define LF_IOCTL_CREATE_DUMB  _IOWR('d', 0xB2, lf::CreateDumb)
#define LF_IOCTL_DESTROY_DUMB _IOWR('d', 0xB4, lf::DestroyDumb)
#define LF_IOCTL_WAIT_VBLANK  _IOWR('d', 0x3a, lf::VBlank)

struct Drm
{
    ModeRes* (*getResources)(int) = nullptr;
    void (*freeResources)(ModeRes*) = nullptr;
    ModeCrtc* (*getCrtc)(int, uint32_t) = nullptr;
    void (*freeCrtc)(ModeCrtc*) = nullptr;
    ModeFB2* (*getFB2)(int, uint32_t) = nullptr;
    void (*freeFB2)(ModeFB2*) = nullptr;
    bool load()
    {
        getResources = (ModeRes* (*)(int))dlsym(RTLD_DEFAULT, "drmModeGetResources");
        freeResources = (void (*)(ModeRes*))dlsym(RTLD_DEFAULT, "drmModeFreeResources");
        getCrtc = (ModeCrtc* (*)(int, uint32_t))dlsym(RTLD_DEFAULT, "drmModeGetCrtc");
        freeCrtc = (void (*)(ModeCrtc*))dlsym(RTLD_DEFAULT, "drmModeFreeCrtc");
        getFB2 = (ModeFB2* (*)(int, uint32_t))dlsym(RTLD_DEFAULT, "drmModeGetFB2");
        freeFB2 = (void (*)(ModeFB2*))dlsym(RTLD_DEFAULT, "drmModeFreeFB2");
        return getResources && freeResources && getCrtc && freeCrtc && getFB2 && freeFB2;
    }
    // the hardware layer's functions (all in the libdrm MPC already has loaded)
    PlaneRes* (*getPlaneRes)(int) = nullptr;
    void (*freePlaneRes)(PlaneRes*) = nullptr;
    ModePlane* (*getPlane)(int, uint32_t) = nullptr;
    void (*freePlane)(ModePlane*) = nullptr;
    ObjProps* (*objProps)(int, uint32_t, uint32_t) = nullptr;
    void (*freeObjProps)(ObjProps*) = nullptr;
    PropRes* (*getProperty)(int, uint32_t) = nullptr;
    void (*freeProperty)(PropRes*) = nullptr;
    int (*setPlane)(int, uint32_t, uint32_t, uint32_t, uint32_t, int32_t, int32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t) = nullptr;
    int (*addFB2)(int, uint32_t, uint32_t, uint32_t, const uint32_t*, const uint32_t*, const uint32_t*, uint32_t*, uint32_t) = nullptr;
    int (*rmFB)(int, uint32_t) = nullptr;
    int (*setClientCap)(int, uint64_t, uint64_t) = nullptr;
    bool loadPlanes()
    {
        getPlaneRes = (PlaneRes* (*)(int))dlsym(RTLD_DEFAULT, "drmModeGetPlaneResources");
        freePlaneRes = (void (*)(PlaneRes*))dlsym(RTLD_DEFAULT, "drmModeFreePlaneResources");
        getPlane = (ModePlane* (*)(int, uint32_t))dlsym(RTLD_DEFAULT, "drmModeGetPlane");
        freePlane = (void (*)(ModePlane*))dlsym(RTLD_DEFAULT, "drmModeFreePlane");
        objProps = (ObjProps* (*)(int, uint32_t, uint32_t))dlsym(RTLD_DEFAULT, "drmModeObjectGetProperties");
        freeObjProps = (void (*)(ObjProps*))dlsym(RTLD_DEFAULT, "drmModeFreeObjectProperties");
        getProperty = (PropRes* (*)(int, uint32_t))dlsym(RTLD_DEFAULT, "drmModeGetProperty");
        freeProperty = (void (*)(PropRes*))dlsym(RTLD_DEFAULT, "drmModeFreeProperty");
        setPlane = (int (*)(int, uint32_t, uint32_t, uint32_t, uint32_t, int32_t, int32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t, uint32_t))dlsym(RTLD_DEFAULT, "drmModeSetPlane");
        addFB2 = (int (*)(int, uint32_t, uint32_t, uint32_t, const uint32_t*, const uint32_t*, const uint32_t*, uint32_t*, uint32_t))dlsym(RTLD_DEFAULT, "drmModeAddFB2");
        rmFB = (int (*)(int, uint32_t))dlsym(RTLD_DEFAULT, "drmModeRmFB");
        setClientCap = (int (*)(int, uint64_t, uint64_t))dlsym(RTLD_DEFAULT, "drmSetClientCap");
        return getPlaneRes && freePlaneRes && getPlane && freePlane && objProps && freeObjProps && getProperty && freeProperty &&
               setPlane && addFB2 && rmFB && setClientCap;
    }
};

// A 32-bit XRGB buffer seen in landscape (1280 x 800). A portrait panel (Gen 1) is turned a quarter:
// landscape x runs up the buffer's rows (mpc-vst-tuner's convention, verified on a Key 37).
struct Surf
{
    uint8_t* base = nullptr; size_t len = 0; uint32_t pitch = 0; int turn = 0, lw = 0, lh = 0;
    uint32_t* at(int x, int y) const
    {
        if (turn) return (uint32_t*)(base + (size_t)(lw - 1 - x) * pitch) + y;
        return (uint32_t*)(base + (size_t)y * pitch) + x;
    }
};

struct FbMap
{
    uint32_t fbId = 0; Surf s;
    std::vector<uint32_t> shadow;   // what this buffer has from us (canvas-sized), valid while `valid`
    bool valid = false;
    uint64_t serial = 0;
    uint32_t wit[32] = {};
    Rect pending;                   // what the picture changed since this buffer last had it
    std::vector<uint8_t> vis;       // canvas rows whose markers this buffer has (see visible())
    std::vector<uint8_t> rclip;     // source mode: rows whose right marker is covered (the Q-Link panel)
    bool reopened = false;          // a covered row came back: the head goes in there again
    double visAt = -1;              // when vis was last read
    bool guard = false;             // MPC's own picture (see findSource): a pixel we have not written
                                    // is written only while it still holds the canvas's black
    bool appMapped = false;         // the mapping is MPC's own (checked with mincore before each use)
};

inline bool near(uint32_t px, uint32_t want)
{
    for (int s = 0; s < 24; s += 8) { const int d = (int)(px >> s & 255) - (int)(want >> s & 255); if (d < -6 || d > 6) return false; }
    return true;
}

// the instance allowed to draw (the last one whose GPU Face went on)
inline std::atomic<const void*>& owner() { static std::atomic<const void*> o{nullptr}; return o; }

// The drawing thread starts the first time GPU Face goes on and then stays (with its GPU context)
// until the plugin closes: going off only pauses it, so switching GPU Face on and off costs
// nothing after the first time.
class Screen
{
public:
    void start(const LiveSnapHandle* snap)
    {
        std::lock_guard<std::mutex> lock(mu_);
        owner().store(this);
        paused_.store(false);
        if (running_.load()) return;
        snap_ = snap;
        quit_.store(false);
        running_.store(true);
        try { th_ = std::thread([this] { run(); }); }
        catch (...) { running_.store(false); }
    }
    // GPU Face off: stops drawing (the thread waits, 20 checks a second)
    void pause()
    {
        std::lock_guard<std::mutex> lock(mu_);
        const void* me = this;
        owner().compare_exchange_strong(me, nullptr);
        paused_.store(true);
    }
    // the plugin closing: ends the thread
    void stop()
    {
        std::lock_guard<std::mutex> lock(mu_);
        const void* me = this;
        owner().compare_exchange_strong(me, nullptr);
        if (!running_.load()) return;
        quit_.store(true);
        if (th_.joinable()) th_.join();
        running_.store(false);
    }
    bool on() const { return running_.load() && !paused_.load(); }
    ~Screen() { stop(); }

private:
    std::mutex mu_;
    std::thread th_;
    std::atomic<bool> running_{false}, quit_{false}, paused_{false};
    const LiveSnapHandle* snap_ = nullptr;
    Drm drm_;
    int fd_ = -1;
    uint32_t crtc_ = 0, lastFb_ = 0;
    int crtcIndex_ = 0;             // the CRTC's place in the card's list (planes' possible_crtcs, vblank waits)
    FbMap maps_[4]; int nmaps_ = 0;
    // MPC's own picture of the screen (see findSource): on a portrait panel MPC paints its landscape
    // UI into one buffer of its own and, at every flip, has the display's 2D accelerator rotate all
    // of it into the hidden screen buffer. The head written there goes to the screen with every flip.
    FbMap src_; bool haveSrc_ = false, srcTried_ = false; std::string srcHow_;
    // The hardware layer (planeSetup): the head on a spare overlay plane of the display, over MPC's
    // picture, as sunskiefer's VADER and reMixXXL do on the Force (same chip). MPC's repaints, the
    // accelerator's copies and its flips never touch it; MPC's buffers are only read (markers).
    bool planeTried_ = false, planeOn_ = false, planeNoVblank_ = false, planeFull_ = true;
    int planeFd_ = -1, planeW_ = 0, planeLw_ = 0;       // MPC's own display handle; shown width (canvas x, 0 = hidden)
    uint32_t planeId_ = 0, planeFb_ = 0, planeHandle_ = 0;
    size_t planeLen_ = 0;
    Surf planeS_;                   // the layer's buffer, addressed in canvas coordinates
    std::vector<uint32_t> planeSh_; // what the layer's buffer has (the ARGB values written)
    // Rows whose left marker MPC has covered or dimmed (a notice such as "Overdubbing to arrangement"
    // over the lower part of the page): the layer stays up, and is see-through there wherever MPC's
    // own picture has something (its text), read from MPC's picture after each flip
    std::vector<uint8_t> planeMask_, planeMaskRow_;
    Rect planeMaskDirty_;
    Rect planePending_;
    uint64_t planeSerial_ = 0;
    int planeShows_ = 0, planeHides_ = 0, planeTrims_ = 0, planeFails_ = 0;
    Rect lastD_, prevD_;            // the last two frames' changed boxes
    Rect moving_;                   // every box a frame has changed so far: where the head moves
    bool found_ = false;
    int cx_ = 0, cy_ = 0, cw_ = 0, ch_ = 0, phase_ = 0;
    int witX_[32] = {}, witY_[32] = {}, nwit_ = 0;
    std::vector<uint8_t> witMask_;  // canvas pixels that are witnesses: the copy leaves them to the witness step
    // Source mode: canvas pixels where MPC has drawn something of its own over the head (the Q-Link
    // panel sliding in from the right, a popup). Left alone in MPC's picture and on the screen; when
    // MPC takes it away (a witness under it turns black), MPC's picture is written in full again.
    std::vector<uint8_t> mpcMask_; int mpcCount_ = 0;
    bool panelLog_ = true;          // the Q-Link panel's place, logged once after each adopt
    int diagLeft_ = 0;              // flip checks still to describe in the log (after each adopt)
    uint64_t serial_ = 0;
    Raster ras_;
    GpuRaster gpu_;
    bool useGpu_ = false;
    // Watching for MPC's next screen and copying the head runs at SCHED_FIFO 1: the lowest real-time
    // priority, above MPC's UI (normal class, on the same core) so the thread wakes within
    // microseconds of a new screen, below MPC's audio (SCHED_RR 20) and the kernel's interrupt
    // threads (50), so it never delays them. Its work there is short (a few witness reads a
    // millisecond, a copy of under a millisecond after each new screen). The GPU drawing and the
    // canvas search run in the normal class (nice 0).
    int rtState_ = -1;   // -1 unknown, 0 normal, 1 real-time
    bool rtFailed_ = false;
    void realtime(bool on)
    {
        if (rtFailed_ && on) return;
        if (rtState_ == (on ? 1 : 0)) return;
        sched_param sp{};
        sp.sched_priority = on ? 1 : 0;
        const int err = pthread_setschedparam(pthread_self(), on ? SCHED_FIFO : SCHED_OTHER, &sp);
        if (err != 0)
        {
            if (on) { rtFailed_ = true; logf("thread: real-time priority refused (error %d): watching at nice 0", err); }
            return;
        }
        rtState_ = on ? 1 : 0;
        if (!on) setpriority(PRIO_PROCESS, (id_t)syscall(SYS_gettid), 0);
    }
    const std::vector<uint32_t>& pic() const { return useGpu_ ? gpu_.pic : ras_.pic; }
    ChimeraLive* live_ = nullptr;
    // statistics
    int frames_ = 0, blits_ = 0, repaints_ = 0, flips_ = 0, aborts_ = 0, pixels_ = 0, ready_ = 0, late_ = 0, ahead_ = 0;
    int srcRepaints_ = 0, guarded_ = 0;
    uint32_t srcFulls_ = 0, srcFullsAtFlip_ = 0;   // full writes into MPC's picture, and how many the last flip saw
    double crtcMax_ = 0;
    int partial_ = 0;
    double srcCopyCpu_ = 0, scrCopyCpu_ = 0;
    double blitCpu_ = 0, drawCpu_ = 0, buildCpu_ = 0, segCpu_ = 0, submitCpu_ = 0, readCpu_ = 0;

    static double now() { timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (double)t.tv_sec + t.tv_nsec * 1e-9; }
    static double cpu() { timespec t; clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t); return (double)t.tv_sec + t.tv_nsec * 1e-9; }

    void unmapAll() { for (int i = 0; i < nmaps_; ++i) munmap(maps_[i].s.base, maps_[i].s.len); nmaps_ = 0; }
    void dropSource()
    {
        if (haveSrc_ && !src_.appMapped && src_.s.base) munmap(src_.s.base, src_.s.len);
        src_ = FbMap(); haveSrc_ = false;
    }
    void closeDisplay() { planeShutdown(); dropSource(); unmapAll(); if (fd_ >= 0) close(fd_); fd_ = -1; found_ = false; }

    // ---- the hardware layer ---------------------------------------------------------------------------
    static std::string pluginDir()
    {
        Dl_info di;
        if (!dladdr((void*)&cm_live_new, &di) || !di.dli_fname) return std::string();
        std::string p = di.dli_fname;   // <folder>/VST/<slug>.so
        for (int k = 0; k < 2; ++k) { const size_t sl = p.rfind('/'); if (sl != std::string::npos) p.resize(sl); }
        return p;
    }

    // MPC's display handle (the one that may change planes) and a spare overlay plane on its CRTC that
    // takes ARGB, with a buffer of the canvas's size (turned like the screen). Everything found goes to
    // the log. False (nothing kept): the head goes into MPC's own buffers as before. A file
    // "gpu_face_layer.off" in the plugin folder keeps the layer off.
    bool planeSetup(const Surf& front)
    {
        const std::string dir = pluginDir();
        if (!dir.empty() && access((dir + "/gpu_face_layer.off").c_str(), F_OK) == 0) { logf("layer: off (gpu_face_layer.off)"); return false; }
        if (!drm_.loadPlanes()) { logf("layer: libdrm's plane functions not found"); return false; }
        std::vector<int> cards;
        if (DIR* d = opendir("/proc/self/fd"))
        {
            const int own = dirfd(d);
            while (dirent* e = readdir(d))
            {
                if (e->d_name[0] < '0' || e->d_name[0] > '9') continue;
                const int fd = std::atoi(e->d_name);
                if (fd == own || fd == fd_ || fd < 3) continue;
                char path[64], link[256];
                std::snprintf(path, sizeof path, "/proc/self/fd/%d", fd);
                const ssize_t n = readlink(path, link, sizeof link - 1);
                if (n <= 0) continue;
                link[n] = 0;
                if (std::strncmp(link, "/dev/dri/card", 13) == 0) cards.push_back(fd);
            }
            closedir(d);
        }
        if (cards.empty()) { logf("layer: MPC has no display handle open in this process"); return false; }
        for (int fd : cards)
        {
            drm_.setClientCap(fd, 2 /* DRM_CLIENT_CAP_UNIVERSAL_PLANES */, 1);
            PlaneRes* pr = drm_.getPlaneRes(fd);
            if (!pr) { logf("layer: fd %d: no plane list", fd); continue; }
            uint32_t best = 0; int bestRank = -1;
            for (uint32_t i = 0; i < pr->count_planes; ++i)
            {
                ModePlane* pl = drm_.getPlane(fd, pr->planes[i]);
                if (!pl) continue;
                int type = -1;   // 0 overlay, 1 primary, 2 cursor
                if (ObjProps* op = drm_.objProps(fd, pl->plane_id, 0xeeeeeeeeu /* DRM_MODE_OBJECT_PLANE */))
                {
                    for (uint32_t k = 0; k < op->count_props; ++k)
                        if (PropRes* pp = drm_.getProperty(fd, op->props[k]))
                        {
                            if (std::strcmp(pp->name, "type") == 0) type = (int)op->prop_values[k];
                            drm_.freeProperty(pp);
                        }
                    drm_.freeObjProps(op);
                }
                bool argb = false;
                for (uint32_t k = 0; k < pl->count_formats; ++k) argb |= pl->formats[k] == 0x34325241u;   // AR24
                logf("layer: fd %d plane %u: %s, crtcs 0x%x, in use by crtc %u fb %u, %u formats%s", fd, pl->plane_id,
                     type == 0 ? "overlay" : type == 1 ? "primary" : type == 2 ? "cursor" : "?", pl->possible_crtcs, pl->crtc_id,
                     pl->fb_id, pl->count_formats, argb ? ", ARGB" : "");
                // a free overlay plane on MPC's CRTC that blends (ARGB); never MPC's primary or the cursor
                if (type == 0 && argb && !pl->fb_id && (pl->possible_crtcs & (1u << crtcIndex_)))
                {
                    const int rank = 1;
                    if (rank > bestRank) { bestRank = rank; best = pl->plane_id; }
                }
                drm_.freePlane(pl);
            }
            drm_.freePlaneRes(pr);
            if (!best) { logf("layer: fd %d: no free overlay plane with ARGB on crtc %u", fd, crtc_); continue; }
            // only the display's master may set planes: switching off our own unused plane tells
            if (drm_.setPlane(fd, best, crtc_, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0) != 0)
            {
                logf("layer: fd %d: plane %u can't be set (%s): not MPC's master handle", fd, best, std::strerror(errno));
                continue;
            }
            // the buffer: the canvas, turned like the screen (portrait panel: canvas x runs up the rows)
            const uint32_t bw = (uint32_t)(front.turn ? ch_ : cw_), bh = (uint32_t)(front.turn ? cw_ : ch_);
            CreateDumb cd{}; cd.width = bw; cd.height = bh; cd.bpp = 32;
            if (ioctl(fd, LF_IOCTL_CREATE_DUMB, &cd) != 0) { logf("layer: CREATE_DUMB %ux%u: %s", bw, bh, std::strerror(errno)); return false; }
            const uint32_t handles[4] = {cd.handle, 0, 0, 0}, pitches[4] = {cd.pitch, 0, 0, 0}, offsets[4] = {0, 0, 0, 0};
            uint32_t fb = 0;
            if (drm_.addFB2(fd, bw, bh, 0x34325241u, handles, pitches, offsets, &fb, 0) != 0)
            {
                logf("layer: ADDFB2: %s", std::strerror(errno));
                DestroyDumb dd{cd.handle}; ioctl(fd, LF_IOCTL_DESTROY_DUMB, &dd);
                return false;
            }
            MapDumb md{cd.handle, 0, 0};
            void* map = MAP_FAILED;
            if (ioctl(fd, LF_IOCTL_MAP_DUMB, &md) == 0) map = mmap(nullptr, (size_t)cd.size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)md.offset);
            if (map == MAP_FAILED)
            {
                logf("layer: can't map the buffer: %s", std::strerror(errno));
                drm_.rmFB(fd, fb);
                DestroyDumb dd{cd.handle}; ioctl(fd, LF_IOCTL_DESTROY_DUMB, &dd);
                return false;
            }
            std::memset(map, 0, (size_t)cd.size);
            planeFd_ = fd; planeId_ = best; planeFb_ = fb; planeHandle_ = cd.handle; planeLen_ = (size_t)cd.size;
            planeS_ = Surf(); planeS_.base = (uint8_t*)map; planeS_.len = planeLen_; planeS_.pitch = cd.pitch;
            planeS_.turn = front.turn; planeS_.lw = cw_; planeS_.lh = ch_;
            planeLw_ = front.lw;
            planeSh_.assign((size_t)cw_ * ch_, 0);
            planeMask_.assign((size_t)cw_ * ch_, 0); planeMaskRow_.assign((size_t)ch_, 0); planeMaskDirty_ = Rect();
            planePending_ = Rect(); planeFull_ = true; planeW_ = 0; planeSerial_ = 0;
            logf("layer: plane %u on crtc %u through MPC's handle %d, buffer %ux%u pitch %u (fb %u)", best, crtc_, fd, bw, bh, cd.pitch, fb);
            return true;
        }
        return false;
    }

    // shows the layer over the canvas, cut at canvas x `w` (the Q-Link panel), or hides it (0)
    void planeSet(int w)
    {
        if (planeFd_ < 0 || w == planeW_) return;
        int r;
        if (w <= 0) r = drm_.setPlane(planeFd_, planeId_, crtc_, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
        else if (planeS_.turn)
            // canvas x < w is buffer rows cw-w .. cw-1, on screen rows lw-cx-w .. lw-cx-1
            r = drm_.setPlane(planeFd_, planeId_, crtc_, planeFb_, 0, cy_, planeLw_ - cx_ - w, (uint32_t)ch_, (uint32_t)w,
                              0, (uint32_t)(cw_ - w) << 16, (uint32_t)ch_ << 16, (uint32_t)w << 16);
        else
            r = drm_.setPlane(planeFd_, planeId_, crtc_, planeFb_, 0, cx_, cy_, (uint32_t)w, (uint32_t)ch_,
                              0, 0, (uint32_t)w << 16, (uint32_t)ch_ << 16);
        if (r != 0)
        {
            if (++planeFails_ <= 5) logf("layer: SETPLANE %d: %s", w, std::strerror(errno));
            return;
        }
        if (w == 0) ++planeHides_; else if (planeW_ == 0) ++planeShows_; else ++planeTrims_;
        planeW_ = w;
    }

    // Rows without their left marker (MPC's notice over them): see-through wherever MPC's picture has
    // something there. Read from MPC's own picture (landscape, in memory order) if found, else from
    // the shown screen buffer. Rows that have their marker again are cleared.
    void planeUpdateMask(const FbMap& front)
    {
        const Surf& s = haveSrc_ && srcAlive() ? src_.s : front.s;
        for (int y = 0; y < ch_; ++y)
        {
            const bool covered = !front.vis[(size_t)y];
            if (!covered && !planeMaskRow_[(size_t)y]) continue;
            uint8_t* mk = &planeMask_[(size_t)y * cw_];
            bool any = false, changed = false;
            for (int x = 0; x < cw_; ++x)
            {
                const uint8_t m = covered && !near(*s.at(cx_ + x, cy_ + y) & 0xFFFFFF, 0) ? 1 : 0;
                changed |= m != mk[x];
                mk[x] = m;
                any |= m != 0;
            }
            planeMaskRow_[(size_t)y] = any;
            if (changed) planeMaskDirty_ = planeMaskDirty_.unite(Rect{0, y, cw_, y + 1});
        }
    }

    // the head into the layer's buffer as premultiplied ARGB (alpha = the brightest channel: the same
    // look over the canvas's black as the picture itself, and see-through where it is dark), only the
    // pixels that changed, right after the display's vertical blank so the copy is done before the scan
    // reaches it (VADER 0.5.3)
    void planeBlit()
    {
        const double t0 = cpu();
        if (!planeNoVblank_ && planeW_ > 0)
        {
            VBlank v{};
            v.request.type = 1u /* _DRM_VBLANK_RELATIVE */ | (((uint32_t)crtcIndex_ << 1) & 0x3eu);
            v.request.sequence = 1;
            if (ioctl(fd_, LF_IOCTL_WAIT_VBLANK, &v) != 0) { planeNoVblank_ = true; logf("layer: WAIT_VBLANK: %s (copying without it)", std::strerror(errno)); }
        }
        const std::vector<uint32_t>& pic = this->pic();
        const Rect r = planeFull_ ? Rect{0, 0, cw_, ch_} : planePending_.unite(planeMaskDirty_).clip(cw_, ch_);
        for (int y = r.y0; y < r.y1; ++y)
        {
            const uint32_t* src = &pic[(size_t)y * cw_];
            uint32_t* sh = &planeSh_[(size_t)y * cw_];
            const uint8_t* mk = planeMaskRow_[(size_t)y] ? &planeMask_[(size_t)y * cw_] : nullptr;
            for (int x = r.x0; x < r.x1; ++x)
            {
                const uint32_t v = src[x] & 0xFFFFFF;
                const uint32_t a = std::max(std::max(v >> 16, (v >> 8) & 255u), v & 255u);
                const uint32_t want = (mk && mk[x]) ? 0u : (a << 24 | v);
                if (want == sh[x] && !planeFull_) continue;
                *planeS_.at(x, y) = want;
                sh[x] = want;
                ++pixels_;
            }
        }
        planeFull_ = false; planePending_ = Rect(); planeMaskDirty_ = Rect(); planeSerial_ = serial_; ++blits_;
        const double dt = cpu() - t0;
        blitCpu_ += dt; scrCopyCpu_ += dt;
    }

    void planeShutdown()
    {
        if (planeFd_ >= 0)
        {
            drm_.setPlane(planeFd_, planeId_, crtc_, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
            if (planeS_.base) munmap(planeS_.base, planeLen_);
            if (planeFb_) drm_.rmFB(planeFd_, planeFb_);
            if (planeHandle_) { DestroyDumb dd{planeHandle_}; ioctl(planeFd_, LF_IOCTL_DESTROY_DUMB, &dd); }
            logf("layer: plane %u off, buffer freed", planeId_);
        }
        planeFd_ = -1; planeId_ = planeFb_ = planeHandle_ = 0; planeS_ = Surf(); planeW_ = 0;
        planeOn_ = false; planeTried_ = false; planeFull_ = true;
    }
    // MPC's own mapping still there (it only goes when MPC closes its display)
    bool srcAlive() const
    {
        if (!src_.appMapped) return true;
        unsigned char v[1];
        const uintptr_t pg = (uintptr_t)sysconf(_SC_PAGESIZE);
        const uintptr_t a = (uintptr_t)src_.s.base & ~(pg - 1), e = ((uintptr_t)src_.s.base + src_.s.len - 1) & ~(pg - 1);
        return mincore((void*)a, pg, v) == 0 && mincore((void*)e, pg, v) == 0;
    }

    // Finds MPC's own picture of the screen: a buffer the size of the screen in which the canvas sits
    // the right way up (landscape) at the place the screen buffer shows it. First through the buffer
    // handles MPC keeps open for the accelerator (/proc/self/fd, "dmabuf"), mapped by us, so the
    // mapping is ours and stays valid whatever MPC does; else through MPC's own mapping of it
    // (/proc/self/maps, as mpc-vst-tuner's SOURCE mode does), checked before each use. On a landscape
    // panel (Gen 2) MPC paints straight into the screen buffers and there is none: the screen buffers
    // are used as before.
    bool findSource(const Surf& front)
    {
        const int lw = front.lw, lh = front.lh;
        const size_t want = (size_t)lw * lh * 4;
        const int cx = cx_, cy = cy_, cw = cw_, ch = ch_, ph = phase_;
        auto test = [&](uint8_t* base) {
            Surf s; s.base = base; s.len = want; s.pitch = (uint32_t)lw * 4; s.turn = 0; s.lw = lw; s.lh = lh;
            const bool ok = findCanvas(s, false) && cx_ == cx && cy_ == cy && cw_ == cw && ch_ == ch && phase_ == ph;
            cx_ = cx; cy_ = cy; cw_ = cw; ch_ = ch; phase_ = ph;
            return ok;
        };
        auto take = [&](uint8_t* base, bool app, const char* how) {
            src_ = FbMap(); src_.s.base = base; src_.s.len = want; src_.s.pitch = (uint32_t)lw * 4; src_.s.turn = 0;
            src_.s.lw = lw; src_.s.lh = lh; src_.guard = true; src_.appMapped = app; haveSrc_ = true; srcHow_ = how;
        };
        std::vector<int> bufs;
        std::string accel;
        if (DIR* d = opendir("/proc/self/fd"))
        {
            const int own = dirfd(d);
            while (dirent* e = readdir(d))
            {
                if (e->d_name[0] < '0' || e->d_name[0] > '9') continue;
                const int fd = std::atoi(e->d_name);
                if (fd == own) continue;
                char path[64], link[256];
                std::snprintf(path, sizeof path, "/proc/self/fd/%d", fd);
                const ssize_t n = readlink(path, link, sizeof link - 1);
                if (n <= 0) continue;
                link[n] = 0;
                if (std::strstr(link, "dmabuf")) bufs.push_back(fd);
                else if (std::strstr(link, "/dev/video") || std::strstr(link, "/dev/rga")) { accel += ' '; accel += link; }
            }
            closedir(d);
        }
        logf("source: %d buffer handles open; accelerator:%s", (int)bufs.size(), accel.empty() ? " none" : accel.c_str());
        for (int fd : bufs)
        {
            const off_t size = lseek(fd, 0, SEEK_END);
            if (size < (off_t)want) continue;
            void* p = mmap(nullptr, want, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
            if (p == MAP_FAILED) { logf("source: buffer handle %d (%lld bytes): can't map (%s)", fd, (long long)size, std::strerror(errno)); continue; }
            if (test((uint8_t*)p)) { take((uint8_t*)p, false, "buffer handle"); logf("source: MPC's picture found through buffer handle %d (%lld bytes)", fd, (long long)size); return true; }
            munmap(p, want);
        }
        if (FILE* f = std::fopen("/proc/self/maps", "r"))
        {
            char line[512];
            while (std::fgets(line, sizeof line, f))
            {
                unsigned long a = 0, e = 0; char perms[8] = {};
                if (!std::strstr(line, "/dev/dri/") || std::sscanf(line, "%lx-%lx %7s", &a, &e, perms) != 3) continue;
                if (perms[0] != 'r' || perms[1] != 'w' || perms[3] != 's' || e - a < want) continue;
                bool ours = false;
                for (int i = 0; i < nmaps_; ++i) ours |= (uintptr_t)maps_[i].s.base == a;
                if (ours) continue;
                if (test((uint8_t*)(uintptr_t)a))
                {
                    take((uint8_t*)(uintptr_t)a, true, "MPC's mapping");
                    logf("source: MPC's picture found in MPC's own mapping at %lx (%lu bytes)", a, e - a);
                    std::fclose(f);
                    return true;
                }
            }
            std::fclose(f);
        }
        logf("source: none (MPC paints into the screen buffers): writing the screen buffers");
        return false;
    }

    bool openDisplay()
    {
        if (!drm_.load()) { logf("display: libdrm functions not found"); return false; }
        for (int i = 0; i < 4; ++i)
        {
            char p[32]; std::snprintf(p, sizeof p, "/dev/dri/card%d", i);
            const int fd = open(p, O_RDWR | O_CLOEXEC);
            if (fd < 0) continue;
            ioctl(fd, LF_IOCTL_DROP_MASTER, 0);     // never master: MPC owns the display
            ModeRes* r = drm_.getResources(fd);
            if (r)
            {
                for (int k = 0; k < r->count_crtcs; ++k)
                {
                    ModeCrtc* c = drm_.getCrtc(fd, r->crtcs[k]);
                    if (c && c->buffer_id && c->mode_valid)
                    {
                        fd_ = fd; crtc_ = c->crtc_id; crtcIndex_ = k;
                        logf("display: %s crtc %u fb %u %ux%u", p, c->crtc_id, c->buffer_id, c->width, c->height);
                        drm_.freeCrtc(c); drm_.freeResources(r);
                        return true;
                    }
                    if (c) drm_.freeCrtc(c);
                }
                drm_.freeResources(r);
            }
            close(fd);
        }
        logf("display: none lit");
        return false;
    }

    FbMap* mapFb(uint32_t id)
    {
        for (int i = 0; i < nmaps_; ++i) if (maps_[i].fbId == id) return &maps_[i];
        ModeFB2* f = drm_.getFB2(fd_, id);
        if (!f) { logf("display: GETFB2 %u failed", id); return nullptr; }
        const uint32_t w = f->width, h = f->height, pitch = f->pitches[0], fmt = f->pixel_format, hd = f->handles[0];
        for (int i = 1; i < 4; ++i) if (f->handles[i] && f->handles[i] != hd) { GemClose g{f->handles[i], 0}; ioctl(fd_, LF_IOCTL_GEM_CLOSE, &g); }
        drm_.freeFB2(f);
        if (!hd) { logf("display: fb %u has no handle", id); return nullptr; }
        const bool ok = (fmt == 0x34325258u /*XR24*/ || fmt == 0x34325241u /*AR24*/) && pitch >= w * 4;
        MapDumb md{hd, 0, 0};
        void* p = MAP_FAILED;
        const size_t len = (size_t)pitch * h;
        if (ok && ioctl(fd_, LF_IOCTL_MAP_DUMB, &md) == 0) p = mmap(nullptr, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd_, (off_t)md.offset);
        GemClose g{hd, 0}; ioctl(fd_, LF_IOCTL_GEM_CLOSE, &g);
        if (!ok || p == MAP_FAILED) { logf("display: can't map fb %u (format %08x pitch %u)", id, fmt, pitch); return nullptr; }
        if (nmaps_ == 4) { munmap(maps_[0].s.base, maps_[0].s.len); for (int i = 0; i < 3; ++i) maps_[i] = std::move(maps_[i + 1]); nmaps_ = 3; }
        FbMap& m = maps_[nmaps_++];
        m = FbMap(); m.fbId = id; m.s.base = (uint8_t*)p; m.s.len = len; m.s.pitch = pitch;
        m.s.turn = h > w; m.s.lw = (int)(h > w ? h : w); m.s.lh = (int)(h > w ? w : h);
        logf("display: mapped fb %u %ux%u pitch %u%s", id, w, h, pitch, m.s.turn ? " (portrait: turned)" : "");
        return &m;
    }

    // the longest alternating a/b run (either start) in col[0..n): start, length, whether it starts on a
    static int markerRun(const uint32_t* col, int n, uint32_t a, uint32_t b, int& start, int& startsA)
    {
        int best = 0, len = 0, st = 0; bool expA = true, firstA = true;
        for (int y = 0; y < n; ++y)
        {
            const uint32_t p = col[y] & 0xFFFFFF;
            if (len && near(p, expA ? a : b)) { ++len; expA = !expA; }
            else if (near(p, a) && !near(p, b)) { len = 1; st = y; firstA = true; expA = false; }
            else if (near(p, b) && !near(p, a)) { len = 1; st = y; firstA = false; expA = true; }
            else len = 0;
            if (len > best) { best = len; start = st; startsA = firstA; }
        }
        return best;
    }

    // The canvas: where the skin is expected to put it (kBox), checked by its markers (two columns);
    // with full, if it is not there, the whole screen is searched (every column: the framebuffer is
    // slow to read, so the caller does that rarely).
    bool findCanvas(const Surf& s, bool full)
    {
        std::vector<uint32_t> col((size_t)s.lh);
        auto runAt = [&](int x, uint32_t a, uint32_t b, int& st, int& sa) {
            for (int y = 0; y < s.lh; ++y) col[(size_t)y] = *s.at(x, y);
            return markerRun(col.data(), s.lh, a, b, st, sa);
        };
        int lx = -1, ly = 0, ln = 0, lA = 1;
        auto tryPair = [&](int left, int right) {
            int st = 0, sa = 1, st2 = 0, sa2 = 1;
            const int n = runAt(left, kMarkLA, kMarkLB, st, sa);
            if (n < 64) return false;
            const int n2 = runAt(right, kMarkRA, kMarkRB, st2, sa2);
            if (n2 < 64 || std::abs(st2 - st) > 1)
            {
                // the right marker hidden (MPC's Q-Link panel over the right edge): the left one
                // alone will do where the skin puts the canvas, if it runs the canvas's full height
                if (left != kBoxX - 1 || n != kBoxH) return false;
                phase_ = sa; cx_ = left + 1; cw_ = right - left - 1; cy_ = st; ch_ = n;
                return true;
            }
            const int y0 = std::max(st, st2), y1 = std::min(st + n, st2 + n2);
            phase_ = ((y0 - st) & 1) ? !sa : sa;
            cx_ = left + 1; cw_ = right - left - 1; cy_ = y0; ch_ = y1 - y0;
            return true;
        };
        if (kBoxX - 1 >= 0 && kBoxX + kBoxW < s.lw && tryPair(kBoxX - 1, kBoxX + kBoxW)) return true;
        if (!full) return false;
        for (int x = 0; x < s.lw; ++x)
        {
            int st = 0, sa = 1;
            if (lx < 0 || x == lx + 1)
            {
                const int n = runAt(x, kMarkLA, kMarkLB, st, sa);
                if (n >= 64) { lx = x; ly = st; ln = n; lA = sa; continue; }
            }
            if (lx >= 0)
            {
                const int n = runAt(x, kMarkRA, kMarkRB, st, sa);
                if (n >= 64 && std::abs(st - ly) <= 1)
                {
                    const int y0 = std::max(st, ly), y1 = std::min(st + n, ly + ln);
                    phase_ = ((y0 - ly) & 1) ? !lA : lA;
                    cx_ = lx + 1; cw_ = x - lx - 1; cy_ = y0; ch_ = y1 - y0;
                    return true;
                }
            }
        }
        return false;
    }

    // which canvas rows this buffer shows (both markers there): another page, a popup or the Q-Link
    // window hide some or all
    int visible(FbMap& m, double t)
    {
        const Surf& s = m.s;
        m.vis.assign((size_t)ch_, 0);
        if (m.rclip.size() != (size_t)ch_) m.rclip.assign((size_t)ch_, 0);
        m.visAt = t;
        int cnt = 0;
        for (int i = 0; i < ch_; ++i)
        {
            const bool a = ((i & 1) == 0) == (phase_ != 0);
            // Both edges' markers. In source mode the left one is enough: the Q-Link panel slides in
            // over the right edge, and such a row is drawn only left of the panel (rclip, kQlinkX).
            const bool left = near(*s.at(cx_ - 1, cy_ + i) & 0xFFFFFF, a ? kMarkLA : kMarkLB);
            const bool right = near(*s.at(cx_ + cw_, cy_ + i) & 0xFFFFFF, a ? kMarkRA : kMarkRB);
            const bool v = left && (haveSrc_ || planeOn_ || right);
            const uint8_t clip = (haveSrc_ || planeOn_) && left && !right;
            if (m.rclip[(size_t)i] && !clip && v) m.reopened = true;
            m.rclip[(size_t)i] = clip;
            m.vis[(size_t)i] = v;
            cnt += v;
        }
        return cnt;
    }
    static bool anyVisible(const FbMap& m) { for (uint8_t v : m.vis) if (v) return true; return false; }

    // where a row's drawing ends: left of the Q-Link panel on a row it covers
    int rowEnd(const FbMap& m, int y, int x1) const
    {
        return (m.rclip.size() == (size_t)ch_ && m.rclip[(size_t)y]) ? std::min(x1, kQlinkX - cx_) : x1;
    }
    bool underPanel(const FbMap& m, int i) const { return witX_[i] >= rowEnd(m, witY_[i], cw_); }

    // Once per adopt, when the Q-Link panel first covers rows: which rows, and where MPC's drawing
    // on the middle one begins (scanning from the right, the last pixel that is neither black nor ours
    // before 24 that are), to check kQlinkX on the device
    void logPanel()
    {
        int y0 = -1, y1 = -1;
        for (int y = 0; y < ch_; ++y) if (src_.rclip[(size_t)y]) { if (y0 < 0) y0 = y; y1 = y; }
        if (y0 < 0 || !srcAlive()) return;
        panelLog_ = false;
        const int y = (y0 + y1) / 2;
        int edge = cw_, quiet = 0;
        for (int x = cw_ - 1; x >= 0 && quiet < 24; --x)
        {
            const uint32_t px = *src_.s.at(cx_ + x, cy_ + y) & 0xFFFFFF;
            const bool ours = src_.shadow.size() == (size_t)cw_ * ch_ && px == (src_.shadow[(size_t)y * cw_ + x] & 0xFFFFFF);
            if (!near(px, 0) && !ours) { edge = x; quiet = 0; } else ++quiet;
        }
        logf("q-link panel: over canvas rows %d-%d (screen y %d-%d); on row %d MPC's drawing begins near screen x %d; GPU Face stops at x %d there",
             y0, y1, cy_ + y0, cy_ + y1, cy_ + y, cx_ + edge, kQlinkX);
    }

    bool mpcAt(int x, int y) const { return haveSrc_ && mpcCount_ > 0 && mpcMask_.size() == (size_t)cw_ * ch_ && mpcMask_[(size_t)y * cw_ + x]; }

    // witnesses: one bit off what we drew, so a repaint by MPC shows
    void writeWitnesses(FbMap& m)
    {
        const std::vector<uint32_t>& pic = this->pic();
        for (int i = 0; i < nwit_; ++i)
        {
            const uint32_t v = (pic[(size_t)witY_[i] * cw_ + witX_[i]] ^ 1) & 0xFFFFFF;
            m.wit[i] = v;
            if (mpcAt(witX_[i], witY_[i]) || underPanel(m, i)) continue;
            if (m.vis[(size_t)witY_[i]]) { *m.s.at(cx_ + witX_[i], cy_ + witY_[i]) = v | 0xFF000000u; m.shadow[(size_t)witY_[i] * cw_ + witX_[i]] = v; }
        }
    }

    // The witnesses: in each cell of an 8 x 8 grid over the canvas, the brightest pixel of the head
    // outside every box the moving parts have changed so far (moving_, a little wider), so a witness
    // holds the same value in every frame. Picked again whenever the moving parts reach a witness.
    void pickWitnesses()
    {
        const Rect mv = moving_.empty() ? Rect() : Rect{moving_.x0 - 2, moving_.y0 - 2, moving_.x1 + 2, moving_.y1 + 2};
        auto inMoving = [&](int x, int y) { return !mv.empty() && x >= mv.x0 && x < mv.x1 && y >= mv.y0 && y < mv.y1; };
        nwit_ = 0;
        for (int gy = 0; gy < 8 && nwit_ < 32; ++gy)
            for (int gx = 0; gx < 8 && nwit_ < 32; ++gx)
            {
                const int x0 = gx * cw_ / 8, x1 = (gx + 1) * cw_ / 8, y0 = gy * ch_ / 8, y1 = (gy + 1) * ch_ / 8;
                uint32_t best = 0; int bx = -1, by = -1;
                for (int y = y0; y < y1; ++y)
                    for (int x = x0; x < x1; ++x)
                    {
                        if (inMoving(x, y)) continue;
                        const uint32_t g = (pic()[(size_t)y * cw_ + x] >> 8) & 255;
                        if (g > best) { best = g; bx = x; by = y; }
                    }
                if (best > 60) { witX_[nwit_] = bx; witY_[nwit_] = by; ++nwit_; }
            }
        witMask_.assign((size_t)cw_ * ch_, 0);
        for (int i = 0; i < nwit_; ++i) witMask_[(size_t)witY_[i] * cw_ + witX_[i]] = 1;
    }

    // After a flip in source mode: how many of the shown rows' witnesses differ from MPC's picture's,
    // and (the first few times after each adopt) what the screen, MPC's picture and the witness hold
    int witnessMisses(const FbMap& m, int& shown)
    {
        shown = 0;
        int bad = 0, first = -1;
        for (int i = 0; i < nwit_; ++i)
        {
            if (!m.vis[(size_t)witY_[i]] || mpcAt(witX_[i], witY_[i]) || underPanel(m, i)) continue;
            ++shown;
            if ((*m.s.at(cx_ + witX_[i], cy_ + witY_[i]) & 0xFFFFFF) != m.wit[i]) { ++bad; if (first < 0) first = i; }
        }
        if (bad && diagLeft_ > 0 && haveSrc_ && srcAlive())
        {
            --diagLeft_;
            const int i = first, wx = witX_[i], wy = witY_[i];
            const bool inBox = wx >= lastD_.x0 && wx < lastD_.x1 && wy >= lastD_.y0 && wy < lastD_.y1;
            logf("check: a flip with %d of %d witnesses off; first at %d,%d (%s the last frame's box): screen %06x, MPC's picture %06x, witness %06x, picture %06x",
                 bad, shown, wx, wy, inBox ? "in" : "outside", *m.s.at(cx_ + wx, cy_ + wy) & 0xFFFFFF,
                 *src_.s.at(cx_ + wx, cy_ + wy) & 0xFFFFFF, m.wit[i], pic()[(size_t)wy * cw_ + wx] & 0xFFFFFF);
        }
        return bad;
    }

    // still has our picture: every witness on a shown row is what we wrote
    bool intact(const FbMap& m)
    {
        if (!m.valid || m.vis.size() != (size_t)ch_) return false;
        for (int i = 0; i < nwit_; ++i)
        {
            if (!m.vis[(size_t)witY_[i]] || underPanel(m, i)) continue;
            const uint32_t px = *m.s.at(cx_ + witX_[i], cy_ + witY_[i]) & 0xFFFFFF;
            // under MPC's own drawing: in MPC's picture, the canvas's black there means MPC took it away
            if (mpcAt(witX_[i], witY_[i])) { if (m.guard && near(px, 0)) return false; continue; }
            if (px != m.wit[i]) return false;
        }
        return true;
    }

    // Our pixels into the buffer: after a repaint (full) everything the picture has, otherwise what
    // changed since this buffer last had it. Only rows whose markers are on screen, each checked just
    // before it is written; only pixels the picture has or had (the rest is MPC's).
    void blit(FbMap& m, bool full, bool force = false)
    {
        const double t0 = cpu();
        const size_t n = (size_t)cw_ * ch_;
        if (m.shadow.size() != n || !m.valid) full = true;
        if (full && m.guard) ++srcFulls_;
        // MPC's own picture keeps its shadow through a full write: what we wrote last is how our
        // pixels are told from MPC's (see below)
        if (m.shadow.size() != n || (full && !m.guard)) m.shadow.assign(n, 0);
        const std::vector<uint32_t>& pic = this->pic();
        const Rect r = full ? Rect{0, 0, cw_, ch_} : m.pending.clip(cw_, ch_);
        if (m.vis.size() != (size_t)ch_ || witMask_.size() != n) { m.valid = false; return; }
        if (mpcMask_.size() != n) { mpcMask_.assign(n, 0); mpcCount_ = 0; }
        // every row still shows its marker (one read of the marker column), then the writes
        for (int y = r.y0; y < r.y1; ++y)
        {
            if (!m.vis[(size_t)y]) continue;
            const bool a = ((y & 1) == 0) == (phase_ != 0);
            if (!near(*m.s.at(cx_ - 1, cy_ + y) & 0xFFFFFF, a ? kMarkLA : kMarkLB)) { m.valid = false; ++aborts_; return; }
        }
        // Canvas row by row. Measured on the One+ (tools/live_face/blit_bench.cpp, a full head of
        // 112k pixels): 2.2 ms this way, 5.8 ms column by column (the screen's memory order on its
        // turned panel), 3.1 ms in 16 x 16 tiles: the screen's memory behaves as cached, so reading
        // the picture in order matters more than writing the screen in order.
        for (int y = r.y0; y < r.y1; ++y)
        {
            if (!m.vis[(size_t)y]) continue;
            const uint32_t* src = &pic[(size_t)y * cw_];
            uint32_t* sh = &m.shadow[(size_t)y * cw_];
            const uint8_t* wm = &witMask_[(size_t)y * cw_];
            uint8_t* mk = &mpcMask_[(size_t)y * cw_];
            const bool skipMpc = haveSrc_ && mpcCount_ > 0;
            if (m.guard)
            {
                // MPC's own picture: a pixel is ours if it still holds what we wrote last, the
                // canvas's if it is black; anything else MPC drew there (a readout, the credits, a
                // popup) and is left alone. After MPC painted over the canvas (full) every pixel is
                // looked at, since MPC may have painted only part of it.
                const int xe = rowEnd(m, y, r.x1);
                for (int x = r.x0; x < xe; ++x)
                {
                    if (wm[x] || (!full && src[x] == sh[x])) continue;
                    uint32_t* px = m.s.at(cx_ + x, cy_ + y);
                    // a pixel we drew last is ours (reading MPC's picture is slow, so only the
                    // pixels we have not drawn are looked at, and all of them after MPC painted)
                    if (!full && sh[x] != 0) { *px = src[x] | 0xFF000000u; sh[x] = src[x]; ++pixels_; continue; }
                    const uint32_t cur = *px & 0xFFFFFF, want = src[x] & 0xFFFFFF;
                    if (cur == want) { sh[x] = src[x]; if (mk[x]) { mk[x] = 0; --mpcCount_; } continue; }
                    const bool black = near(cur, 0);
                    if (cur != (sh[x] & 0xFFFFFF) && !black)
                    {
                        // MPC's own drawing: remembered (and read again next time: shadow 0)
                        sh[x] = 0;
                        if (!mk[x]) { mk[x] = 1; ++mpcCount_; }
                        ++guarded_;
                        continue;
                    }
                    if (mk[x]) { mk[x] = 0; --mpcCount_; }
                    if (want == 0 && black) { sh[x] = 0; continue; }
                    *px = src[x] | 0xFF000000u;
                    sh[x] = src[x];
                    ++pixels_;
                }
                continue;
            }
            const int xe = rowEnd(m, y, r.x1);
            for (int x = r.x0; x < xe; ++x)
            {
                // force: the buffer may hold an older frame than the shadow says (a flip brought
                // MPC's picture as the accelerator copied it): write what the picture has or had.
                // Witnesses are left to the witness step below: written here first, they would
                // hold the picture's own value for the length of the copy, and MPC's accelerator
                // could copy them like that.
                if (wm[x] || (force ? (src[x] | sh[x]) == 0 : src[x] == sh[x]) || (skipMpc && mk[x])) continue;
                *m.s.at(cx_ + x, cy_ + y) = src[x] | 0xFF000000u;
                sh[x] = src[x];
                ++pixels_;
            }
        }
        writeWitnesses(m);
        m.valid = true; m.serial = serial_; m.pending = Rect(); ++blits_;
        const double dt = cpu() - t0;
        blitCpu_ += dt;
        (m.guard ? srcCopyCpu_ : scrCopyCpu_) += dt;
    }

    // the static picture and its witnesses (pickWitnesses)
    bool adopt()
    {
        if (cw_ != kBoxW || ch_ != kBoxH) { logf("canvas: %dx%d, expected %dx%d: not drawing", cw_, ch_, kBoxW, kBoxH); return false; }
        for (int i = 0; i < nmaps_; ++i) { maps_[i].valid = false; maps_[i].shadow.clear(); maps_[i].vis.clear(); maps_[i].visAt = -1; }
        dropSource(); srcTried_ = false;
        mpcMask_.assign((size_t)cw_ * ch_, 0); mpcCount_ = 0;
        panelLog_ = true;
        pickWitnesses();
        diagLeft_ = 6;
        found_ = true; ++serial_;
        logf("canvas: at %d,%d size %dx%d (marker phase %d), %d witnesses", cx_, cy_, cw_, ch_, phase_, nwit_);
        return true;
    }

    void drawFrame(bool force)
    {
        const double t0 = cpu();
        const int n = cm_live_build(live_, force ? 1 : 0);
        const double t1 = cpu();
        if (n > 0)
        {
            Rect d;
            if (useGpu_)
            {
                gpu_.frame(cm_live_cmds(live_), n, cm_live_points(live_));
                segCpu_ += gpu_.tBuild * 1e-3; submitCpu_ += gpu_.tSubmit * 1e-3; readCpu_ += gpu_.tRead * 1e-3;
                d = gpu_.dirty;
            }
            else { ras_.frame(cm_live_cmds(live_), n, cm_live_points(live_)); d = ras_.dirty; }
            for (int i = 0; i < nmaps_; ++i) maps_[i].pending = maps_[i].pending.unite(d);
            if (haveSrc_) src_.pending = src_.pending.unite(d);
            planePending_ = planePending_.unite(d);
            prevD_ = lastD_; lastD_ = d;
            ++serial_; ++frames_;
            if (!force && !d.empty())
            {
                const Rect grown = moving_.unite(d);
                if (grown.x0 != moving_.x0 || grown.y0 != moving_.y0 || grown.x1 != moving_.x1 || grown.y1 != moving_.y1)
                {
                    moving_ = grown;
                    bool hit = false;
                    for (int i = 0; i < nwit_ && !hit; ++i)
                        hit = witX_[i] >= moving_.x0 - 2 && witX_[i] < moving_.x1 + 2 && witY_[i] >= moving_.y0 - 2 && witY_[i] < moving_.y1 + 2;
                    if (hit && found_)
                    {
                        // the old witnesses stay one bit off until the copy reaches them; the new
                        // ones go into every buffer that has the head
                        pickWitnesses();
                        for (int i = 0; i < nmaps_; ++i) if (maps_[i].valid && maps_[i].vis.size() == (size_t)ch_) writeWitnesses(maps_[i]);
                        if (haveSrc_ && src_.valid && src_.vis.size() == (size_t)ch_ && srcAlive()) writeWitnesses(src_);
                        logf("witnesses: moved off the moving parts (box %d,%d-%d,%d), %d now", moving_.x0, moving_.y0, moving_.x1, moving_.y1, nwit_);
                    }
                }
            }
        }
        buildCpu_ += t1 - t0;
        drawCpu_ += cpu() - t1;
    }

    void run()
    {
        pthread_setname_np(pthread_self(), "live-face");
        // nice 0 for the start (the GPU set-up and the static picture); see realtime() for the rest
        realtime(false);
        logf("thread: up");
        live_ = cm_live_new(snap_, kScale, kViewX0, kViewY1, (double)kBoxW, kMirror ? 1 : 0);
        if (!live_) { logf("thread: no drawer"); return; }
        {
            // the GPU if Mesa drives one (a software renderer only with CHIMERA_LIVE_SOFTWARE_GL set, for tests)
            std::string why;
            useGpu_ = gpu_.init(kBoxW, kBoxH, std::getenv("CHIMERA_LIVE_SOFTWARE_GL") != nullptr, why);
            if (useGpu_) logf("gpu: %s", gpu_.renderer.c_str());
            else { gpu_.shutdown(); logf("gpu: not used (%s): drawing on the CPU", why.c_str()); ras_.init(kBoxW, kBoxH); }
        }
        {
            const double t0 = cpu();
            const int n = cm_live_build_static(live_);
            if (n > 0)
            {
                if (useGpu_) gpu_.buildStatic(cm_live_cmds(live_), n, cm_live_points(live_));
                else ras_.buildStatic(cm_live_cmds(live_), n, cm_live_points(live_));
            }
            drawFrame(true);
            logf("thread: static picture %d lines, %.1f ms", n, (cpu() - t0) * 1e3);
        }
        double nextFrame = 0, lastScan = -1, lastFull = -1e9, statAt = now(), statCpu = cpu();
        int unseen = 0;
        while (!quit_.load())
        {
            // 1 ms while the canvas is on screen (MPC paints its next screen into the hidden buffer
            // and flips to it some milliseconds later: the head has to be back in that buffer before
            // the flip); 50 ms while it is not (another page, another instance drawing), so looking
            // for it costs next to nothing
            // with MPC's picture (source mode) nothing races MPC: normal priority, 4 ms
            realtime(found_ && !haveSrc_ && !planeOn_ && owner().load() == this);
            usleep(found_ ? (haveSrc_ || planeOn_ ? 4000 : 1000) : 50000);
            const double t = now();
            if (owner().load() != this) { planeSet(0); if (found_) { found_ = false; } continue; }
            if (fd_ < 0) { if (t - lastScan < 2.0) continue; lastScan = t; if (!openDisplay()) continue; }
            const double tc = now();
            ModeCrtc* c = drm_.getCrtc(fd_, crtc_);   // waits while MPC's commit is in the kernel
            crtcMax_ = std::max(crtcMax_, now() - tc);
            if (!c || !c->buffer_id) { if (c) drm_.freeCrtc(c); logf("display: went away"); closeDisplay(); continue; }
            const uint32_t fb = c->buffer_id;
            drm_.freeCrtc(c);
            const bool flipped = fb != lastFb_;
            if (flipped) { ++flips_; lastFb_ = fb; }
            FbMap* m = mapFb(fb);
            if (!m) continue;
            if (!found_)
            {
                if (t - lastScan < 0.5) continue;
                lastScan = t;
                realtime(false);
                // where the skin puts it, every half second; the whole screen at most every 30 s
                const bool full = t - lastFull >= 30.0;
                if (full) lastFull = t;
                if (findCanvas(m->s, full) && !adopt()) { closeDisplay(); return; }
                continue;
            }
            const bool due = t >= nextFrame;
            if (!planeTried_) { planeTried_ = true; planeOn_ = planeSetup(m->s); }
            if (planeOn_)
            {
                // Layer mode. Shown while every canvas row has its left marker on the screen (the
                // page is up and nothing covers its left edge), cut at the Q-Link panel's edge while
                // that covers the right edge of most rows, hidden otherwise.
                if (!srcTried_) { srcTried_ = true; findSource(m->s); }   // read only, for planeUpdateMask
                const bool look = flipped || t - m->visAt >= 0.1 || m->vis.size() != (size_t)ch_;
                if (look) visible(*m, t);
                int rows = 0, clipped = 0;
                for (int y = 0; y < ch_; ++y) { rows += m->vis[(size_t)y]; clipped += m->rclip[(size_t)y]; }
                // up while most rows show their marker (a notice over the lower rows leaves it up,
                // see-through under the notice); another page or a popup over the canvas hides it
                const bool show = rows >= ch_ / 2;
                if (show && look) planeUpdateMask(*m);
                if (show && !planeMaskDirty_.empty() && planeSerial_ == serial_) planeBlit();
                const int want = !show ? 0 : clipped > ch_ / 2 ? std::max(0, std::min(cw_, kQlinkX - cx_)) : cw_;
                if (show)
                {
                    if (due) { nextFrame = t + 1.0 / kFps; drawFrame(false); }
                    if (planeFull_ || planeSerial_ != serial_) planeBlit();
                }
                planeSet(want);
            }
            else
            {
            // the shown buffer's rows: after a flip, and ten times a second
            if (flipped || t - m->visAt >= 0.1)
            {
                if (visible(*m, t) == 0)
                {
                    if (++unseen > 50) { found_ = false; unseen = 0; logf("canvas: gone, looking again"); }
                    continue;
                }
                unseen = 0;
            }
            else if (!anyVisible(*m)) continue;
            if (!srcTried_) { srcTried_ = true; findSource(m->s); }
            if (haveSrc_ && !srcAlive()) { logf("source: MPC's mapping went away: writing the screen buffers"); dropSource(); }
            if (haveSrc_)
            {
                // Source mode. 1. MPC's picture: when MPC has painted over the canvas there (a
                // readout or popup on it, a page change), the head goes back in.
                if (t - src_.visAt >= 0.1) { visible(src_, t); if (panelLog_) logPanel(); }
                if (m->reopened) { m->reopened = false; m->valid = false; }
                if (src_.reopened && anyVisible(src_))
                {
                    // the Q-Link panel went away: the head goes back where it was
                    src_.reopened = false;
                    blit(src_, true);
                    m->valid = false;
                }
                else if (anyVisible(src_) && !intact(src_))
                {
                    if (src_.valid) ++srcRepaints_;
                    src_.valid = false;
                    blit(src_, true);
                    m->valid = false;   // the screen too, at once (all but MPC's own pixels)
                }
                // 2. A flip brought MPC's picture as the accelerator copied it: the head is there,
                //    at most a frame or two old. The moving parts of the last two frames are written
                //    again (all of the head if MPC had just painted over it in its picture).
                if (flipped)
                {
                    // MPC's picture was written in full since the last flip (MPC had painted over the
                    // head: a page change, a popup): the accelerator may have copied it half done,
                    // so the screen gets all of the head again
                    const bool redrawn = srcFulls_ != srcFullsAtFlip_;
                    srcFullsAtFlip_ = srcFulls_;
                    if (redrawn) m->valid = false;
                    else if (src_.valid && src_.shadow.size() == (size_t)cw_ * ch_)
                    {
                        m->shadow = src_.shadow;
                        std::memcpy(m->wit, src_.wit, sizeof m->wit);
                        m->valid = true;
                        m->serial = src_.serial;
                    }
                    // the accelerator's copy is at most a frame old: the last frame's box again
                    m->pending = lastD_;
                    // A flip without the head (MPC painted over it in its picture just before) breaks
                    // most witnesses; a few off are rewritten by the copy's witness step
                    int shown = 0;
                    const int bad = m->valid ? witnessMisses(*m, shown) : 0;
                    if (!m->valid || bad >= std::max(3, shown / 4)) { ++late_; if (m->valid) ++repaints_; m->valid = false; blit(*m, true); }
                    else { ++ready_; if (bad) ++partial_; blit(*m, false, true); }
                }
                else if (!intact(*m)) { if (m->valid) ++repaints_; m->valid = false; blit(*m, true); }
                // 3. the next frame of the moving parts: into MPC's picture and onto the screen
                if (due) { nextFrame = t + 1.0 / kFps; drawFrame(false); }
                if (src_.serial != serial_ && anyVisible(src_)) blit(src_, false);
                if (m->serial != serial_) blit(*m, false);
            }
            else
            {
            // 1. the shown buffer: a flip that brought a screen without the head is fixed at once
            //    (it shows for a moment: what step 2 is there to prevent)
            if (!intact(*m))
            {
                if (flipped) ++late_;
                if (m->valid) ++repaints_;
                m->valid = false;
                blit(*m, true);
            }
            else if (flipped) ++ready_;
            // 2. the hidden buffers: MPC paints its next screen there, canvas and all, then flips to
            //    it. As soon as the canvas there has been painted over (its witnesses changed), the
            //    head goes back in, so the flip shows it already there.
            for (int i = 0; i < nmaps_; ++i)
            {
                FbMap& o = maps_[i];
                if (o.fbId == fb) continue;
                if (t - o.visAt >= 0.1 && visible(o, t) == 0) continue;
                if (!anyVisible(o) || intact(o)) continue;
                if (o.valid) ++repaints_;
                o.valid = false;
                ++ahead_;
                blit(o, true);
            }
            // 3. the next frame of the moving parts, into the shown buffer
            if (due) { nextFrame = t + 1.0 / kFps; realtime(false); drawFrame(false); }
            if (m->serial != serial_) blit(*m, false);
            }
            }
            if (t - statAt >= 5.0)
            {
                realtime(false);
                const double s = t - statAt;
                logf("stats: %.1f fps, build %.2f ms, draw %.2f ms, copy %.2f ms (%d px), %.1f flips/s (%.1f with the head ready, %.1f fixed after), %.1f put back ahead/s, %.1f repaints/s, %d aborted, cpu %.1f %% (thread %.1f %%)",
                     frames_ / s, frames_ ? buildCpu_ / frames_ * 1e3 : 0.0, frames_ ? drawCpu_ / frames_ * 1e3 : 0.0,
                     blits_ ? blitCpu_ / blits_ * 1e3 : 0.0, blits_ ? pixels_ / blits_ : 0, flips_ / s, ready_ / s, late_ / s, ahead_ / s,
                     repaints_ / s, aborts_, (buildCpu_ + drawCpu_ + blitCpu_) / s * 100.0, (cpu() - statCpu) / s * 100.0);
                if (planeOn_)
                    logf("  layer: plane %u %s, shown %d times, hidden %d, cut at the Q-Link panel %d, copying %.1f ms/s, longest wait for the display %.1f ms",
                         planeId_, planeW_ ? "on" : "off", planeShows_, planeHides_, planeTrims_, scrCopyCpu_ / s * 1e3, crtcMax_ * 1e3);
                else if (haveSrc_)
                    logf("  source (%s): MPC painted over the head %.1f times/s, %.1f flips/s with a few witnesses off, %d px of MPC's left alone, copying %.1f ms/s into MPC's picture + %.1f ms/s onto the screen, longest wait for the display %.1f ms",
                         srcHow_.c_str(), srcRepaints_ / s, partial_ / s, guarded_, srcCopyCpu_ / s * 1e3, scrCopyCpu_ / s * 1e3, crtcMax_ * 1e3);
                else
                    logf("  screen buffers only, longest wait for the display %.1f ms", crtcMax_ * 1e3);
                if (useGpu_ && frames_)
                    logf("  gpu: segments %.2f ms, submit %.2f ms, read back %.2f ms a frame (%d segments)",
                         segCpu_ / frames_ * 1e3, submitCpu_ / frames_ * 1e3, readCpu_ / frames_ * 1e3, gpu_.segs);
                frames_ = blits_ = repaints_ = flips_ = aborts_ = pixels_ = ready_ = late_ = ahead_ = srcRepaints_ = guarded_ = partial_ = 0;
                crtcMax_ = srcCopyCpu_ = scrCopyCpu_ = 0;
                planeShows_ = planeHides_ = planeTrims_ = 0;
                drawCpu_ = blitCpu_ = buildCpu_ = segCpu_ = submitCpu_ = readCpu_ = 0;
                statAt = t; statCpu = cpu();
            }
        }
        realtime(false);
        closeDisplay();
        gpu_.shutdown();
        cm_live_free(live_);
        live_ = nullptr;
        logf("thread: down");
    }
};
#else
class Screen
{
public:
    void start(const LiveSnapHandle*) {}
    void pause() {}
    void stop() {}
    bool on() const { return false; }
};
#endif

#endif // LF_RASTER_ONLY

} // namespace lf
