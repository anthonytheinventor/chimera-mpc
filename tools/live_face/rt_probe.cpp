// rt_probe.cpp - an audio deadline test for the 32-bit MPCs (like cyclictest, with a real plugin):
// one thread at the real-time priority of MPC's audio threads (SCHED_RR 20) on a chosen core wakes
// every 128 samples at 44.1 kHz (2.902 ms, absolute deadlines), plays one held note on the plugin
// (re-struck every half second, a new pitch each time), and records how late it woke and when its
// block was done. A block done after the next period began is a missed deadline (a dropout).
// Used to see whether GPU Face's GPU drawing (gpu_test.cpp running beside it) costs audio.
//   rt_probe <plugin-arm32.so> <seconds> <cpu>
// Build: zig c++ -O2 -std=c++17 -target arm-linux-gnueabihf.2.31 -mcpu=cortex_a17 rt_probe.cpp -ldl -lpthread
// The VST2 host part follows the layout of Open MPC's tools/bench.c (MIT); written separately.
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <pthread.h>
#include <sched.h>
#include <sys/mman.h>
#include <time.h>
#include <vector>

struct AEffect;
typedef intptr_t (*HostCb)(AEffect*, int32_t, int32_t, intptr_t, void*, float);
struct AEffect
{
    int32_t magic;
    intptr_t (*dispatcher)(AEffect*, int32_t, int32_t, intptr_t, void*, float);
    void* process;
    void (*setParameter)(AEffect*, int32_t, float);
    float (*getParameter)(AEffect*, int32_t);
    int32_t numPrograms, numParams, numInputs, numOutputs, flags;
    intptr_t r1, r2;
    int32_t initialDelay, rOld1, rOld2;
    float ioRatio;
    void *object, *user;
    int32_t uniqueID, version;
    void (*processReplacing)(AEffect*, float**, float**, int32_t);
    void* processDoubleReplacing;
    char future[56];
};
struct MidiEv { int32_t type, byteSize, deltaFrames, flags, noteLength, noteOffset; unsigned char midi[4]; char detune, offVel, r1, r2; };
struct Events { int32_t num; intptr_t reserved; void* ev[4]; };
struct TimeInfo { double samplePos, sampleRate, nanoSeconds, ppqPos, tempo, barStartPos, cycleStart, cycleEnd; int32_t tsNum, tsDen, smpte, smpteRate, toNextClock, flags; };

constexpr int kSr = 44100, kBlock = 128;
static TimeInfo ti;
static intptr_t host(AEffect*, int32_t op, int32_t, intptr_t, void*, float)
{
    switch (op)
    {
    case 1: return 2400;
    case 7: return (intptr_t)&ti;
    case 16: return kSr;
    case 17: return kBlock;
    default: return 0;
    }
}

static int64_t nowNs() { timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (int64_t)t.tv_sec * 1000000000LL + t.tv_nsec; }

