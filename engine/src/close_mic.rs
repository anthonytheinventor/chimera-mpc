// From CHIMERA's plugin (crates/chimera-plugin/src/close_mic.rs, MIT, Jameson Hodge), unchanged.
//! The website's close-mic chain (a low shelf, a presence peak, a fast compressor, make-up gain),
//! which there is Web Audio nodes, in Rust for the audio thread. Close to the browser's, not identical:
//! its `DynamicsCompressorNode` has its own knee curve and pre-delay. Allocation-free, per sample.
//!
//! Without that pre-delay the compressor reacts after a hit's first peak, and the make-up gain took
//! peaks to +5 dBFS (a host's bounce at 0 dB Gain clipped). So the chain ends in a peak limiter. Below its
//! ceiling it does nothing, except for the 50 ms or so after a peak it turned down, while it lets go.

use chimera::math::{cos, exp, ln, pow, sin, sqrt};

const TWO_PI: f64 = core::f64::consts::TAU;

const SHELF_HZ: f64 = 120.0;
const SHELF_DB: f64 = 9.0;
const PEAK_HZ: f64 = 3500.0;
const PEAK_Q: f64 = 0.8;
const PEAK_DB: f64 = 3.0;
const THRESHOLD_DB: f64 = -28.0;
const KNEE_DB: f64 = 8.0;
const RATIO: f64 = 5.0;
const ATTACK: f64 = 0.002;
const RELEASE: f64 = 0.12;
/// The website's make-up gain (2.2) and what `DynamicsCompressorNode` adds by itself for these settings
/// (about 12 dB): how much a full-scale peak is turned down, to the power 0.6.
const MAKEUP: f64 = 2.2 * 4.07;
/// The limiter's ceiling: -1 dBFS.
const CEILING: f64 = 0.891;
/// How fast the limiter lets go after a peak (s).
const LIMIT_RELEASE: f64 = 0.05;

