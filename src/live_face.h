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
//     its marker columns. Then it puts the head on a spare hardware overlay plane over the canvas
//     (planeSetup), through MPC's own display handle, as sunskiefer's VADER and reMixXXL do on the
//     Force (same chip); written from scratch. MPC's repaints, the accelerator's copies and its flips
//     never touch it, and MPC's buffers are only read (the markers; on a portrait panel also MPC's
//     own picture, found as mpc-vst-tuner's SOURCE mode finds it). Shown while most canvas rows
//     have their left marker on screen, cut at the Q-Link panel's edge, see-through where MPC draws
//     over the rest (a notice such as "Overdubbing to arrangement"), hidden on other pages and
//     under popups.
//   * When there is no layer to use, or the display won't show it (or "gpu_face_layer.off" is in
//     the plugin folder), GPU Face gives up (giveUp): the plugin turns its switch off and the skin's
//     film strips come back, just as if it had been switched off.
//   * Only the instance that switched GPU Face on last draws.
// Nothing here runs on the audio thread: process() only calls cm_live_publish (atomic stores).
// A build with CHIMERA_LIVE_FACE_LOG defined writes what it finds, and statistics every 5 s while
// it draws, to "<plugin folder>/live_face.log". Release builds write nothing.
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
constexpr int kTopY = 110 + kBoxY;   // on the screen: MPC shows the skin's page under its own 110 px
// MPC's Q-Link panel slides in from the right edge of the screen, its left edge near x 1025
// (mpc-vst-tuner's layout notes). On a canvas row whose right marker it covers, GPU Face draws only
// left of kQlinkX, so the panel stays exactly as MPC draws it.
constexpr int kQlinkX = 1020;
// The CPU drawing's view: the whole head fitted in the box, as the film strips and the GPU drawing
// (make_skin.py head_view, engine/src/live_rich.rs rich_view)
namespace view {
constexpr double kX0 = -9.4, kX1 = 10.25, kY0 = -4.55, kY1 = 23.5, kPadX = 12.0, kPadT = 10.0, kPadB = 8.0;
constexpr double fitW = (kBoxW - 2 * kPadX) / (kX1 - kX0), fitH = (kBoxH - kPadT - kPadB) / (kY1 - kY0);
constexpr double scale = (fitW < fitH ? fitW : fitH) > 1.0 ? (fitW < fitH ? fitW : fitH) : 1.0;
constexpr double spare = kBoxW - 2 * kPadX - (kX1 - kX0) * scale;
constexpr double spareL = (spare / 2 < (spare - 220 > 0 ? spare - 220 : 0)) ? spare / 2 : (spare - 220 > 0 ? spare - 220 : 0);
constexpr double ox = kPadX + spareL - kX0 * scale;
constexpr double oy = kPadT + ((kBoxH - kPadT - kPadB - (kY1 - kY0) * scale) / 2 > 0 ? (kBoxH - kPadT - kPadB - (kY1 - kY0) * scale) / 2 : 0) + kY1 * scale;
}
constexpr double kScale = view::scale, kViewX0 = -view::ox / view::scale, kViewY1 = view::oy / view::scale;
constexpr bool kMirror = true;
// frames a second at most (the skin's face moves 20 times a second too); a held posture is not redrawn
constexpr double kFps = 20.0;
// the canvas's marker columns (make_skin.py LIVE_MARK_*), alternating row by row from its top
constexpr uint32_t kMarkLA = 0x000010, kMarkLB = 0x100000, kMarkRA = 0x001000, kMarkRB = 0x0B0B0B;   // near black: they do not show

// engine/src/live.rs Cmd (repr(C))
enum { kLine = 0, kHot = 1, kFill = 2, kClipped = 3, kText = 4 };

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
    long area() const { return empty() ? 0 : (long)(x1 - x0) * (y1 - y0); }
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
            if (d.kind == kFill || d.kind == kText) continue;   // text: GPU drawing only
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
            if (d.kind == kFill || d.kind == kText) continue;   // text: GPU drawing only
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
#if defined(CHIMERA_LIVE_FACE_LOG)
constexpr bool kLog = true;
#else
constexpr bool kLog = false;
#endif
inline void logf(const char* fmt, ...)
{
#if LF_LINUX && defined(CHIMERA_LIVE_FACE_LOG)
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
    std::vector<uint8_t> vis;       // canvas rows whose markers this buffer has (see visible())
    std::vector<uint8_t> rclip;     // rows whose right marker is covered (the Q-Link panel)
    double visAt = -1;              // when vis was last read
    bool appMapped = false;         // the mapping is MPC's own (checked with mincore before each use)
};

