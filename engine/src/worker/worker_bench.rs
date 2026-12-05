//! Times the worker thread's jobs, one by one, in the thread's own CPU time: what each costs the
//! core it runs on. For the arm32 build on an MPC (the CPU figures that count):
//!
//!   cargo test --release worker_bench -- --ignored --nocapture
//!
//! CHIMERA_CONTENT names the Content folder (default: the project's); WORKER_BENCH_REPS the number
//! of runs of each job (default 5; the dictionary load runs once). Prints min and median, in ms.

use super::*;
use crate::BODY_NAMES;
use std::time::Instant;

#[cfg(unix)]
#[repr(C)]
struct Timespec {
    sec: std::os::raw::c_long,
    nsec: std::os::raw::c_long,
}

#[cfg(unix)]
unsafe extern "C" {
    fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
}

/// This thread's CPU time in ms (CLOCK_THREAD_CPUTIME_ID); elsewhere, wall time.
#[cfg(not(unix))]
fn cpu_ms() -> f64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
}

#[cfg(unix)]
fn cpu_ms() -> f64 {
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: a valid out pointer for a plain libc call
    unsafe { clock_gettime(3, &mut ts) };
    ts.sec as f64 * 1e3 + ts.nsec as f64 * 1e-6
}

fn time<T>(name: &str, reps: usize, mut f: impl FnMut() -> T) -> T {
    let mut cpu = Vec::with_capacity(reps);
    let mut wall = Vec::with_capacity(reps);
    let mut last = None;
    for _ in 0..reps {
        let (c0, w0) = (cpu_ms(), Instant::now());
        let r = std::hint::black_box(f());
        cpu.push(cpu_ms() - c0);
        wall.push(w0.elapsed().as_secs_f64() * 1e3);
        last = Some(r);
    }
    cpu.sort_by(f64::total_cmp);
    wall.sort_by(f64::total_cmp);
    println!("{name:<34} cpu min {:9.2}  med {:9.2}   wall med {:9.2} ms  ({reps} runs)", cpu[0], cpu[reps / 2], wall[reps / 2]);
    last.unwrap()
}

#[test]
#[ignore]
fn worker_bench() {
    let content = std::env::var("CHIMERA_CONTENT").unwrap_or_else(|_| format!("{}/../Content", env!("CARGO_MANIFEST_DIR")));
    let reps: usize = std::env::var("WORKER_BENCH_REPS").ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let quit = AtomicBool::new(false);
    let fs = 44100.0;

    let g2p = time("load dictionary (gunzip + table)", 1, || load_g2p(Some(&content), &quit));
    let gz = std::fs::read(Path::new(&content).join("cmudict.txt.gz")).unwrap();
    let text = time("  gunzip only", reps, || {
        let mut raw = Vec::with_capacity(gz.len() * 4);
        flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut raw).unwrap();
        String::from_utf8(raw).unwrap()
    });
    println!("  dictionary: {} bytes, {} lines", text.len(), text.lines().count());
    time("  table only (load_dict)", reps, || {
        let mut g = EnglishG2P::new();
        g.load_dict(&text);
        g
    });
    time("  dropping a loaded table", reps, || drop(std::hint::black_box({
        let mut g = EnglishG2P::new();
        g.load_dict(&text);
        g
    })));
    let lyrics = lyric_slots(&read_text(Some(&content), "lyrics.txt"));
    let speech = speech_lines(&speech_slots(&read_text(Some(&content), "speech.txt")).iter().map(|l| l.join("\n")).collect::<Vec<_>>());
    println!("lyric slots {}, speech slots {} ({} lines)", lyrics.len(), speech.len(), speech.iter().map(Vec::len).sum::<usize>());

    time("plan lyrics (all slots)", reps, || plan_lyrics(&lyrics, &g2p));
    time("plan speech (pads + lines)", reps, || plan_speech(&speech, &g2p, 1.0, false, &quit));
    time("  consonant pads only (300)", reps, || {
        CONSONANTS.iter().map(|c| PAD_VOWELS.map(|v| BODIES.map(|b| plan_pad(&format!("ˈ{v}{c}{v}"), b, 1.0)))).collect::<Vec<_>>()
    });
    time("  lines only (3 bodies)", reps, || {
        speech.iter().map(|ls| BODIES.map(|b| ls.iter().map(|l| plan_line_spans(&g2p.to_phrases(l), b, 1.0, true)).collect::<Vec<_>>())).collect::<Vec<_>>()
    });
    time("  G2P of the lines", reps, || speech.iter().map(|ls| ls.iter().map(|l| g2p.to_phrases(l)).collect::<Vec<_>>()).collect::<Vec<_>>());
    time("plan speech, IPA on", reps, || plan_speech(&speech, &g2p, 1.0, true, &quit));
    for (b, name) in BODY_NAMES.iter().enumerate() {
        time(&format!("voice {name} (1x)"), reps, || mpc_voice(fs, BODIES[b], false));
    }
    time("voice blend 0.5/0.3 (1x)", reps, || mpc_voice(fs, BodyMix::new(0.5, 0.3), false));
    time("voice male (HQ)", reps, || mpc_voice(fs, BODIES[0], true));
}

