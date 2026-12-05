// live_face_test.cpp - GPU Face's picture on the desktop (no display): draws the static picture and
// the check postures (rest, a, i, u, p, and a with the sound fan lit) as the plugin would, writes
// them as PPM files, and times the drawing. Build: tools/live_face/build_test.py.
#define LF_PROFILE 1
#include "../../src/live_face.h"
#include <chrono>
#include <cstdio>

static void writePpm(const char* path, const std::vector<uint32_t>& pic, int w, int h)
{
    FILE* f = std::fopen(path, "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%d %d\n255\n", w, h);
    for (uint32_t p : pic) { const unsigned char c[3] = {(unsigned char)(p >> 16), (unsigned char)(p >> 8), (unsigned char)p}; std::fwrite(c, 1, 3, f); }
    std::fclose(f);
}

int main(int argc, char** argv)
{
    const char* out = argc > 1 ? argv[1] : ".";
    const LiveSnapHandle* snap = cm_live_snap_new();
    ChimeraLive* live = cm_live_new(snap, lf::kScale, lf::kViewX0, lf::kViewY1, (double)lf::kBoxW, lf::kMirror ? 1 : 0);
    if (!live) { std::printf("no drawer\n"); return 1; }
    lf::Raster ras;
    ras.init(lf::kBoxW, lf::kBoxH);
    auto t0 = std::chrono::steady_clock::now();
    const int ns = cm_live_build_static(live);
    ras.buildStatic(cm_live_cmds(live), ns, cm_live_points(live));
    auto t1 = std::chrono::steady_clock::now();
    std::printf("static: %d commands, %.2f ms\n", ns, std::chrono::duration<double, std::milli>(t1 - t0).count());
    char path[512];
    std::snprintf(path, sizeof path, "%s/live_static.ppm", out);
    writePpm(path, ras.pic, ras.W, ras.H);
    const char* names[] = {"rest", "a", "i", "u", "p", "a_loud"};
    for (int k = 0; k < 6; ++k)
    {
        cm_live_snap_posture(snap, k == 5 ? 1 : k, k == 5 ? 0.05 : 0.0);
        auto a = std::chrono::steady_clock::now();
        const int n = cm_live_build(live, 1);
        auto b = std::chrono::steady_clock::now();
        ras.frame(cm_live_cmds(live), n, cm_live_points(live));
        ras.frame(cm_live_cmds(live), n, cm_live_points(live));   // twice: the second has the first's tiles to clear too
        auto c = std::chrono::steady_clock::now();
        std::printf("%-7s %3d commands, build %.2f ms, draw %.2f ms, box %dx%d\n", names[k], n,
                    std::chrono::duration<double, std::milli>(b - a).count(), std::chrono::duration<double, std::milli>(c - b).count(),
                    ras.dirty.x1 - ras.dirty.x0, ras.dirty.y1 - ras.dirty.y0);
        std::snprintf(path, sizeof path, "%s/live_%s.ppm", out, names[k]);
        writePpm(path, ras.pic, ras.W, ras.H);
    }
    // the lists for the ARM bench (bench.cpp): the static list, then 60 frames' moving lists
    {
        std::snprintf(path, sizeof path, "%s/lists.bin", out);
        FILE* f = std::fopen(path, "wb");
        auto put = [&](int n) {
            const ChimeraLiveCmd* c = cm_live_cmds(live);
            uint32_t np = 0;
            for (int k = 0; k < n; ++k) np = std::max(np, c[k].first + c[k].count);
            std::fwrite(&n, 4, 1, f); std::fwrite(&np, 4, 1, f);
            std::fwrite(c, sizeof(ChimeraLiveCmd), (size_t)n, f);
            std::fwrite(cm_live_points(live), 8, np, f);
        };
        put(cm_live_build_static(live));
        for (int i = 0; i < 60; ++i)
        {
            cm_live_snap_posture(snap, 1 + (i % 3), (i % 5) ? 0.02 : 0.0001);
            put(cm_live_build(live, 1));
        }
        std::fclose(f);
        // the check postures, in names[] order, for the GPU test (gpu_test.cpp)
        std::snprintf(path, sizeof path, "%s/postures.bin", out);
        f = std::fopen(path, "wb");
        put(cm_live_build_static(live));
        for (int k = 0; k < 6; ++k)
        {
            cm_live_snap_posture(snap, k == 5 ? 1 : k, k == 5 ? 0.05 : 0.0);
            put(cm_live_build(live, 1));
        }
        std::fclose(f);
    }
    // a run of frames between two postures, for timing
    ras.tClear = ras.tFill = ras.tLines = ras.tCompose = 0; ras.composed = 0; ras.evals = ras.segsDone = 0;
    auto a = std::chrono::steady_clock::now();
    const int frames = 200;
    for (int i = 0; i < frames; ++i)
    {
        cm_live_snap_posture(snap, 1 + (i % 3), 0.02);
        const int n = cm_live_build(live, 1);
        ras.frame(cm_live_cmds(live), n, cm_live_points(live));
    }
    auto b = std::chrono::steady_clock::now();
    std::printf("moving: %.3f ms a frame over %d frames\n", std::chrono::duration<double, std::milli>(b - a).count() / frames, frames);
    std::printf("  clear %.3f, fill %.3f, lines %.3f, compose %.3f ms; %d tiles composed a frame\n", ras.tClear / frames, ras.tFill / frames, ras.tLines / frames, ras.tCompose / frames, ras.composed / frames);
    std::printf("  %lld segments, %lld pixel evaluations a frame\n", ras.segsDone / frames, ras.evals / frames);
    cm_live_free(live);
    cm_live_snap_free(snap);
    return 0;
}