inline bool near(uint32_t px, uint32_t want)
{
    for (int s = 0; s < 24; s += 8) { const int d = (int)(px >> s & 255) - (int)(want >> s & 255); if (d < -6 || d > 6) return false; }
    return true;
}

// the instance allowed to draw (the last one whose GPU Face went on)
inline std::atomic<const void*>& owner() { static std::atomic<const void*> o{nullptr}; return o; }
// Each instance whose GPU Face is on has a tag, 1 to 7, which the skin shows as one pixel on that
// instance's own canvas (make_skin.py live_tag, the plugin's "Screen Tag"). The canvas is the same on
// every instance's page, so the tag says whose page is up: that instance draws, and the one drawing
// hands over to it.
constexpr int kTags = 8;
inline std::atomic<const void*>* tags() { static std::atomic<const void*> t[kTags]; return t; }

// The drawing thread starts the first time GPU Face goes on and then stays (with its GPU context)
// until the plugin closes: going off only pauses it, so switching GPU Face on and off costs
// nothing after the first time.
class Screen
{
public:
    void start(const LiveSnapHandle* snap)
    {
        std::lock_guard<std::mutex> lock(mu_);
        logf("switch: on (thread %s)", running_.load() ? "there" : "new");
        paused_.store(false);
        failed_.store(false);
        // a tag for this instance's page; with every tag taken, GPU Face can't draw for it
        if (tag_.load() == 0 && !claimTag()) { failed_.store(true); logf("GPU Face: %d instances draw already", kTags - 1); return; }
        owner().store(this);
        if (running_.load() && done_.load())
        {
            // the thread gave up before it could draw at all (see run): a fresh one tries again
            if (th_.joinable()) th_.join();
            running_.store(false);
        }
        if (running_.load()) return;
        snap_ = snap;
        quit_.store(false);
        done_.store(false);
        running_.store(true);
        try { th_ = std::thread([this] { run(); done_.store(true); }); }
        catch (...) { running_.store(false); }
    }
    // GPU Face off: stops drawing (the thread waits, 20 checks a second)
    void pause()
    {
        std::lock_guard<std::mutex> lock(mu_);
        const void* me = this;
        logf("switch: off%s", failed_.load() ? " (gave up)" : "");
        owner().compare_exchange_strong(me, nullptr);
        paused_.store(true);
        failed_.store(false);   // handled (the switch went off): switching on again tries once more
        releaseTag();
    }
    // the plugin closing: ends the thread
    void stop()
    {
        std::lock_guard<std::mutex> lock(mu_);
        releaseTag();
        const void* me = this;
        owner().compare_exchange_strong(me, nullptr);
        if (!running_.load()) return;
        quit_.store(true);
        if (th_.joinable()) th_.join();
        running_.store(false);
        // handed to us by another instance while we closed: nobody's now (an instance that is on takes over)
        me = this;
        owner().compare_exchange_strong(me, nullptr);
    }
    bool on() const { return running_.load() && !paused_.load(); }
    // no instance draws now (the one that did was switched off or removed): an instance whose
    // switch is on takes over (start)
    static bool unowned() { return owner().load() == nullptr; }
    // GPU Face can't show the head on this MPC (see giveUp): the plugin turns its switch off
    bool failed() const { return failed_.load(); }
    // this instance's tag (see tags()): the plugin's Screen Tag, so its page shows it; 0 while off
    int tag() const { return tag_.load(); }
    ~Screen() { stop(); }

private:
    std::atomic<int> tag_{0};
    bool claimTag()
    {
        for (int k = 1; k < kTags; ++k)
        {
            const void* none = nullptr;
            if (tags()[k].compare_exchange_strong(none, this)) { tag_.store(k); return true; }
        }
        return false;
    }
    void releaseTag()
    {
        const int k = tag_.exchange(0);
        const void* me = this;
        if (k > 0) tags()[k].compare_exchange_strong(me, nullptr);
    }

