//! The output limiter, with lookahead.
//!
//! CHIMERA's voice limits its own output: a peak above 0.75 sets the limiter's level that very sample,
//! so the sample that brought it is pinned at 0.75 and the next ones drop under the new gain. On a
//! loud sung vowel that is a small corner many times a second, and a sudden louder pulse (a pad pressed
//! hard) pins several samples and steps down by a third of full scale: a crackle. The plugin now runs
//! the voice HEADROOM lower, so its own limiter stays out of the way, and limits here instead: the
//! output is delayed by LOOKAHEAD samples, and the gain glides down to what the loudest sample in
//! that window needs before it arrives (and comes back up as CHIMERA's does: held 25 ms, then a
//! 0.2 s release). Below the ceiling it changes nothing but the level's 9 dB round trip.

/// How much lower the voice runs (-9 dB), made up here.
pub const HEADROOM: f64 = 0.354_813_389_233_575_5;
/// The lookahead (samples): about 0.7 ms at 44.1 kHz.
pub const LOOKAHEAD: usize = 32;
const RING: usize = 64;
/// The samples the gain looks at: the lookahead and the one leaving now.
const WINDOW: usize = LOOKAHEAD + 1;
/// The ceiling, as CHIMERA's limiter.
const CEILING: f32 = 0.75;

pub struct Limiter {
    ring: [f32; RING],
    pos: usize,
    gain: f32,
    hold: usize,
    hold_n: usize,
    attack: f32,
    release: f32,
    // the loudest sample of the last WINDOW, in constant time: the samples come in runs of WINDOW;
    // `after[k]` is the loudest of the finished run from its k on, `front` of the run so far
    run: [f32; WINDOW],
    after: [f32; WINDOW + 1],
    front: f32,
    at: usize,
}

impl Limiter {
    pub fn new(fs: f64) -> Limiter {
        Limiter {
            ring: [0.0; RING],
            pos: 0,
            gain: 1.0,
            hold: 0,
            hold_n: (0.025 * fs).round() as usize,
            // the gain reaches 98 % of the way down within the lookahead
            attack: 1.0 - (-4.0 / LOOKAHEAD as f32).exp(),
            release: 1.0 - (-1.0 / (0.2 * fs) as f32).exp(),
            run: [0.0; WINDOW],
            after: [0.0; WINDOW + 1],
            front: 0.0,
            at: 0,
        }
    }

    /// The loudest of the last WINDOW samples, `a` (a magnitude) the newest.
    #[inline(always)]
    fn loudest(&mut self, a: f32) -> f32 {
        let k = self.at;
        self.run[k] = a;
        if a > self.front {
            self.front = a;
        }
        // this run's samples so far, and the finished run's that are still in the window
        let old = self.after[k + 1];
        let peak = if old > self.front { old } else { self.front };
        self.at = k + 1;
        if self.at == WINDOW {
            let mut m = 0.0f32;
            for j in (0..WINDOW).rev() {
                if self.run[j] > m {
                    m = self.run[j];
                }
                self.after[j] = m;
            }
            self.front = 0.0;
            self.at = 0;
        }
        peak
    }

    pub fn process(&mut self, out: &mut [f32]) {
        let makeup = (1.0 / HEADROOM) as f32;
        for s in out.iter_mut() {
            let x = *s * makeup;
            self.ring[self.pos & (RING - 1)] = x;
            // the gain the loudest sample in the lookahead (and the one leaving now) needs
            let peak = self.loudest(x.abs());
            let want = if peak > CEILING { CEILING / peak } else { 1.0 };
            if want < self.gain {
                self.gain += (want - self.gain) * self.attack;
                self.hold = self.hold_n;
            } else if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.gain += (want - self.gain) * self.release;
            }
            let y = self.ring[self.pos.wrapping_sub(LOOKAHEAD) & (RING - 1)] * self.gain;
            // what the glide has not quite caught (a few per cent at most): a soft knee, as CHIMERA's
            let a = y.abs();
            *s = if a > 0.85 { y.signum() * (0.85 + 0.15 * ((a - 0.85) / 0.15).tanh()) } else { y };
            self.pos = self.pos.wrapping_add(1);
        }
    }
}