/// Ways to hold the dictionary, timed against the HashMap<String, String> CHIMERA builds.
#[test]
#[ignore]
fn dict_bench() {
    use std::collections::HashMap;
    use std::hash::{BuildHasherDefault, Hasher};
    #[derive(Default)]
    struct Fnv(u64);
    impl Hasher for Fnv {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, b: &[u8]) {
            let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
            for &x in b {
                h = (h ^ x as u64).wrapping_mul(0x100_0000_01b3);
            }
            self.0 = h;
        }
    }
    let content = std::env::var("CHIMERA_CONTENT").unwrap_or_else(|_| format!("{}/../Content", env!("CARGO_MANIFEST_DIR")));
    let reps: usize = std::env::var("WORKER_BENCH_REPS").ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let gz = std::fs::read(Path::new(&content).join("cmudict.txt.gz")).unwrap();
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut raw).unwrap();
    let text = String::from_utf8(raw).unwrap();
    let pairs = || text.split('\n').filter_map(|l| l.find('\t').filter(|&t| t > 0).map(|t| (&l[..t], &l[t + 1..])));
    let words: Vec<&str> = pairs().map(|p| p.0).step_by(97).collect();
    let lookup = |name: &str, get: &dyn Fn(&str) -> Option<usize>| time(&format!("    {name}: {} lookups", words.len() * 10), reps, || (0..10).map(|_| words.iter().filter_map(|w| get(w)).sum::<usize>()).sum::<usize>());

    let m = time("as now: HashMap, load + drop", reps, || {
        let mut m = HashMap::new();
        for (k, v) in pairs() {
            m.insert(k.to_string(), v.to_string());
        }
        m
    });
    lookup("as now", &|w| m.get(w).map(|v| v.len()));
    time("with capacity, load + drop", reps, || {
        let mut m = HashMap::with_capacity(130_000);
        for (k, v) in pairs() {
            m.insert(k.to_string(), v.to_string());
        }
        m
    });
    let mf = time("with capacity + FNV, load + drop", reps, || {
        let mut m: HashMap<String, String, BuildHasherDefault<Fnv>> = HashMap::with_capacity_and_hasher(130_000, Default::default());
        for (k, v) in pairs() {
            m.insert(k.to_string(), v.to_string());
        }
        m
    });
    lookup("FNV", &|w| mf.get(w).map(|v| v.len()));
    // one copy of the text, an index sorted by word: (start, key length, value length)
    let (t2, ix) = time("one text + sorted index, load + drop", reps, || {
        let t: String = text.clone();
        let base = t.as_ptr() as usize;
        let mut ix: Vec<(u32, u16, u16)> = Vec::with_capacity(130_000);
        for l in t.split('\n') {
            if let Some(tab) = l.find('\t').filter(|&x| x > 0) {
                ix.push(((l.as_ptr() as usize - base) as u32, tab as u16, (l.len() - tab - 1) as u16));
            }
        }
        ix.sort_unstable_by(|a, b| t.as_bytes()[a.0 as usize..a.0 as usize + a.1 as usize].cmp(&t.as_bytes()[b.0 as usize..b.0 as usize + b.1 as usize]));
        (t, ix)
    });
    let key = |e: &(u32, u16, u16)| &t2.as_bytes()[e.0 as usize..e.0 as usize + e.1 as usize];
    lookup("sorted index", &|w| ix.binary_search_by(|e| key(e).cmp(w.as_bytes())).ok().map(|i| ix[i].2 as usize));
    // the same with an FNV open-addressing table instead of the sort
    let (t3, tab, mask) = time("one text + hash index, load + drop", reps, || {
        let t: String = text.clone();
        let base = t.as_ptr() as usize;
        let mask = (1usize << 18) - 1;
        let mut tab: Vec<(u32, u16, u16)> = vec![(u32::MAX, 0, 0); mask + 1];
        for l in t.split('\n') {
            if let Some(k) = l.find('\t').filter(|&x| x > 0) {
                let mut h = Fnv(0);
                h.write(&l.as_bytes()[..k]);
                let mut i = h.finish() as usize & mask;
                while tab[i].0 != u32::MAX {
                    i = (i + 1) & mask;
                }
                tab[i] = ((l.as_ptr() as usize - base) as u32, k as u16, (l.len() - k - 1) as u16);
            }
        }
        (t, tab, mask)
    });
    lookup("hash index", &|w| {
        let mut h = Fnv(0);
        h.write(w.as_bytes());
        let mut i = h.finish() as usize & mask;
        loop {
            let e = tab[i];
            if e.0 == u32::MAX {
                return None;
            }
            if &t3.as_bytes()[e.0 as usize..e.0 as usize + e.1 as usize] == w.as_bytes() {
                return Some(e.2 as usize);
            }
            i = (i + 1) & mask;
        }
    });
}