/// A biquad in transposed direct form II.
#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn normalised(b: [f64; 3], a: [f64; 3]) -> Biquad {
        Biquad { b0: b[0] / a[0], b1: b[1] / a[0], b2: b[2] / a[0], a1: a[1] / a[0], a2: a[2] / a[0], z1: 0.0, z2: 0.0 }
    }

    /// As Web Audio's `lowshelf` (shelf slope 1).
    fn low_shelf(fs: f64, hz: f64, db: f64) -> Biquad {
        let a = pow(10.0, db / 40.0);
        let w = TWO_PI * hz / fs;
        let (c, alpha) = (cos(w), sin(w) / 2.0 * sqrt(2.0));
        let k = 2.0 * sqrt(a) * alpha;
        Biquad::normalised(
            [a * ((a + 1.0) - (a - 1.0) * c + k), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - k)],
            [(a + 1.0) + (a - 1.0) * c + k, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - k],
        )
    }

    /// As Web Audio's `peaking`.
    fn peaking(fs: f64, hz: f64, q: f64, db: f64) -> Biquad {
        let a = pow(10.0, db / 40.0);
        let w = TWO_PI * hz / fs;
        let (c, alpha) = (cos(w), sin(w) / (2.0 * q));
        Biquad::normalised([1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a])
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// How far to turn a level down (dB, at most 0), with a soft knee.
#[inline]
fn reduction_db(level_db: f64) -> f64 {
    let over = level_db - THRESHOLD_DB;
    let slope = 1.0 / RATIO - 1.0;
    if 2.0 * over <= -KNEE_DB {
        0.0
    } else if 2.0 * over >= KNEE_DB {
        slope * over
    } else {
        slope * (over + KNEE_DB / 2.0) * (over + KNEE_DB / 2.0) / (2.0 * KNEE_DB)
    }
}

/// 10^y: libm's `pow` with the steps that only depend on the base done beforehand (its log2 as T1 +
/// T2), so the result is `pow(10.0, y)` to the bit.
#[inline]
fn pow10(y: f64) -> f64 {
    const T1: f64 = f64::from_bits(0x400a934f00000000);
    const T2: f64 = f64::from_bits(0x3e72f346e2bf9206);
    const LG2: f64 = 6.93147180559945286227e-01;
    const LG2_H: f64 = 6.93147182464599609375e-01;
    const LG2_L: f64 = -1.90465429995776804525e-09;
    const P1: f64 = 1.66666666666666019037e-01;
    const P2: f64 = -2.77777777770155933842e-03;
    const P3: f64 = 6.61375632143793436117e-05;
    const P4: f64 = -1.65339022054652515390e-06;
    const P5: f64 = 4.13813679705723846039e-08;
    let high = |x: f64| f64::from_bits(x.to_bits() & 0xffff_ffff_0000_0000);
    if y == 0.0 {
        return 1.0;
    }
    if y.to_bits() as u32 == 0 || !(y.abs() < 300.0) {
        return pow(10.0, y); // libm's special cases are among these
    }
    let y1 = high(y);
    let p_l = (y - y1) * T1 + y * T2;
    let mut p_h = y1 * T1;
    // 2^(p_h + p_l): the nearest whole number n apart
    let j = ((p_l + p_h).to_bits() >> 32) as i32;
    let i = j & 0x7fff_ffff;
    let mut n = 0;
    if i > 0x3fe0_0000 {
        let k = (i >> 20) - 0x3ff;
        n = j + (0x0010_0000 >> (k + 1));
        let k = ((n & 0x7fff_ffff) >> 20) - 0x3ff;
        p_h -= f64::from_bits(((n & !(0x000f_ffff >> k)) as u32 as u64) << 32);
        n = ((n & 0x000f_ffff) | 0x0010_0000) >> (20 - k);
        if j < 0 {
            n = -n;
        }
    }
    let t = high(p_l + p_h);
    let u = t * LG2_H;
    let v = (p_l - (t - p_h)) * LG2 + t * LG2_L;
    let z = u + v;
    let w = v - (z - u);
    let t = z * z;
    let t1 = z - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    let r = (z * t1) / (t1 - 2.0) - (w + z * w);
    let z = 1.0 - (r - z);
    f64::from_bits(z.to_bits().wrapping_add((n as i64 as u64) << 52))
}

#[derive(Clone, Debug)]
pub struct CloseMic {
    shelf: Biquad,
    peak: Biquad,
    attack: f64,
    release: f64,
    /// the reduction now (dB, at most 0)
    reduction: f64,
    limit_release: f64,
    /// the limiter's gain now (at most 1)
    limit: f64,
}

/// A level just under the knee (-32.007 dB): nothing from here down is turned down.
const UNDER_KNEE: f64 = 0.0251;
const DB_PER_NEPER: f64 = 8.685889638065037;

impl CloseMic {
    pub fn new(fs: f64) -> CloseMic {
        CloseMic {
            shelf: Biquad::low_shelf(fs, SHELF_HZ, SHELF_DB),
            peak: Biquad::peaking(fs, PEAK_HZ, PEAK_Q, PEAK_DB),
            attack: exp(-1.0 / (ATTACK * fs)),
            release: exp(-1.0 / (RELEASE * fs)),
            reduction: 0.0,
            limit_release: exp(-1.0 / (LIMIT_RELEASE * fs)),
            limit: 1.0,
        }
    }

    pub fn process(&mut self, out: &mut [f32]) {
        for s in out.iter_mut() {
            let x = self.peak.process(self.shelf.process(*s as f64));
            let level = x.abs();
            // (far enough under the knee the level in dB isn't needed)
            let want = if level < UNDER_KNEE { 0.0 } else { reduction_db(DB_PER_NEPER * ln(level)) };
            // turning down is the attack, coming back up the release
            let k = if want < self.reduction { self.attack } else { self.release };
            self.reduction = want + k * (self.reduction - want);
            let y = x * pow10(self.reduction / 20.0) * MAKEUP;
            // a peak over the ceiling is turned down at once, then the gain comes back up
            self.limit = 1.0 - self.limit_release * (1.0 - self.limit);
            if y.abs() * self.limit > CEILING {
                self.limit = CEILING / y.abs();
            }
            *s = (y * self.limit) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pow10_is_pow() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as f64 / (1u64 << 53) as f64
        };
        for n in 0..20_000_000u32 {
            let scale = [2.0, 0.01, 1e-9, 1e-300, 320.0, 40.0][n as usize % 6];
            let y = (next() * 2.0 - 1.5) * scale;
            assert_eq!(pow10(y).to_bits(), pow(10.0, y).to_bits(), "{y}");
        }
        for y in [0.0, -0.0, 0.5, 1.0, 2.0, -1.0, -0.5, 3.0, -300.0, 1e9, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MIN_POSITIVE] {
            assert_eq!(pow10(y).to_bits(), pow(10.0, y).to_bits(), "{y}");
        }
    }

    #[test]
    fn nothing_is_turned_down_under_the_knee() {
        let mut level = UNDER_KNEE;
        while level > 1e-6 {
            assert_eq!(reduction_db(DB_PER_NEPER * ln(level)).to_bits(), 0.0f64.to_bits());
            level *= 0.99999;
        }
    }
}
