// gpu_test.cpp - GPU Face's GPU renderer (src/live_gpu.h) alone, on Linux: replays the draw lists
// live_face_test wrote (postures.bin: the static list, then rest, a, i, u, p, a_loud; lists.bin: the
// static list, then 60 frames), writes the postures as PPM pictures and times the frames.
//   gpu_test <folder with postures.bin and lists.bin> [frames] [fps seconds [nice]]
// Mesa's software renderers are accepted here (WSL, or qemu-arm with an MPC root filesystem).
#define LF_RASTER_ONLY 1
#include "../../src/live_face.h"
#include <chrono>
#include <cstdio>
#include <string>
#include <vector>
#include <unistd.h>
#include <sys/resource.h>

struct List { std::vector<ChimeraLiveCmd> c; std::vector<float> p; };

static std::vector<List> readLists(const std::string& path)
{
    std::vector<List> lists;
    FILE* f = std::fopen(path.c_str(), "rb");
    if (!f) return lists;
    for (;;)
    {
        int n = 0; uint32_t np = 0;
        if (std::fread(&n, 4, 1, f) != 1 || std::fread(&np, 4, 1, f) != 1) break;
        List l; l.c.resize((size_t)n); l.p.resize((size_t)np * 2);
        if (std::fread(l.c.data(), sizeof(ChimeraLiveCmd), (size_t)n, f) != (size_t)n) break;
        if (std::fread(l.p.data(), 8, np, f) != np) break;
        lists.push_back(std::move(l));
    }
    std::fclose(f);
    return lists;
}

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
    const std::string dir = argc > 1 ? argv[1] : ".";
    const int frames = argc > 2 ? std::atoi(argv[2]) : 120;
    const std::vector<List> post = readLists(dir + "/postures.bin"), run = readLists(dir + "/lists.bin");
    if (post.size() < 7 || run.size() < 2) { std::printf("postures.bin / lists.bin missing in %s\n", dir.c_str()); return 1; }
    lf::GpuRaster g;
    std::string why;
    double t = ms();
    if (!g.init(lf::kBoxW, lf::kBoxH, true, why)) { std::printf("gpu init failed: %s\n", why.c_str()); return 1; }
    std::printf("renderer: %s (init %.1f ms)\n", g.renderer.c_str(), ms() - t);
    t = ms();
    g.buildStatic(post[0].c.data(), (int)post[0].c.size(), post[0].p.data());
    std::printf("static: %d commands, %.1f ms\n", (int)post[0].c.size(), ms() - t);
    writePpm(dir + "/gpu_static.ppm", g.pic, g.W, g.H);
    const char* names[] = {"rest", "a", "i", "u", "p", "a_loud"};
    for (int k = 0; k < 6; ++k)
    {
        const List& l = post[(size_t)k + 1];
        t = ms();
        g.frame(l.c.data(), (int)l.c.size(), l.p.data());
        std::printf("%-7s %3d commands, %d segments, %.2f ms, read %dx%d at %d,%d, gl error 0x%x\n", names[k], (int)l.c.size(), g.segs, ms() - t,
                    g.dirty.x1 - g.dirty.x0, g.dirty.y1 - g.dirty.y0, g.dirty.x0, g.dirty.y0, g.glError);
        writePpm(dir + "/gpu_" + names[k] + ".ppm", g.pic, g.W, g.H);
    }
    // a run of frames (the static list of lists.bin is the same as postures.bin's); with fps and
    // seconds given (gpu_test <dir> 0 <fps> <seconds>), paced like GPU Face (fps 0: as fast as it can)
    const double fps = argc > 3 ? std::atof(argv[3]) : 0.0, secs = argc > 4 ? std::atof(argv[4]) : 0.0;
    if (argc > 5) setpriority(PRIO_PROCESS, 0, std::atoi(argv[5]));   // nice, like GPU Face's thread (10)
    double sb = 0, ss = 0, sr = 0; long long px = 0;
    t = ms();
    int done = 0;
    for (int i = 0; secs > 0 ? ms() - t < secs * 1000.0 : i < frames; ++i, ++done)
    {
        if (fps > 0) { const double due = t + i * 1000.0 / fps; while (ms() < due) usleep(1000); }
        const List& l = run[1 + (size_t)i % (run.size() - 1)];
        g.frame(l.c.data(), (int)l.c.size(), l.p.data());
        sb += g.tBuild; ss += g.tSubmit; sr += g.tRead;
        px += (long long)(g.dirty.x1 - g.dirty.x0) * (g.dirty.y1 - g.dirty.y0);
    }
    const int nf = done > 0 ? done : 1;
    const double wall = (ms() - t) / nf;
    std::printf("run: %.2f ms a frame (wall) over %d frames; thread cpu: segments %.3f, submit %.3f, read back %.3f ms; %lld px read a frame\n",
                wall, done, sb / nf, ss / nf, sr / nf, px / nf);
    g.shutdown();
    return 0;
}
