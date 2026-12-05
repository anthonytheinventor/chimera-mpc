// bench.cpp - GPU Face's drawing alone, for counting its instructions on the 32-bit MPC's core under
// qemu-arm (no engine, no display): replays the lists live_face_test wrote (lists.bin), one frame a
// marked block (icMark/icEnd, as the mpc-plugin-optimize skill's tbcount reads them).
#define LF_RASTER_ONLY 1
#include "../../src/live_face.h"
#include <cstdio>
#include <vector>

extern "C" __attribute__((noinline, used)) void icMark(int b) { asm volatile("" :: "r"(b) : "memory"); }
extern "C" __attribute__((noinline, used)) void icEnd(int b) { asm volatile("" :: "r"(b) : "memory"); }

struct List { std::vector<ChimeraLiveCmd> c; std::vector<float> p; };

int main(int argc, char** argv)
{
    FILE* f = std::fopen(argc > 1 ? argv[1] : "lists.bin", "rb");
    if (!f) { std::printf("no lists.bin\n"); return 1; }
    std::vector<List> lists;
    for (;;)
    {
        int n = 0; uint32_t np = 0;
        if (std::fread(&n, 4, 1, f) != 1 || std::fread(&np, 4, 1, f) != 1) break;
        List l; l.c.resize((size_t)n); l.p.resize((size_t)np * 2);
        std::fread(l.c.data(), sizeof(ChimeraLiveCmd), (size_t)n, f);
        std::fread(l.p.data(), 8, np, f);
        lists.push_back(std::move(l));
    }
    std::fclose(f);
    lf::Raster ras;
    ras.init(lf::kBoxW, lf::kBoxH);
    ras.buildStatic(lists[0].c.data(), (int)lists[0].c.size(), lists[0].p.data());
    const int rounds = argc > 2 ? std::atoi(argv[2]) : 2;
    int b = 0;
    for (int r = 0; r < rounds; ++r)
        for (size_t i = 1; i < lists.size(); ++i, ++b)
        {
            icMark(b);
            ras.frame(lists[i].c.data(), (int)lists[i].c.size(), lists[i].p.data());
            icEnd(b);
        }
    unsigned long long sum = 0;
    for (uint32_t v : ras.pic) sum += v;
    std::printf("%d frames, picture sum %llu\n", b, sum);
    return 0;
}