    std::mutex mu_;
    std::thread th_;
    std::atomic<bool> running_{false}, quit_{false}, paused_{false}, failed_{false}, done_{false};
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
    // what the layer has still to get, in kPlaneTile x kPlaneTile tiles of the canvas
    static constexpr int kPlaneTile = 8;
    std::vector<uint8_t> planeTiles_;
    int ptw_ = 0, pth_ = 0;
    void planeMark(const Rect& r0)
    {
        const Rect r = r0.clip(cw_, ch_);
        if (r.empty() || planeTiles_.empty()) return;
        for (int ty = r.y0 / kPlaneTile; ty <= (r.y1 - 1) / kPlaneTile; ++ty)
            std::memset(&planeTiles_[(size_t)ty * ptw_ + r.x0 / kPlaneTile], 1, (size_t)((r.x1 - 1) / kPlaneTile - r.x0 / kPlaneTile + 1));
    }
    uint64_t planeSerial_ = 0;
    int planeShows_ = 0, planeHides_ = 0, planeTrims_ = 0, planeFails_ = 0;
    int planeShowFails_ = 0;        // showings the display refused in a row (3: GPU Face gives up)
    int openFails_ = 0, mapFails_ = 0;   // the display not opened / its buffer not read, in a row
    bool showing_ = false;          // the canvas was on screen at the last look (4 ms looks; else 50 ms)
    // Sharing the layer with another plugin that draws on one the same way (French 36): the hardware
    // says whose picture the plane shows, not planeW_. A plane taken by another plugin is waited for
    // (kBusyTries x 0.25 s) before a later free plane is taken, or GPU Face gives up; a picture of ours another plugin replaced is shown
    // again, at most kRetakes times in kRetakeWindow s (then something keeps the plane: give up)
    static constexpr int kBusyTries = 8, kRetakes = 3;
    static constexpr double kRetakeWindow = 5.0;
    bool planeBusy_ = false;
    int planeBusyTries_ = 0, planeRetakes_ = 0;
    double planeRetryAt_ = 0, planeCheckAt_ = 0, planeRetakeFrom_ = 0;
    bool found_ = false;
    int cx_ = 0, cy_ = 0, cw_ = 0, ch_ = 0, phase_ = 0;
    uint64_t serial_ = 0;
    Raster ras_;
    GpuRaster gpu_;
    bool useGpu_ = false;
    const std::vector<uint32_t>& pic() const { return useGpu_ ? gpu_.pic : ras_.pic; }
    ChimeraLive* live_ = nullptr;
    // statistics
    int frames_ = 0, blits_ = 0, flips_ = 0, pixels_ = 0;
    double crtcMax_ = 0;
    double scrCopyCpu_ = 0;
    double blitCpu_ = 0, drawCpu_ = 0, buildCpu_ = 0, segCpu_ = 0, submitCpu_ = 0, readCpu_ = 0;
    long readPx_ = 0;   // px the GPU frames read back since the last stats