int main(int argc, char** argv)
{
    if (argc < 4) { std::fprintf(stderr, "usage: rt_probe <plugin.so> <seconds> <cpu>\n"); return 2; }
    const double secs = std::atof(argv[2]);
    const int cpu = std::atoi(argv[3]);
    void* h = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (!h) { std::fprintf(stderr, "dlopen: %s\n", dlerror()); return 1; }
    auto entry = (AEffect * (*)(HostCb)) dlsym(h, "VSTPluginMain");
    if (!entry) { std::fprintf(stderr, "no VSTPluginMain\n"); return 1; }
    ti.sampleRate = kSr; ti.tempo = 120; ti.tsNum = 4; ti.tsDen = 4; ti.flags = 2 | 1 << 9 | 1 << 10 | 1 << 13;
    AEffect* fx = entry(host);
    if (!fx || fx->magic != 0x56737450) { std::fprintf(stderr, "bad AEffect\n"); return 1; }
    fx->dispatcher(fx, 0, 0, 0, nullptr, 0);                 // effOpen
    fx->dispatcher(fx, 10, 0, 0, nullptr, (float)kSr);       // effSetSampleRate
    fx->dispatcher(fx, 11, 0, kBlock, nullptr, 0);           // effSetBlockSize
    fx->dispatcher(fx, 12, 0, 1, nullptr, 0);                // effMainsChanged on
    fx->dispatcher(fx, 71, 0, 0, nullptr, 0);                // effStartProcess
    std::vector<float> inL(kBlock), inR(kBlock), outL(kBlock), outR(kBlock);
    float* ins[2] = {inL.data(), inR.data()};
    float* outs[2] = {outL.data(), outR.data()};

    const int64_t period = (int64_t)kBlock * 1000000000LL / kSr;
    const int n = (int)(secs * kSr / kBlock);
    std::vector<int32_t> wake((size_t)n), done((size_t)n), work((size_t)n);
    // the plugin warms up (it builds its voices on its own thread) before the measured run
    for (int b = 0; b < 2000; ++b) fx->processReplacing(fx, ins, outs, kBlock);

    if (mlockall(MCL_CURRENT | MCL_FUTURE) != 0) std::fprintf(stderr, "mlockall failed (going on)\n");
    cpu_set_t set; CPU_ZERO(&set); CPU_SET(cpu, &set);
    if (pthread_setaffinity_np(pthread_self(), sizeof set, &set) != 0) std::fprintf(stderr, "affinity failed\n");
    sched_param sp{}; sp.sched_priority = 20;
    if (pthread_setschedparam(pthread_self(), SCHED_RR, &sp) != 0) { std::fprintf(stderr, "SCHED_RR 20 failed\n"); return 1; }

    MidiEv ev{}; Events evs{};
    ev.type = 1; ev.byteSize = sizeof ev;
    int note = -1;
    const int restrike = kSr / 2 / kBlock;
    int64_t t0 = nowNs() + 10 * period;
    for (int b = 0; b < n; ++b)
    {
        const int64_t target = t0 + (int64_t)b * period;
        timespec ts{(time_t)(target / 1000000000LL), (long)(target % 1000000000LL)};
        clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &ts, nullptr);
        const int64_t w = nowNs();
        if (b % restrike == 0)
        {
            evs.num = 0;
            if (note >= 0) { ev.midi[0] = 0x80; ev.midi[1] = (unsigned char)note; ev.midi[2] = 0; evs.ev[0] = &ev; evs.num = 1; fx->dispatcher(fx, 25, 0, 0, &evs, 0); }
            note = 48 + (b / restrike * 5) % 12;
            static MidiEv on{}; on = ev; on.midi[0] = 0x90; on.midi[1] = (unsigned char)note; on.midi[2] = 100;
            evs.ev[0] = &on; evs.num = 1;
            fx->dispatcher(fx, 25, 0, 0, &evs, 0);
        }
        fx->processReplacing(fx, ins, outs, kBlock);
        const int64_t d = nowNs();
        wake[(size_t)b] = (int32_t)(w - target);
        done[(size_t)b] = (int32_t)(d - target);
        work[(size_t)b] = (int32_t)(d - w);
    }
    sp.sched_priority = 0;
    pthread_setschedparam(pthread_self(), SCHED_OTHER, &sp);

    auto pct = [&](std::vector<int32_t> v, double p) { std::sort(v.begin(), v.end()); return v[(size_t)std::min<double>((double)v.size() - 1, p * (double)v.size())] / 1000.0; };
    auto mx = [&](const std::vector<int32_t>& v) { return *std::max_element(v.begin(), v.end()) / 1000.0; };
    int miss = 0, over75 = 0;
    for (int b = 0; b < n; ++b) { if (done[(size_t)b] > period) ++miss; if (done[(size_t)b] > period * 3 / 4) ++over75; }
    std::printf("cpu %d, %d blocks (%.0f s), period %.0f us\n", cpu, n, secs, period / 1000.0);
    std::printf("  wake-up late   (us): median %7.1f  p99 %7.1f  p99.9 %7.1f  max %7.1f\n", pct(wake, 0.5), pct(wake, 0.99), pct(wake, 0.999), mx(wake));
    std::printf("  block time     (us): median %7.1f  p99 %7.1f  p99.9 %7.1f  max %7.1f\n", pct(work, 0.5), pct(work, 0.99), pct(work, 0.999), mx(work));
    std::printf("  done after start of period (us): median %7.1f  p99.9 %7.1f  max %7.1f\n", pct(done, 0.5), pct(done, 0.999), mx(done));
    std::printf("  blocks past 75%% of the period: %d; missed deadlines: %d\n", over75, miss);
    fx->dispatcher(fx, 72, 0, 0, nullptr, 0);
    fx->dispatcher(fx, 12, 0, 0, nullptr, 0);
    fx->dispatcher(fx, 1, 0, 0, nullptr, 0);
    return 0;
}
