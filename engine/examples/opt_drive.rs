//! The engine's audio thread for the mpc-plugin-optimize counting scripts (count.sh / profile.sh
//! with DRIVE_BIN): `opt_drive <k> <blocks>` renders `blocks` blocks of 128 frames, each between
//! the icMark / icEnd markers, with a note held (struck again every half second) as the plugin
//! would; k is ignored. OPT_MODE picks the mode (0 Sing, 1 Play, 2 Speak, 3 Beatbox, default 0);
//! OPT_HITS=1 also taps a drum pad every 8 blocks in Beatbox; CHIMERA_CONTENT names the Content
//! folder (default: the project's). Build static for arm32 (musl, rust-lld) to count under qemu-arm.
use chimera_mpc_engine::*;
use std::ffi::CString;

#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn icMark(b: i32) {
    MARK.store(b, std::sync::atomic::Ordering::Relaxed);
}
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn icEnd(b: i32) {
    END.store(b ^ 0x5a5a, std::sync::atomic::Ordering::SeqCst);
}
static MARK: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static END: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let blocks: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(400);
    let mode: f32 = std::env::var("OPT_MODE").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let hits = std::env::var("OPT_HITS").is_ok_and(|s| s == "1");
    let content = std::env::var("CHIMERA_CONTENT").unwrap_or_else(|_| format!("{}/../Content", env!("CARGO_MANIFEST_DIR")));
    let dir = CString::new(content).unwrap();
    let h = cm_new(44100.0, dir.as_ptr(), std::ptr::null());
    assert!(!h.is_null());
    let mut params = vec![0.0f32; p::COUNT];
    cm_param_defaults(params.as_mut_ptr(), p::COUNT as i32);
    params[p::MODE] = mode;
    let (notes, accents) = ([0.0f32; 16], [0.0f32; 16]);
    let mut buf = [0.0f32; 128];
    let mut block = |params: &[f32], buf: &mut [f32; 128]| {
        cm_set_params(h, params.as_ptr(), p::COUNT as i32);
        cm_step_notes(h, notes.as_ptr(), accents.as_ptr());
        cm_render(h, buf.as_mut_ptr(), 128);
    };
    // the worker plans the lyrics and the speech first. A fixed warm-up, so every run starts from
    // the same state: one block (it sends the worker its request), a wait without rendering
    // (OPT_WAIT s, default 15), then the block that takes the plans
    let wait: u64 = std::env::var("OPT_WAIT").ok().and_then(|s| s.parse().ok()).unwrap_or(15);
    block(&params, &mut buf);
    std::thread::sleep(std::time::Duration::from_secs(wait));
    block(&params, &mut buf);
    let mut extra = 0;
    while cm_lyrics_ready(h) != 1 {
        extra += 1;
        block(&params, &mut buf);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if extra > 0 {
        eprintln!("opt_drive: the plans took {extra} more blocks than the wait: this run is not repeatable (raise OPT_WAIT)");
    }

    let restrike = (44100 / 2 / 128) as usize;
    let mut pitch = 60u8;
    // OPT_DUMP=<file>: every sample rendered after the start, as f32 bytes (to compare builds)
    let mut dump = std::env::var("OPT_DUMP").ok().map(|p| std::fs::File::create(p).unwrap());
    // OPT_RANDOM=1: the articulators (Jaw .. Tip Up) to new random places every 16 blocks (a fixed seed)
    let k_random: usize = std::env::var("OPT_RANDOM").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut seed = 12345u32;
    let mut sum = 0.0f64;
    for b in 0..blocks {
        if b % restrike == 0 {
            cm_note_off(h, pitch as i32);
            pitch = if pitch == 60 { 64 } else { 60 };
            cm_note_on(h, pitch as i32, 100);
        }
        if hits {
            params[p::PAD] = if b % 8 == 0 { 1.0 + (b / 8 % 6) as f32 } else { 0.0 };
        }
        if k_random > 0 && b % 16 == 0 {
            for i in p::JAW..=p::TIP_UP {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                params[i] = (seed >> 8) as f32 / 16777216.0;
            }
        }
        std::hint::black_box(icMark as extern "C" fn(i32))(b as i32);
        block(&params, &mut buf);
        std::hint::black_box(icEnd as extern "C" fn(i32))(b as i32);
        sum += buf.iter().map(|x| (*x as f64).abs()).sum::<f64>();
        if let Some(f) = dump.as_mut() {
            use std::io::Write;
            for x in buf.iter() {
                f.write_all(&x.to_le_bytes()).unwrap();
            }
        }
    }
    println!("mode {mode}: {blocks} blocks, mean |out| {:.5} ({} {})", sum / (blocks * 128) as f64, MARK.load(std::sync::atomic::Ordering::Relaxed), END.load(std::sync::atomic::Ordering::Relaxed));
    cm_free(h);
}
