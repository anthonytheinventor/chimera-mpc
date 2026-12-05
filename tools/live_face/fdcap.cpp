// fdcap.cpp - read-only snapshots of the MPC app's display buffers, for debugging GPU Face on a
// 32-bit MPC: borrows the app's dma-buf handles (pidfd_getfd, as root), maps them read-only and
// streams the area around the head to stdout, run-length coded. Nothing in the app is written.
//   fdcap <pid> <frames> <interval ms> <fd> [fd ...]  > capture.bin
// Each buffer must be 1280 x 800 x 4 bytes (landscape source or portrait screen buffer).
// Record: "FCAP" u32 frame, u32 fd index, u32 width, u32 height, u32 runs, then runs x (u32 count, u32 pixel).
// Build: zig c++ -O2 -static -target arm-linux-musleabihf -mcpu=cortex_a17 fdcap.cpp -o fdcap-arm32
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#include <vector>

static const size_t kSize = 1280 * 800 * 4;
// the crop, in landscape screen coordinates: x 600..1280, y 100..800 (the head's canvas and the
// right-hand side of the screen, where MPC's overlays appear)
static const int kX0 = 600, kX1 = 1280, kY0 = 100, kY1 = 800;

int main(int argc, char** argv)
{
    if (argc < 5) { std::fprintf(stderr, "usage: fdcap <pid> <frames> <interval ms> <fd> [fd ...]\n"); return 2; }
    const int pid = std::atoi(argv[1]), frames = std::atoi(argv[2]), ms = std::atoi(argv[3]);
    const int pfd = (int)syscall(434 /* pidfd_open */, pid, 0);
    if (pfd < 0) { std::perror("pidfd_open"); return 1; }
    std::vector<const uint32_t*> maps;
    for (int i = 4; i < argc; ++i)
    {
        const int fd = (int)syscall(438 /* pidfd_getfd */, pfd, std::atoi(argv[i]), 0);
        if (fd < 0) { std::perror("pidfd_getfd"); return 1; }
        const off_t size = lseek(fd, 0, SEEK_END);
        void* p = mmap(nullptr, kSize, PROT_READ, MAP_SHARED, fd, 0);
        if (p == MAP_FAILED) { std::fprintf(stderr, "fd %s (%lld bytes): mmap failed\n", argv[i], (long long)size); return 1; }
        std::fprintf(stderr, "fd %s: %lld bytes mapped\n", argv[i], (long long)size);
        maps.push_back((const uint32_t*)p);
    }
    std::vector<uint32_t> crop((size_t)(kX1 - kX0) * (kY1 - kY0)), out;
    std::vector<std::vector<uint32_t>> prev(maps.size());   // only pictures that changed are sent
    for (int f = 0; f < frames; ++f)
    {
        for (size_t b = 0; b < maps.size(); ++b)
        {
            const uint32_t* m = maps[b];
            // landscape if the canvas's left marker column holds the marker colors there; else read
            // it as the portrait screen buffer, turned (landscape x runs up the portrait rows)
            const bool land = (m[(size_t)300 * 1280 + 681] & 0xFFFFFF) == 0x000010 || (m[(size_t)301 * 1280 + 681] & 0xFFFFFF) == 0x000010;
            size_t k = 0;
            for (int y = kY0; y < kY1; ++y)
                for (int x = kX0; x < kX1; ++x)
                    crop[k++] = land ? m[(size_t)y * 1280 + x] : m[(size_t)(1279 - x) * 800 + y];
            if (prev[b] == crop) continue;
            prev[b] = crop;
            out.clear();
            for (size_t i = 0; i < crop.size();)
            {
                size_t j = i + 1;
                while (j < crop.size() && crop[j] == crop[i]) ++j;
                out.push_back((uint32_t)(j - i)); out.push_back(crop[i]);
                i = j;
            }
            const uint32_t hdr[6] = {0x50414346u, (uint32_t)f, (uint32_t)b | (land ? 0x100u : 0u), (uint32_t)(kX1 - kX0), (uint32_t)(kY1 - kY0), (uint32_t)(out.size() / 2)};
            std::fwrite(hdr, 4, 6, stdout);
            std::fwrite(out.data(), 4, out.size(), stdout);
        }
        std::fflush(stdout);
        usleep((useconds_t)ms * 1000);
    }
    return 0;
}
