// blit_bench.cpp - times GPU Face's full copy of the head into a screen buffer on a 32-bit MPC, in
// several write orders, to pick the fastest. It creates its own dumb buffer on the display card
// (the same kind of memory as the screen's buffers, never shown), so nothing appears on screen.
//   blit_bench <pic.raw (584 x 540 x 4 bytes, 0x00RRGGBB)> [reps]
// Build: zig c++ -O2 -std=c++17 -target arm-linux-gnueabihf.2.31 -mcpu=cortex_a17 blit_bench.cpp
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <vector>

struct CreateDumb { uint32_t height, width, bpp, flags, handle, pitch; uint64_t size; };
struct MapDumb { uint32_t handle, pad; uint64_t offset; };
struct DestroyDumb { uint32_t handle; };
#define IOC_CREATE_DUMB _IOWR('d', 0xB2, CreateDumb)
#define IOC_MAP_DUMB _IOWR('d', 0xB3, MapDumb)
#define IOC_DESTROY_DUMB _IOWR('d', 0xB4, DestroyDumb)

constexpr int W = 584, H = 540, CX = 682, CY = 190, LW = 1280;
static uint8_t* base; static uint32_t pitch;
static inline uint32_t* at(int x, int y) { return (uint32_t*)(base + (size_t)(LW - 1 - x) * pitch) + y; }
static double now() { timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec * 1e-9; }

static std::vector<uint32_t> pic, shadow;
static int pixels;
static inline void put(int x, int y)
{
    const size_t k = (size_t)y * W + x;
    const uint32_t v = pic[k];
    if (v == shadow[k]) return;
    *at(CX + x, CY + y) = v | 0xFF000000u;
    shadow[k] = v;
    ++pixels;
}
static void rows() { for (int y = 0; y < H; ++y) for (int x = 0; x < W; ++x) put(x, y); }
static void cols() { for (int x = 0; x < W; ++x) for (int y = 0; y < H; ++y) put(x, y); }
template <int T> static void tiles()
{
    for (int ty = 0; ty < H; ty += T)
        for (int tx = 0; tx < W; tx += T)
            for (int x = tx; x < std::min(tx + T, W); ++x)
                for (int y = ty; y < std::min(ty + T, H); ++y) put(x, y);
}

int main(int argc, char** argv)
{
    if (argc < 2) { std::fprintf(stderr, "usage: blit_bench <pic.raw> [reps]\n"); return 2; }
    const int reps = argc > 2 ? std::atoi(argv[2]) : 40;
    pic.resize((size_t)W * H);
    FILE* f = std::fopen(argv[1], "rb");
    if (!f || std::fread(pic.data(), 4, pic.size(), f) != pic.size()) { std::fprintf(stderr, "can't read %s\n", argv[1]); return 1; }
    std::fclose(f);
    int fd = -1;
    for (int i = 0; i < 4 && fd < 0; ++i) { char p[32]; std::snprintf(p, sizeof p, "/dev/dri/card%d", i); fd = open(p, O_RDWR | O_CLOEXEC); CreateDumb c{1280, 800, 32, 0, 0, 0, 0}; if (fd >= 0 && ioctl(fd, IOC_CREATE_DUMB, &c) != 0) { close(fd); fd = -1; } else if (fd >= 0) { DestroyDumb d{c.handle}; ioctl(fd, IOC_DESTROY_DUMB, &d); std::printf("card%d\n", i); } }
    if (fd < 0) { std::fprintf(stderr, "no card makes dumb buffers\n"); return 1; }
    CreateDumb c{1280, 800, 32, 0, 0, 0, 0};    // portrait 800 x 1280, like the One+'s screen buffers
    if (ioctl(fd, IOC_CREATE_DUMB, &c) != 0) { std::perror("create dumb"); return 1; }
    MapDumb md{c.handle, 0, 0};
    if (ioctl(fd, IOC_MAP_DUMB, &md) != 0) { std::perror("map dumb"); return 1; }
    pitch = c.pitch;
    base = (uint8_t*)mmap(nullptr, c.size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, (off_t)md.offset);
    if (base == MAP_FAILED) { std::perror("mmap"); return 1; }
    std::printf("dumb buffer pitch %u, %d px with something to copy\n", pitch, (int)std::count_if(pic.begin(), pic.end(), [](uint32_t v) { return v != 0; }));
    struct Way { const char* name; void (*fn)(); };
    const Way ways[] = {{"rows (canvas row by row)", rows}, {"columns", cols}, {"tiles 8", tiles<8>}, {"tiles 16", tiles<16>}, {"tiles 32", tiles<32>}, {"tiles 64", tiles<64>}};
    for (int round = 0; round < 2; ++round)
        for (const Way& w : ways)
        {
            std::vector<double> ms;
            for (int r = 0; r < reps; ++r)
            {
                shadow.assign(pic.size(), 0);       // a full copy, as after MPC paints over the canvas
                pixels = 0;
                const double t0 = now();
                w.fn();
                ms.push_back((now() - t0) * 1e3);
            }
            std::sort(ms.begin(), ms.end());
            if (round) std::printf("%-26s median %6.2f ms  min %6.2f  max %6.2f  (%d px)\n", w.name, ms[ms.size() / 2], ms[0], ms.back(), pixels);
        }
    munmap(base, c.size);
    DestroyDumb d{c.handle}; ioctl(fd, IOC_DESTROY_DUMB, &d);
    close(fd);
    return 0;
}
