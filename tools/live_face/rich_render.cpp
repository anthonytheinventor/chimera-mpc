// rich_render.cpp - GPU Face's GPU drawing (engine/src/live_rich.rs) on a GPU, on Linux: replays the
// lists engine/examples/rich_lists.rs wrote (build/live_face/rich_lists.bin: a static list, then
// each frame's list or "unchanged"), draws them with src/live_gpu.h, writes every Nth frame (and
// each scene's first and last) as a PPM picture, and times the frames and what they read back.
//   rich_render <rich_lists.bin> <out folder> [every N]
// Mesa's software renderers are accepted here (WSL).
#define LF_RASTER_ONLY 1
#include "../../src/live_face.h"
#include <chrono>
#include <cstdio>
#include <map>
#include <string>
#include <vector>

static void writePpm(const std::string& path, const std::vector<uint32_t>& pic, int w, int h)
{
    FILE* f = std::fopen(path.c_str(), "wb");
    if (!f) return;
    std::fprintf(f, "P6\n%d %d\n255\n", w, h);
    for (uint32_t p : pic) { const unsigned char c[3] = {(unsigned char)(p >> 16), (unsigned char)(p >> 8), (unsigned char)p}; std::fwrite(c, 1, 3, f); }
    std::fclose(f);
}

static double ms() { return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now().time_since_epoch()).count(); }

int main(int argc, char** argv)
{
    if (argc < 3) { std::printf("rich_render <rich_lists.bin> <out folder> [every N]\n"); return 1; }
    const std::string out = argv[2];
    const int every = argc > 3 ? std::atoi(argv[3]) : 4;
    FILE* f = std::fopen(argv[1], "rb");
    if (!f) { std::printf("can't open %s\n", argv[1]); return 1; }
    lf::GpuRaster g;
    std::string why;
    if (!g.init(lf::kBoxW, lf::kBoxH, true, why)) { std::printf("gpu init failed: %s\n", why.c_str()); return 1; }
    std::printf("renderer: %s\n", g.renderer.c_str());
    std::vector<ChimeraLiveCmd> c;
    std::vector<float> p, alphas;
    bool blendMax = false;
    std::string lastScene, lastName;
    int frames = 0, drawn = 0;
    double sum = 0, worst = 0; long long px = 0, pxBox = 0, rects = 0;
    double cpuSeg = 0, cpuSub = 0, cpuRead = 0;
    const bool verify = std::getenv("RICH_VERIFY") != nullptr;
    int badFrames = 0;
    std::vector<uint32_t> all;
    for (;;)
    {
        uint32_t kind = 0, nl = 0;
        if (std::fread(&kind, 4, 1, f) != 1 || std::fread(&nl, 4, 1, f) != 1) break;
        std::string name(nl, ' ');
        if (nl && std::fread(&name[0], 1, nl, f) != nl) break;
        if (kind != 2)
        {
            int n = 0; uint32_t np = 0;
            if (std::fread(&n, 4, 1, f) != 1 || std::fread(&np, 4, 1, f) != 1) break;
            c.resize((size_t)n); p.resize((size_t)np * 2);
            if (n && std::fread(c.data(), sizeof(ChimeraLiveCmd), (size_t)n, f) != (size_t)n) break;
            if (np && std::fread(p.data(), 8, np, f) != np) break;
            uint32_t na = 0, bm = 0;
            if (std::fread(&na, 4, 1, f) != 1) break;
            alphas.resize(na);
            if (na && std::fread(alphas.data(), 4, na, f) != na) break;
            if (std::fread(&bm, 4, 1, f) != 1) break;
            blendMax = bm != 0;
        }
        const std::string scene = name.substr(0, name.rfind('_'));
        if (kind == 0)
        {
            g.buildStatic(c.data(), (int)c.size(), p.data());
            std::printf("static: %d commands\n", (int)c.size());
            continue;
        }
        ++frames;
        if (kind == 1)
        {
            const double t = ms();
            g.frame(c.data(), (int)c.size(), p.data(), alphas.empty() ? nullptr : alphas.data(), blendMax);
            const double d = ms() - t;
            sum += d; worst = std::max(worst, d); ++drawn;
            cpuSeg += g.tBuild; cpuSub += g.tSubmit; cpuRead += g.tRead;
            px += g.readPx;
            pxBox += g.dirty.area();
            for (uint8_t t : g.dirtyTiles) rects += t;
            if (verify)
            {
                // what was read back must be the whole picture: no pixel outside the rectangles changed
                g.readAll(all);
                long bad = 0;
                for (size_t i = 0; i < all.size(); ++i) bad += all[i] != g.pic[i];
                if (bad) { ++badFrames; std::printf("%s: %ld px changed outside the rectangles\n", name.c_str(), bad); }
                g.pic = all;
            }
            if (g.glError) std::printf("%s: gl error 0x%x\n", name.c_str(), g.glError);
        }
        // every Nth frame, and each scene's first; the previous scene's last
        if (scene != lastScene && !lastName.empty() && lastScene != "wait") writePpm(out + "/" + lastName + "_end.ppm", g.pic, g.W, g.H);
        const int idx = std::atoi(name.c_str() + name.rfind('_') + 1);
        if (scene != "wait" && (idx % every == 0 || scene != lastScene)) writePpm(out + "/" + name + ".ppm", g.pic, g.W, g.H);
        lastScene = scene; lastName = name;
    }
    if (!lastName.empty()) writePpm(out + "/" + lastName + "_end.ppm", g.pic, g.W, g.H);
    std::printf("%d frames, %d drawn: %.2f ms a frame on average, %.2f at worst; %lld px read back a frame in %.1f tiles (%lld px in the box round them)\n", frames, drawn,
                drawn ? sum / drawn : 0.0, worst, drawn ? px / drawn : 0LL, drawn ? (double)rects / drawn : 0.0, drawn ? pxBox / drawn : 0LL);
    if (verify) std::printf("check: %d frames had pixels changed outside what was read back\n", badFrames);
    if (drawn) std::printf("thread CPU a frame: segments %.2f ms, submit %.2f ms, read back %.2f ms (%.2f ms in all)\n", cpuSeg / drawn, cpuSub / drawn, cpuRead / drawn, (cpuSeg + cpuSub + cpuRead) / drawn);
    g.shutdown();
    return 0;
}