    static double now() { timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (double)t.tv_sec + t.tv_nsec * 1e-9; }
    static double cpu() { timespec t; clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t); return (double)t.tv_sec + t.tv_nsec * 1e-9; }

    void unmapAll() { for (int i = 0; i < nmaps_; ++i) munmap(maps_[i].s.base, maps_[i].s.len); nmaps_ = 0; }
    void dropSource()
    {
        if (haveSrc_ && !src_.appMapped && src_.s.base) munmap(src_.s.base, src_.s.len);
        src_ = FbMap(); haveSrc_ = false;
    }
    void closeDisplay()
    {
        planeShutdown(); dropSource(); unmapAll();
        if (fd_ >= 0) close(fd_);
        fd_ = -1; found_ = false;
        planeTried_ = planeOn_ = srcTried_ = false;   // all found again with the display
        planeShowFails_ = 0;
        planeBusy_ = false; planeBusyTries_ = 0; planeRetryAt_ = 0; planeRetakes_ = 0;
    }
    // GPU Face can't show the head here (no hardware layer, or the display won't show it): the
    // display is let go and the plugin turns GPU Face off, so the film strips come back just as if
    // the switch had been turned off. Switching it on again tries once more.
    void giveUp(const char* why)
    {
        logf("GPU Face: %s: back to the film strips", why);
        openFails_ = mapFails_ = 0;
        closeDisplay();
        failed_.store(true);
    }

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
            // The first overlay that would do, in the kernel's order, if it is free: every plugin that
            // chooses this way meets on the same plane, so the hardware's word on whose picture it
            // shows settles every hand-over. If that one shows a picture (maybe another plugin's,
            // whose page just went) it is waited for; a later free one is taken only on the last try.
            uint32_t best = 0, first = 0, laterFree = 0;
            bool firstBusy = false;
            const bool lastTry = planeBusyTries_ >= kBusyTries - 1;
            planeBusy_ = false;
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
                // an overlay plane on MPC's CRTC that blends (ARGB); never MPC's primary or the cursor
                const bool fits = type == 0 && argb && (pl->possible_crtcs & (1u << crtcIndex_));
                if (fits && !first)
                {
                    first = pl->plane_id;
                    if (!pl->fb_id) best = first;
                    else firstBusy = true;
                }
                else if (fits && !pl->fb_id && !laterFree) laterFree = pl->plane_id;
                drm_.freePlane(pl);
            }
            drm_.freePlaneRes(pr);
            if (firstBusy && !lastTry) { logf("layer: fd %d: plane %u is in use: waiting for it", fd, first); planeBusy_ = true; continue; }
            if (firstBusy && !laterFree) planeBusy_ = true;   // the caller logs that it stayed in use
            if (firstBusy && laterFree)
            {
                logf("layer: fd %d: plane %u stayed in use: taking plane %u", fd, first, laterFree);
                best = laterFree;
            }
            if (!best) { logf("layer: fd %d: no free overlay plane with ARGB on crtc %u", fd, crtc_); continue; }
            // read again just before the proof below, which blanks the plane: a picture another plugin
            // put there since the list was read is left alone and waited for
            if (ModePlane* pl = drm_.getPlane(fd, best))
            {
                const bool taken = pl->fb_id != 0;
                drm_.freePlane(pl);
                if (taken)
                {
                    logf("layer: fd %d: plane %u was just taken: waiting for it", fd, best);
                    planeBusy_ = true;
                    continue;
                }
            }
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
            ptw_ = (cw_ + kPlaneTile - 1) / kPlaneTile; pth_ = (ch_ + kPlaneTile - 1) / kPlaneTile;
            planeTiles_.assign((size_t)ptw_ * pth_, 0);
            planeFull_ = true; planeW_ = 0; planeSerial_ = 0;
            logf("layer: plane %u on crtc %u through MPC's handle %d, buffer %ux%u pitch %u (fb %u)", best, crtc_, fd, bw, bh, cd.pitch, fb);
            return true;
        }
        return false;
    }

    // shows the layer over the canvas, cut at canvas x `w` (the Q-Link panel), or hides it (0)
    // whether the plane shows our picture (the hardware's word; if it can't be read, as if it did)
    bool planeShowsOurs()
    {
        ModePlane* pl = drm_.getPlane(planeFd_, planeId_);
        if (!pl) return true;
        const bool ours = pl->fb_id == planeFb_;
        drm_.freePlane(pl);
        return ours;
    }

    void planeSet(int w)
    {
        if (planeFd_ < 0 || w == planeW_) return;
        int r;
        // hidden only if it is still ours: another plugin's page may have the plane by now, and a
        // late hide would blank its picture
        if (w <= 0 && !planeShowsOurs()) { planeW_ = 0; ++planeHides_; return; }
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
            if (w > 0) ++planeShowFails_;
            return;
        }
        if (w > 0) planeShowFails_ = 0;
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
        if (planeFull_) planeMark(Rect{0, 0, cw_, ch_});
        planeMark(planeMaskDirty_);
        // each run of marked tiles in a row of tiles
        for (int ty = 0; ty < pth_; ++ty)
        {
            uint8_t* row = &planeTiles_[(size_t)ty * ptw_];
            for (int tx = 0; tx < ptw_;)
            {
                if (!row[tx]) { ++tx; continue; }
                int te = tx;
                while (te < ptw_ && row[te]) row[te++] = 0;
                const Rect r = Rect{tx * kPlaneTile, ty * kPlaneTile, te * kPlaneTile, (ty + 1) * kPlaneTile}.clip(cw_, ch_);
                tx = te;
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
            }
        }
        planeFull_ = false; planeMaskDirty_ = Rect(); planeSerial_ = serial_; ++blits_;
        const double dt = cpu() - t0;
        blitCpu_ += dt; scrCopyCpu_ += dt;
    }

    void planeShutdown()
    {
        if (planeFd_ >= 0)
        {
            if (planeShowsOurs()) drm_.setPlane(planeFd_, planeId_, crtc_, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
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
            src_.s.lw = lw; src_.s.lh = lh; src_.appMapped = app; haveSrc_ = true; srcHow_ = how;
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
            // Both edges' markers. The left one is enough: the Q-Link panel slides in over the right
            // edge, and such a row is shown only left of the panel (rclip, kQlinkX).
            const bool left = near(*s.at(cx_ - 1, cy_ + i) & 0xFFFFFF, a ? kMarkLA : kMarkLB);
            const bool right = near(*s.at(cx_ + cw_, cy_ + i) & 0xFFFFFF, a ? kMarkRA : kMarkRB);
            const bool v = left;
            const uint8_t clip = left && !right;
            m.rclip[(size_t)i] = clip;
            m.vis[(size_t)i] = v;
            cnt += v;
        }
        return cnt;
    }

    // The skin's page under the head (make_skin.py marks each page's canvas): its top-left pixel
    // inside the markers, each channel 0 or 16 (bit 0 red, 1 green, 2 blue). Taken once two
    // readings agree; told to the drawing (it places the readouts around the page's own).
    // The tag of the instance whose page is up (see tags()): the pixel right of the page's, each
    // channel 0 or 16 (bit 0 red, 1 green, 2 blue). An unclean reading keeps the last.
    int tagSeen_ = -1;
    void readTag(const FbMap& m)
    {
        if (m.vis.empty() || !m.vis[0]) return;
        const uint32_t px = *m.s.at(cx_ + 2, cy_) & 0xFFFFFF;
        auto bit = [&](int sh) { const int c = (int)(px >> sh & 255); return c >= 8 && c <= 24 ? 1 : c <= 6 ? 0 : -1; };
        const int r = bit(16), g = bit(8), b = bit(0);
        if (r >= 0 && g >= 0 && b >= 0) tagSeen_ = r | g << 1 | b << 2;
    }
    int pageSeen_ = -1, pageRead_ = -1;
    void readPage(const FbMap& m)
    {
        if (!live_ || m.vis.empty() || !m.vis[0]) return;
        const uint32_t px = *m.s.at(cx_ + 1, cy_) & 0xFFFFFF;
        auto bit = [&](int sh) { const int c = (int)(px >> sh & 255); return c >= 8 && c <= 24 ? 1 : c <= 6 ? 0 : -1; };
        const int r = bit(16), g = bit(8), b = bit(0);
        const int page = r < 0 || g < 0 || b < 0 ? 0 : r | g << 1 | b << 2;
        if (page == pageRead_ && page != pageSeen_)
        {
            pageSeen_ = page;
            if (useGpu_) cm_live_set_page(live_, page);
            logf("page: %d", page);
        }
        pageRead_ = page;
    }

    // The canvas where the skin puts it on the screen, by its left marker column: half its rows will
    // do, so a notice of MPC's over some of them (recording, overdubbing) or a small window doesn't
    // matter, just as it doesn't while the head is shown (planeUpdateMask).
    bool findInPlace(const Surf& s)
    {
        if (kBoxX < 1 || kBoxX + kBoxW >= s.lw || kTopY + kBoxH > s.lh) return false;
        int n = 0;
        for (int i = 0; i < kBoxH; ++i) n += near(*s.at(kBoxX - 1, kTopY + i) & 0xFFFFFF, i & 1 ? kMarkLB : kMarkLA);
        if (n < kBoxH / 2) return false;
        cx_ = kBoxX; cy_ = kTopY; cw_ = kBoxW; ch_ = kBoxH; phase_ = 1;
        if (n < kBoxH) logf("canvas: %d of %d rows in sight", n, kBoxH);
        return true;
    }

    // One look for the canvas on the screen, every half second until it is found: 'd' it is there and
    // the layer goes over it, 'w' not yet (another page, or most of it covered), 'g' give up. A canvas
    // of another size is given up only once kWrongLooks whole searches have all found it so: one look
    // may catch it with something over it.
    static constexpr int kWrongLooks = 5;
    double lastFull_ = -1e9;
    int wrong_ = 0;
    char look(const Surf& s, double t)
    {
        if (findInPlace(s)) { wrong_ = 0; adopt(); return 'd'; }
        // the whole screen is slow to read: at most every 30 s, every 2 s after a wrong size
        const bool full = t - lastFull_ >= (wrong_ ? 2.0 : 30.0);
        if (full) lastFull_ = t;
        if (!findCanvas(s, full)) { if (full) wrong_ = 0; return 'w'; }
        if (cw_ == kBoxW && ch_ == kBoxH) { wrong_ = 0; adopt(); return 'd'; }
        logf("canvas: %dx%d at %d,%d, expected %dx%d", cw_, ch_, cx_, cy_, kBoxW, kBoxH);
        if (cx_ == kBoxX && cw_ == kBoxW) return 'w';   // ours, with most of it covered
        if (full && ++wrong_ >= kWrongLooks) { wrong_ = 0; return 'g'; }
        return 'w';
    }

    // the canvas found: the layer goes over it
    void adopt()
    {
        for (int i = 0; i < nmaps_; ++i) { maps_[i].vis.clear(); maps_[i].visAt = -1; }
        dropSource(); srcTried_ = false;
        found_ = true; ++serial_;
        logf("canvas: at %d,%d size %dx%d (marker phase %d)", cx_, cy_, cw_, ch_, phase_);
    }

    // the static picture (again, when the GPU drawing follows a new body)
    void buildStatic()
    {
        const int n = cm_live_build_static(live_);
        // an empty static picture replaces the last one too (the 3D head has none: the 2D head's
        // parts that never move stayed behind it)
        if (n >= 0)
        {
            if (useGpu_) gpu_.buildStatic(cm_live_cmds(live_), n, cm_live_points(live_));
            else ras_.buildStatic(cm_live_cmds(live_), n, cm_live_points(live_));
        }
    }

    void drawFrame(bool force)
    {
        const double t0 = cpu();
        // a new body redraws the whole head: the layer must get all of it, not only where the
        // moving parts are (the old head stayed round the new one's edges)
        if (useGpu_ && cm_live_static_dirty(live_)) { buildStatic(); force = true; planeFull_ = true; logf("body: changed, static picture built again"); }
        // the GPU drawing (live_rich.rs) runs on time (blinks, airflow); the CPU one on the posture
        const int n = useGpu_ ? cm_live_build_at(live_, force ? 1 : 0, now()) : cm_live_build(live_, force ? 1 : 0);
        const double t1 = cpu();
        if (n > 0)
        {
            if (useGpu_)
            {
                gpu_.frame(cm_live_cmds(live_), n, cm_live_points(live_), cm_live_alphas(live_), cm_live_blend_max(live_) != 0);
                segCpu_ += gpu_.tBuild * 1e-3; submitCpu_ += gpu_.tSubmit * 1e-3; readCpu_ += gpu_.tRead * 1e-3; readPx_ += gpu_.readPx;
                if (gpu_.TW == ptw_ && gpu_.TH == pth_ && (int)GpuRaster::kTile == kPlaneTile)
                    for (size_t i = 0; i < planeTiles_.size(); ++i) planeTiles_[i] |= gpu_.dirtyTiles[i];
                else planeMark(gpu_.dirty);
            }
            else { ras_.frame(cm_live_cmds(live_), n, cm_live_points(live_)); planeMark(ras_.dirty); }
            ++serial_; ++frames_;
        }
        buildCpu_ += t1 - t0;
        drawCpu_ += cpu() - t1;
    }

    void run()
    {
        pthread_setname_np(pthread_self(), "live-face");
        logf("thread: up");
        {
            // the GPU if Mesa drives one (a software renderer only with CHIMERA_LIVE_SOFTWARE_GL set, for tests)
            std::string why;
            useGpu_ = gpu_.init(kBoxW, kBoxH, std::getenv("CHIMERA_LIVE_SOFTWARE_GL") != nullptr, why);
            if (useGpu_)
            {
                logf("gpu: %s", gpu_.renderer.c_str());
                if (!gpu_.tiles) logf("gpu: no changed tiles (%s): each frame read back whole", gpu_.tilesWhy.c_str());
            }
            else { gpu_.shutdown(); logf("gpu: not used (%s): drawing on the CPU", why.c_str()); ras_.init(kBoxW, kBoxH); }
        }
        // on the GPU, the desktop anatomy view (live_rich.rs); on the CPU, the skin's look
        live_ = useGpu_ ? cm_live_new_rich(snap_, (double)kBoxW, (double)kBoxH) : cm_live_new(snap_, kScale, kViewX0, kViewY1, (double)kBoxW, kMirror ? 1 : 0);
        if (!live_) { logf("thread: no drawer: back to the film strips"); gpu_.shutdown(); failed_.store(true); return; }
        {
            const double t0 = cpu();
            buildStatic();
            drawFrame(true);
            logf("thread: static picture built, %.1f ms", (cpu() - t0) * 1e3);
        }
        double nextFrame = 0, lastScan = -1, statAt = now(), statCpu = cpu();

        while (!quit_.load())
        {
            // 4 ms while the canvas is on screen; 50 ms while it is not (another page, another
            // instance drawing), so looking for it costs next to nothing
            usleep(found_ && showing_ ? 4000 : 50000);
            showing_ = false;
            const double t = now();
            if (owner().load() == this && paused_.load()) { const void* me = this; owner().compare_exchange_strong(me, nullptr); }
            // not drawing: the canvas is looked for afresh, at once, when this instance draws again
            if (owner().load() != this || paused_.load() || failed_.load()) { planeSet(0); found_ = false; lastScan = -1; continue; }
            // the display: looked for every 2 s; one that can't be opened (5 tries) or whose buffer
            // can't be read (20 in a row) is given up, so the film strips come back
            if (fd_ < 0)
            {
                if (t - lastScan < 2.0) continue;
                lastScan = t;
                if (!openDisplay()) { if (++openFails_ >= 5) giveUp("the display can't be opened"); continue; }
                openFails_ = 0;
            }
            const double tc = now();
            ModeCrtc* c = drm_.getCrtc(fd_, crtc_);   // waits while MPC's commit is in the kernel
            crtcMax_ = std::max(crtcMax_, now() - tc);
            if (!c || !c->buffer_id) { if (c) drm_.freeCrtc(c); logf("display: went away"); closeDisplay(); continue; }
            const uint32_t fb = c->buffer_id;
            drm_.freeCrtc(c);
            const bool flipped = fb != lastFb_;
            if (flipped) { ++flips_; lastFb_ = fb; }
            FbMap* m = mapFb(fb);
            if (!m) { if (++mapFails_ >= 20) giveUp("the screen's buffer can't be read"); continue; }
            mapFails_ = 0;
            if (!found_)
            {
                if (t - lastScan < 0.5) continue;
                lastScan = t;
                if (look(m->s, t) == 'g') giveUp("the canvas isn't the size GPU Face draws");
                continue;
            }
            const bool due = t >= nextFrame;
            if (!planeTried_)
            {
                if (t < planeRetryAt_) continue;
                planeOn_ = planeSetup(m->s);
                if (!planeOn_ && planeBusy_ && ++planeBusyTries_ < kBusyTries) { planeRetryAt_ = t + 0.25; continue; }
                if (!planeOn_ && planeBusy_) logf("layer: the overlay plane stayed in use");
                planeTried_ = true;
            }
            if (!planeOn_) { giveUp("no hardware layer"); continue; }
            if (planeShowFails_ >= 3) { giveUp("the display refuses to show the layer"); continue; }
            {
                // Layer mode. Shown while every canvas row has its left marker on the screen (the
                // page is up and nothing covers its left edge), cut at the Q-Link panel's edge while
                // that covers the right edge of most rows, hidden otherwise.
                if (!srcTried_) { srcTried_ = true; findSource(m->s); }   // read only, for planeUpdateMask
                // Another picture on our plane (another plugin's page came up, or its show crossed
                // with ours): the hardware's word, checked five times a second while we show. The
                // markers are then read again at once, so a reading up to 0.1 s old never takes the
                // plane back from the plugin whose page is up now.
                bool lost = false;
                if (planeW_ > 0 && t >= planeCheckAt_)
                {
                    planeCheckAt_ = t + 0.2;
                    lost = !planeShowsOurs();
                }
                const bool look = lost || flipped || t - m->visAt >= 0.1 || m->vis.size() != (size_t)ch_;
                if (look) { visible(*m, t); readPage(*m); readTag(*m); }
                int rows = 0, clipped = 0;
                for (int y = 0; y < ch_; ++y) { rows += m->vis[(size_t)y]; clipped += m->rclip[(size_t)y]; }
                // up while most rows show their marker (a notice over the lower rows leaves it up,
                // see-through under the notice); another page or a popup over the canvas hides it
                bool show = rows >= ch_ / 2;
                // another CHIMERA instance's page (its tag on the canvas): that instance draws, and
                // nothing is drawn over a page whose instance doesn't
                if (show && tagSeen_ != tag_.load())
                {
                    const void* other = tagSeen_ > 0 ? tags()[tagSeen_].load() : nullptr;
                    const void* me = this;
                    // hide, then hand over: the new owner never shows before ours is gone, so a
                    // late hide can't blank its picture
                    if (other) planeSet(0);
                    if (other && owner().compare_exchange_strong(me, other))
                    {
                        logf("page: instance %d's, handed over", tagSeen_);
                        continue;
                    }
                    show = false;
                }
                if (show && look) planeUpdateMask(*m);
                if (show && !planeMaskDirty_.empty() && planeSerial_ == serial_) planeBlit();
                const int want = !show ? 0 : clipped > ch_ / 2 ? std::max(0, std::min(cw_, kQlinkX - cx_)) : cw_;
                if (lost)
                {
                    // ours no longer: let it go without a hide (the other picture stays). If our page
                    // is the one up, show ours again (not a refusal; kRetakes in kRetakeWindow s at most)
                    planeW_ = 0;
                    if (show)
                    {
                        if (t - planeRetakeFrom_ > kRetakeWindow) { planeRetakeFrom_ = t; planeRetakes_ = 0; }
                        if (++planeRetakes_ > kRetakes) { giveUp("something else keeps showing on the hardware layer"); continue; }
                        logf("layer: plane %u showed another picture: shown again", planeId_);
                    }
                    else logf("layer: plane %u handed over to another picture", planeId_);
                }
                if (show)
                {
                    if (due) { nextFrame = t + 1.0 / kFps; drawFrame(false); }
                    if (planeFull_ || planeSerial_ != serial_) planeBlit();
                }
                planeSet(want);
                showing_ = show;
            }
            if (t - statAt >= 5.0)
            {
                const double s = t - statAt;
                if (kLog)
                {
                logf("stats: %.1f fps, build %.2f ms, draw %.2f ms, copy %.2f ms (%d px), %.1f flips/s, cpu %.1f %% (thread %.1f %%)",
                     frames_ / s, frames_ ? buildCpu_ / frames_ * 1e3 : 0.0, frames_ ? drawCpu_ / frames_ * 1e3 : 0.0,
                     blits_ ? blitCpu_ / blits_ * 1e3 : 0.0, blits_ ? pixels_ / blits_ : 0, flips_ / s,
                     (buildCpu_ + drawCpu_ + blitCpu_) / s * 100.0, (cpu() - statCpu) / s * 100.0);
                logf("  layer: plane %u %s, shown %d times, hidden %d, cut at the Q-Link panel %d, copying %.1f ms/s, longest wait for the display %.1f ms",
                     planeId_, planeW_ ? "on" : "off", planeShows_, planeHides_, planeTrims_, scrCopyCpu_ / s * 1e3, crtcMax_ * 1e3);
                if (useGpu_ && frames_)
                    logf("  gpu: segments %.2f ms, submit %.2f ms, read back %.2f ms a frame (%ld px; %d segments)",
                         segCpu_ / frames_ * 1e3, submitCpu_ / frames_ * 1e3, readCpu_ / frames_ * 1e3, readPx_ / frames_, gpu_.segs);
                }
                frames_ = blits_ = flips_ = pixels_ = 0;
                readPx_ = 0;
                crtcMax_ = scrCopyCpu_ = 0;
                planeShows_ = planeHides_ = planeTrims_ = 0;
                drawCpu_ = blitCpu_ = buildCpu_ = segCpu_ = submitCpu_ = readCpu_ = 0;
                statAt = t; statCpu = cpu();
            }
        }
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
    bool failed() const { return false; }
    static bool unowned() { return false; }
    int tag() const { return 0; }
};
#endif

#endif // LF_RASTER_ONLY

} // namespace lf
