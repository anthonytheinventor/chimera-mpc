//! GPU Face on the GPU only: the desktop CHIMERA's anatomy view (src/ui/render/anatomy.ts,
//! expression.ts, readouts.ts, mouthWords.ts upstream), drawn into the same draw list as live.rs.
//! The CPU drawing (Raster) keeps the skin's look (live.rs draw_plain); this is used only when
//! the plugin draws on the GPU (cm_live_new_rich).
//!
//! Over the skin's head it adds what the desktop view has:
//!   * the whole head, as the desktop frames it (facing left here, the readouts in front of it);
//!   * the voice's own body (the tract scaled for female, child or a blend);
//!   * the eye's lids and brow, blinks, the gaze wandering, the brow following the pitch, the eyes
//!     closing on a long high note; the cheeks puffing with the air held behind the lips; the 3D
//!     head nodding, swaying and wobbling with the vibrato;
//!   * the airway's cross-section lines lit by the sound pressure there (amber heat), airflow
//!     streaks moving at the local particle speed, turbulence sparks at the noise source, and the
//!     tongue, jaw and lips' afterglow;
//!   * the calipers at the narrowest point of the airway;
//!   * the readouts (formants, the mode's info lines, PLAY's four slots) and the words at the mouth.
//! What the audio thread knows (the airway's telemetry, what is being said) comes through the
//! snapshot (live.rs Snapshot, Tele, Said); everything else runs on the drawing thread.

use crate::live::{CLIPPED, Cmd, FILL, HOT, LINE, Live, POINT_ALPHA, TEXT, View};
use crate::live3d::{Anatomy3D, Camera3, FOV_DEG, Face3, Gaze3, Lines3, View3};
use crate::live_font::{ADVANCE, RENDER};
use chimera::anatomy::geom::{Vec2, v};
use chimera::anatomy::human::{BODY_MALE, HumanArtic, HumanBody, HumanFrame};
use chimera::voice::human_voice::VoiceTelemetry;
use std::sync::atomic::{AtomicU32, Ordering};

// ---- what the audio thread publishes ------------------------------------------------------------
/// tract nodes kept (pharynx + oral; more are cut off)
pub const MAXN: usize = 96;
const SCALARS: usize = 12;
pub const TELE_SLOTS: usize = SCALARS + 3 * MAXN;

/// The airway's telemetry, as the desktop's TelemetryMessage has it (the parts the face uses).
#[derive(Clone, Copy)]
pub struct Tele {
    /// the host's sample rate (the formants' airway is built for it)
    pub fs: f64,
    pub f0: f64,
    pub voicing: f64,
    pub gate: f64,
    pub out_rms: f64,
    /// cmH2O
    pub p_lung: f64,
    pub noise_level: f64,
    /// where the loudest noise source is (cm from the glottis), -1 none
    pub noise_s: f64,
    pub ph_len: f64,
    pub or_len: f64,
    pub n_ph: usize,
    pub n_or: usize,
    /// per node: pressure RMS (dyn/cm2), mean flow (cm3/s), area (cm2)
    pub pressure: [f32; MAXN],
    pub flow: [f32; MAXN],
    pub area: [f32; MAXN],
}

impl Default for Tele {
    fn default() -> Self {
        Tele { fs: 0.0, f0: 0.0, voicing: 0.0, gate: 0.0, out_rms: 0.0, p_lung: 0.0, noise_level: 0.0, noise_s: -1.0, ph_len: 0.0, or_len: 0.0, n_ph: 0, n_or: 0, pressure: [0.0; MAXN], flow: [0.0; MAXN], area: [0.0; MAXN] }
    }
}

impl Tele {
    /// The audio thread: a telemetry snapshot and where its noise source is. Allocates nothing.
    pub fn from_voice(t: &VoiceTelemetry, airway: &chimera::voice::human_airway::HumanAirway, fs: f64) -> Tele {
        let mut o = Tele { fs, f0: t.f0, voicing: t.voicing, gate: t.gate, out_rms: t.out_rms, p_lung: t.p_lung, noise_level: t.noise_level, ph_len: t.ph_len, or_len: t.or_len, ..Default::default() };
        let n_ph = t.ph_areas.len().min(MAXN);
        let n_or = t.or_areas.len().min(MAXN - n_ph);
        o.n_ph = n_ph;
        o.n_or = n_or;
        for k in 0..n_ph {
            o.area[k] = t.ph_areas[k];
        }
        for k in 0..n_or {
            o.area[n_ph + k] = t.or_areas[k];
        }
        // the telemetry's node arrays run pharynx then oral, as the areas
        let full_ph = t.ph_areas.len();
        for k in 0..n_ph + n_or {
            let src = if k < n_ph { k } else { full_ph + (k - n_ph) };
            o.pressure[k] = t.pressure_rms.get(src).copied().unwrap_or(0.0);
            o.flow[k] = t.flow.get(src).copied().unwrap_or(0.0);
        }
        // the desktop's VoiceModel.branchS
        let b = t.noise_node;
        o.noise_s = -1.0;
        if b >= 0 {
            let b = b as usize;
            let (ph, or) = (airway.pharynx, airway.oral);
            if b >= ph.branch_base && b + 1 < ph.branch_base + ph.n {
                o.noise_s = (b - ph.branch_base + 1) as f64 / ph.n as f64 * t.ph_len;
            } else if b >= or.branch_base && b + 1 < or.branch_base + or.n {
                o.noise_s = t.ph_len + (b - or.branch_base + 1) as f64 / or.n as f64 * t.or_len;
            } else if b == airway.glottis_port {
                o.noise_s = 0.2;
            }
        }
        o
    }

    pub(crate) fn store(&self, a: &[AtomicU32]) {
        let s = [self.fs, self.f0, self.voicing, self.gate, self.out_rms, self.p_lung, self.noise_level, self.noise_s, self.ph_len, self.or_len, self.n_ph as f64, self.n_or as f64];
        for (i, x) in s.iter().enumerate() {
            a[i].store((*x as f32).to_bits(), Ordering::Relaxed);
        }
        for k in 0..MAXN {
            a[SCALARS + k].store(self.pressure[k].to_bits(), Ordering::Relaxed);
            a[SCALARS + MAXN + k].store(self.flow[k].to_bits(), Ordering::Relaxed);
            a[SCALARS + 2 * MAXN + k].store(self.area[k].to_bits(), Ordering::Relaxed);
        }
    }

    pub(crate) fn load(&mut self, a: &[AtomicU32]) {
        let g = |i: usize| f32::from_bits(a[i].load(Ordering::Relaxed)) as f64;
        self.fs = g(0);
        self.f0 = g(1);
        self.voicing = g(2);
        self.gate = g(3);
        self.out_rms = g(4);
        self.p_lung = g(5);
        self.noise_level = g(6);
        self.noise_s = g(7);
        self.ph_len = g(8);
        self.or_len = g(9);
        self.n_ph = (g(10).max(0.0) as usize).min(MAXN);
        self.n_or = (g(11).max(0.0) as usize).min(MAXN - self.n_ph);
        for k in 0..MAXN {
            self.pressure[k] = f32::from_bits(a[SCALARS + k].load(Ordering::Relaxed));
            self.flow[k] = f32::from_bits(a[SCALARS + MAXN + k].load(Ordering::Relaxed));
            self.area[k] = f32::from_bits(a[SCALARS + 2 * MAXN + k].load(Ordering::Relaxed));
        }
    }
}

pub const WORD_BYTES: usize = 48;
pub const SOUND_BYTES: usize = 16;

/// What is being said now, the mode, and the body (the audio thread writes it under a try_lock).
#[derive(Clone, Copy)]
pub struct Said {
    pub mode: i32,
    /// the syllable sung or the word spoken at the mouth now; the key moves with each new one
    pub word: [u8; WORD_BYTES],
    pub word_len: usize,
    pub word_key: u32,
    pub has_word: bool,
    /// Speak: the sound (IPA) being made now
    pub sound: [u8; SOUND_BYTES],
    pub sound_len: usize,
    pub body: HumanBody,
    /// the beat step under the playhead, -1 while the beat is stopped
    pub beat_step: i32,
}

impl Default for Said {
    fn default() -> Self {
        Said { mode: 0, word: [0; WORD_BYTES], word_len: 0, word_key: 0, has_word: false, sound: [0; SOUND_BYTES], sound_len: 0, body: BODY_MALE, beat_step: -1 }
    }
}

/// `s` into `buf`, cut at a character boundary; its length
pub fn fit(s: &str, buf: &mut [u8]) -> usize {
    let mut n = s.len().min(buf.len());
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    buf[..n].copy_from_slice(&s.as_bytes()[..n]);
    n
}

impl Said {
    pub fn word(&self) -> Option<&str> {
        if !self.has_word {
            return None;
        }
        std::str::from_utf8(&self.word[..self.word_len]).ok()
    }
    pub fn sound(&self) -> Option<&str> {
        if self.sound_len == 0 {
            return None;
        }
        std::str::from_utf8(&self.sound[..self.sound_len]).ok()
    }
}

// ---- colors (src/ui/colors.ts) ----------------------------------------------------------------------
type Rgb = (u8, u8, u8);
const BLUE: Rgb = (0x4f, 0xb6, 0xf2);
const BLUE_MID: Rgb = (0x34, 0x87, 0xc4);
const BLUE_DIM: Rgb = (0x1f, 0x5f, 0x8c);
const GREEN: Rgb = (0x5b, 0xe3, 0x81);
const RED: Rgb = (0xff, 0x5d, 0x40);
const PINK: Rgb = (0xff, 0x73, 0xcf);
const WHITE: Rgb = (0xee, 0xf6, 0xf8);
const AMBER: Rgb = (0xff, 0xb3, 0x40);
const TEXT_SECONDARY: Rgb = (0xe2, 0xf5, 0xfc);
const TEXT_LABEL: Rgb = (0xa9, 0xdc, 0xf8);
const STREAK: Rgb = (0xff, 0xe2, 0xa8);
const SPARK: Rgb = (0xf4, 0xfb, 0xff);
const HEAT: [(f64, Rgb); 5] = [(0.0, (0x3a, 0x24, 0x08)), (0.35, (0xc9, 0x82, 0x2a)), (0.6, (0xff, 0xb3, 0x40)), (0.82, (0xff, 0xe3, 0x9a)), (1.0, (0xff, 0xf8, 0xec))];

fn mix(a: Rgb, b: Rgb, u: f64) -> Rgb {
    let ch = |x: u8, y: u8| (x as f64 * (1.0 - u) + y as f64 * u).round() as u8;
    (ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

/// sound level 0..1: dim amber, amber, pale yellow, white
fn heat(level: f64) -> Rgb {
    let v = level.clamp(0.0, 1.0);
    for i in 1..HEAT.len() {
        if v <= HEAT[i].0 {
            return mix(HEAT[i - 1].1, HEAT[i].1, (v - HEAT[i - 1].0) / (HEAT[i].0 - HEAT[i - 1].0));
        }
    }
    HEAT[HEAT.len() - 1].1
}

/// pressure RMS (dyn/cm2) to 0..1 on a log scale
fn pressure_level(rms: f64) -> f64 {
    if rms.is_nan() || rms <= 0.0 {
        return 0.0;
    }
    let (lo, hi) = (40f64.log10(), 4000f64.log10());
    ((rms.log10() - lo) / (hi - lo)).clamp(0.0, 1.0)
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// one step of x toward target with time constant tau (s)
fn follow(x: f64, target: f64, tau: f64, dt: f64) -> f64 {
    x + (target - x) * (1.0 - (-dt / tau).exp())
}

/// a small random-number generator (the drawing's own; the desktop uses Math.random)
struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x as f64 / 4294967296.0
    }
}

// ---- the face's expression (expression.ts) --------------------------------------------------------
const CM_H2O: f64 = 980.665;

/// A damped spring: it overshoots a little, which is what makes cheeks and heads jiggle.
struct Spring {
    x: f64,
    v: f64,
    hz: f64,
    damping: f64,
}
impl Spring {
    fn step(&mut self, target: f64, dt: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * self.hz;
        let n = (dt / 0.008).ceil().max(1.0) as usize;
        let h = dt / n as f64;
        for _ in 0..n {
            self.v += (w * w * (target - self.x) - 2.0 * self.damping * w * self.v) * h;
            self.x += self.v * h;
        }
        self.x
    }
}

struct Expression {
    /// cheeks: 0 at rest, 1 fully puffed
    puff: f64,
    /// brows: +1 raised, -1 lowered and knit
    brow: f64,
    /// eyelids: 0 open, 1 shut
    lid: f64,
    /// extra gaze pitch (radians up): the eyes roll up on high notes
    look_up: f64,
    /// the 3D head: chin up (+) or down, radians
    nod: f64,
    /// the 3D head: tilted towards its right shoulder (+), radians
    tilt: f64,
    clock: f64,
    cheeks: Spring,
    nod_spring: Spring,
    tilt_spring: Spring,
    reference: f64,
    fast: f64,
    held: f64,
    hold: f64,
    next_blink: f64,
    blink_at: f64,
    second_blink: bool,
    last_step: i32,
}

impl Expression {
    fn new(rng: &mut Rng) -> Expression {
        Expression {
            puff: 0.0,
            brow: 0.0,
            lid: 0.0,
            look_up: 0.0,
            nod: 0.0,
            tilt: 0.0,
            clock: 0.0,
            cheeks: Spring { x: 0.0, v: 0.0, hz: 6.5, damping: 0.32 },
            nod_spring: Spring { x: 0.0, v: 0.0, hz: 2.4, damping: 0.42 },
            tilt_spring: Spring { x: 0.0, v: 0.0, hz: 3.2, damping: 0.3 },
            reference: f64::NAN,
            fast: f64::NAN,
            held: 0.0,
            hold: 0.0,
            next_blink: 1.5 + rng.next() * 2.0,
            blink_at: -1.0,
            second_blink: false,
            last_step: -1,
        }
    }

    /// `step`: the beat step under the playhead (-1 stopped); dt: the real time since the last update (s)
    fn update(&mut self, t: Option<&Tele>, step: i32, dt: f64, rng: &mut Rng) {
        self.clock += dt;
        // (the voice runs limiter::HEADROOM lower than CHIMERA's own; the plugin's limiter makes it up)
        let voiced = t.is_some_and(|t| t.voicing > 0.45 && t.gate > 0.3 && t.f0 > 30.0 && t.out_rms > 0.004 * crate::limiter::HEADROOM);
        // cheeks: the pressure in the mouth just behind the lips
        let puff_to = t.map_or(0.0, |t| smooth(1.5, 7.0, mouth_pressure(t)));
        self.puff = self.cheeks.step(puff_to, dt).clamp(-0.35, 1.25);
        // brows follow the pitch above or below where it has been lately
        let (mut dev, mut wobble) = (0.0, 0.0);
        if voiced {
            let l = t.unwrap().f0.log2();
            if !self.reference.is_finite() || (12.0 * (l - self.reference)).abs() > 14.0 {
                self.reference = l;
                self.fast = l;
            }
            self.reference = follow(self.reference, l, 5.0, dt);
            if (12.0 * (l - self.fast)).abs() > 2.5 {
                self.fast = l;
                self.held = 0.0;
            }
            self.fast = follow(self.fast, l, 0.35, dt);
            self.held += dt;
            dev = 12.0 * (l - self.reference);
            wobble = 12.0 * (l - self.fast);
        } else {
            self.held = 0.0;
        }
        let brow_to = if voiced { (dev / 6.0).clamp(-0.7, 1.0) } else { 0.0 };
        self.brow = follow(self.brow, brow_to, if voiced { 0.12 } else { 0.45 }, dt);
        self.look_up = 0.32 * self.brow.max(0.0);
        // a long high note closes the eyes; blinks in between
        let hold_to = if voiced { 0.92 * smooth(0.9, 1.9, self.held) * smooth(0.15, 0.55, self.brow) } else { 0.0 };
        self.hold = follow(self.hold, hold_to, if hold_to > self.hold { 0.35 } else { 0.08 }, dt);
        if self.clock >= self.next_blink && self.hold < 0.2 {
            self.blink_at = self.clock;
            self.second_blink = !self.second_blink && rng.next() < 0.18;
            self.next_blink = self.clock + if self.second_blink { 0.28 } else { 2.0 + rng.next() * 4.5 };
        }
        let b = (self.clock - self.blink_at) / 0.17;
        let blink = if self.blink_at >= 0.0 && b < 1.0 { (std::f64::consts::PI * b).sin().max(0.0).powf(0.7) } else { 0.0 };
        self.lid = blink.max(self.hold);
        // the 3D head: chin up for high notes, a nod on the beat, a sway on a long note, the
        // vibrato's wobble. A nod for each beat (four steps) the sequencer passed since the last
        // frame, the bar's first the hardest; a frame that skips the beat's own step still nods once
        if step >= 0 && self.last_step >= 0 && step != self.last_step {
            let wrapped = step < self.last_step;
            if wrapped || step / 4 != self.last_step / 4 {
                self.nod_spring.v -= if wrapped || step / 16 != self.last_step / 16 { 1.3 } else { 0.8 };
            }
        }
        self.last_step = step;
        self.nod = self.nod_spring.step(0.13 * self.brow, dt);
        let sway = smooth(0.6, 2.0, self.held) * 0.07 * (self.clock * 1.7).sin();
        self.tilt = self.tilt_spring.step(sway + 0.05 * wobble.clamp(-1.5, 1.5), dt);
    }
}

/// cmH2O in the mouth just behind the lips (a node about a centimeter in from the oral tube's end)
fn mouth_pressure(t: &Tele) -> f64 {
    let n = t.n_ph + t.n_or;
    if n < 3 {
        return 0.0;
    }
    let i = n - 3;
    if i >= t.n_ph { t.pressure[i] as f64 / CM_H2O } else { 0.0 }
}

/// Where the eye looks: still for a few seconds, then a dart somewhere new (profile.ts Gaze).
struct Gaze {
    pitch: f64,
    yaw: f64,
    to_pitch: f64,
    to_yaw: f64,
    next: f64,
}
impl Gaze {
    fn update(&mut self, clock: f64, dt: f64, rng: &mut Rng) {
        if clock >= self.next {
            let centre = rng.next() < 0.35;
            self.to_pitch = if centre { 0.0 } else { (rng.next() * 2.0 - 1.0) * 0.55 };
            self.to_yaw = if centre { 0.0 } else { (rng.next() * 2.0 - 1.0) * 0.9 };
            self.next = clock + 1.2 + rng.next() * 3.5;
        }
        let ease = 1.0 - (-dt * 28.0).exp();
        self.pitch += (self.to_pitch - self.pitch) * ease;
        self.yaw += (self.to_yaw - self.yaw) * ease;
    }
}

struct Particle {
    s: f64,
    u: f64,
    life: f64,
    px: f64,
    py: f64,
}

/// what the tongue, jaw and lips looked like a moment ago (screen px)
struct Echo {
    t: f64,
    tongue: Vec<(f32, f32)>,
    jaw: Vec<(f32, f32)>,
    upper: Vec<(f32, f32)>,
    lower: Vec<(f32, f32)>,
}
const ECHO_AGES: [f64; 3] = [0.09, 0.06, 0.03];

/// a word at the mouth and when it started to fly off
struct TrailEntry {
    key: u32,
    text: String,
    left: Option<f64>,
}
const FADE: f64 = 0.45;

// ---- the frame ----------------------------------------------------------------------------------
/// the whole head in body cm (anatomy.ts HEAD: profile.ts's VIEW, the crown and the back of the skull in)
const HEAD_X0: f64 = -9.4;
const HEAD_X1: f64 = 10.25;
const HEAD_Y0: f64 = -4.55;
const HEAD_Y1: f64 = 23.5;
const LABEL_MIN: f32 = 11.0;

/// The desktop's wide layout (anatomy.ts resize), facing left: the head at the box's right edge,
/// the readouts' room in front of it.
pub fn rich_view(w: f64, h: f64) -> View {
    let (pad_x, pad_t, pad_b) = (12.0, 10.0, 8.0);
    let scale = ((w - 2.0 * pad_x) / (HEAD_X1 - HEAD_X0)).min((h - pad_t - pad_b) / (HEAD_Y1 - HEAD_Y0)).max(1.0);
    let spare = w - 2.0 * pad_x - (HEAD_X1 - HEAD_X0) * scale;
    let ox = pad_x + (spare / 2.0).min((spare - 220.0).max(0.0)) - HEAD_X0 * scale;
    let oy = pad_t + ((h - pad_t - pad_b - (HEAD_Y1 - HEAD_Y0) * scale) / 2.0).max(0.0) + HEAD_Y1 * scale;
    View { scale, x0: -ox / scale, y1: oy / scale, box_w: w, mirror: true }
}

/// The skin's pages with a head (make_skin.py marks each in its canvas; live_face.h reads it).
pub const PAGE_SING: i32 = 1;
pub const PAGE_PLAY: i32 = 2;
pub const PAGE_SPEAK: i32 = 3;
pub const PAGE_BODY: i32 = 6;
const MODE_SING: i32 = 0;
const MODE_PLAY: i32 = 1;
const MODE_SPEAK: i32 = 2;
const MODE_BEATBOX: i32 = 3;

pub struct Rich {
    w: f64,
    h: f64,
    /// the static picture must be built again (the body changed)
    pub static_dirty: bool,
    pub page: i32,
    tele: Tele,
    have_tele: bool,
    tele_seen: u32,
    said: Said,
    body_name: &'static str,
    body_scale: f64,
    clock: f64,
    last_now: Option<f64>,
    dt: f64,
    rng: Rng,
    face: Expression,
    gaze: Gaze,
    particles: Vec<Particle>,
    spark_seed: u64,
    echoes: Vec<Echo>,
    last_echo: f64,
    trail: Vec<TrailEntry>,
    /// formants: the airway for this body and sample rate, the articulation last measured
    airway: Option<chimera::voice::human_airway::HumanAirway>,
    airway_for: (f64, f64),
    formants: Vec<f64>,
    formant_key: Option<[i32; 17]>,
    frames: u32,
    last_hash: u64,
    /// this build's moving parts, while drawing (the head's handles, the lips' place)
    lips_px: (f32, f32),
    /// GPU Face's 3D head (the plugin's 3D switch) and its turn (degrees from the side view)
    pub(crate) three_d: bool,
    turn: f32,
    head3d: Anatomy3D,
    lines3: Lines3,
    /// the info lines as last written, and when (their numbers move 4 times a second: the
    /// desktop writes them every frame, but each picture that changes costs the MPC a frame)
    info: Vec<String>,
    info_at: f64,
    info_for: (i32, i32, u32, bool),
}

impl Rich {
    pub fn new(w: f64, h: f64) -> Rich {
        let mut rng = Rng(0x9e37_79b9);
        let face = Expression::new(&mut rng);
        let particles = (0..170).map(|_| Particle { s: rng.next() * 17.0, u: rng.next() * 2.0 - 1.0, life: rng.next(), px: f64::NAN, py: f64::NAN }).collect();
        Rich {
            w,
            h,
            static_dirty: false,
            page: 0,
            tele: Tele::default(),
            have_tele: false,
            tele_seen: 0,
            said: Said::default(),
            body_name: BODY_MALE.name,
            body_scale: BODY_MALE.scale,
            clock: 0.0,
            last_now: None,
            dt: 0.0,
            rng,
            face,
            gaze: Gaze { pitch: 0.0, yaw: 0.0, to_pitch: 0.0, to_yaw: 0.0, next: 2.0 },
            particles,
            spark_seed: 1,
            echoes: Vec::new(),
            last_echo: -1.0,
            trail: Vec::new(),
            airway: None,
            airway_for: (0.0, 0.0),
            formants: Vec::new(),
            formant_key: None,
            frames: 0,
            last_hash: 0,
            lips_px: (0.0, 0.0),
            three_d: false,
            turn: 35.0,
            head3d: Anatomy3D::new(),
            lines3: Lines3::new(),
            info: Vec::new(),
            info_at: f64::NEG_INFINITY,
            info_for: (-1, -1, 0, false),
        }
    }
}

fn advance(cp: u32) -> f32 {
    match ADVANCE.binary_search_by_key(&cp, |e| e.0) {
        Ok(i) => ADVANCE[i].1,
        Err(_) => RENDER * 0.5,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Center,
    Right,
}

/// label() as vector.ts has it: at least LABEL_MIN, tight tracking under 20 px, never a line color
#[derive(Clone, Copy)]
struct Lab {
    size: f32,
    color: Rgb,
    align: Align,
    ls: f32,
    alpha: f32,
}
impl Lab {
    fn new(size: f32, color: Rgb) -> Lab {
        Lab { size, color, align: Align::Left, ls: 0.06, alpha: 1.0 }
    }
    fn size(&self) -> f32 {
        self.size.max(LABEL_MIN)
    }
    fn tracking(&self) -> f32 {
        let s = self.size();
        self.ls.min(if s < 20.0 { 0.1 } else { f32::INFINITY }) * s
    }
    fn color(&self) -> Rgb {
        if self.color == BLUE_DIM || self.color == BLUE_MID { TEXT_LABEL } else { self.color }
    }
}

fn text_width(s: &str, size: f32, track: f32) -> f32 {
    s.chars().map(|c| advance(c as u32) * size / RENDER + track).sum()
}

/// FNV-1a over 32-bit words (only to tell whether the list changed: a word at a time is a quarter
/// of the work of a byte at a time)
fn fnv(h: &mut u64, words: &[u32]) {
    for w in words {
        *h ^= *w as u64;
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

impl Live {
    // ---- drawing helpers in screen px ------------------------------------------------------------------
    fn emit_px(&mut self, kind: u8, pts: &[(f32, f32)], c: Rgb, w: f32, o: f32, closed: bool) {
        if !self.is_moving() || pts.len() < 2 || o <= 0.0 {
            return;
        }
        let first = (self.pts.len() / 2) as u32;
        // to 1/16 px: what eases toward a rest forever (the gaze, the brow) stops changing the
        // picture once it moves by less than the drawing can show
        let q = |x: f32| (x * 16.0).round() / 16.0;
        for p in pts {
            self.pts.push(q(p.0));
            self.pts.push(q(p.1));
        }
        // the opacity to 1/256 for the same reason
        let o = (o * 256.0).round() / 256.0;
        self.cmds.push(Cmd { kind, closed: closed as u8, r: c.0, g: c.1, b: c.2, pad: [0; 3], width: w, o0: o, o1: o, first, count: pts.len() as u32 });
    }
    /// a line in body cm, drawn only while moving (never in the static picture)
    fn moving(&mut self, kind: u8, pts: &[Vec2], c: Rgb, w: f32, o: f32, closed: bool) {
        if !self.is_moving() || pts.len() < 2 || o <= 0.0 {
            return;
        }
        let q: Vec<(f32, f32)> = pts.iter().map(|p| self.hp(*p)).collect();
        self.emit_px(kind, &q, c, w, o, closed);
    }
    fn seg_px(&mut self, a: (f32, f32), b: (f32, f32), c: Rgb, w: f32, o: f32, hot: bool) {
        self.emit_px(if hot { HOT } else { LINE }, &[a, b], c, w, o, false);
    }
    /// a filled dot: a beam round a point
    fn dot_px(&mut self, x: f32, y: f32, r: f32, c: Rgb, o: f32) {
        self.emit_px(LINE, &[(x, y), (x + 0.01, y)], c, 2.0 * r, o, false);
    }
    /// a dashed segment (dash on, gap off, in px)
    fn dashed_px(&mut self, a: (f32, f32), b: (f32, f32), on: f32, off: f32, c: Rgb, w: f32, o: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.5 {
            return;
        }
        let (ux, uy) = (dx / len, dy / len);
        let mut t = 0.0;
        while t < len {
            let e = (t + on).min(len);
            self.seg_px((a.0 + ux * t, a.1 + uy * t), (a.0 + ux * e, a.1 + uy * e), c, w, o, false);
            t += on + off;
        }
    }
    /// a handle: a ring with crosshair ticks (vector.ts handle)
    fn handle_px(&mut self, at: Vec2, c: Rgb, r: f32, o: f32) {
        if !self.is_moving() {
            return;
        }
        let (x, y) = self.hp(at);
        let n = 28;
        let ring: Vec<(f32, f32)> = (0..n).map(|i| {
            let an = i as f32 / n as f32 * std::f32::consts::TAU;
            (x + r * an.cos(), y + r * an.sin())
        }).collect();
        self.emit_px(LINE, &ring, c, 1.25, o, true);
        let t = 4.0;
        for (a, b) in [((x - r - t, y), (x - r + 2.0, y)), ((x + r - 2.0, y), (x + r + t, y)), ((x, y - r - t), (x, y - r + 2.0)), ((x, y + r - 2.0), (x, y + r + t))] {
            self.seg_px(a, b, c, 1.25, o, false);
        }
    }

    /// Text: glyph pen positions laid out here (live_font.rs advances), drawn by the GPU from its
    /// atlas. halo: a black outline under it (label()), none for a glyph (ipaGlyph). flags as TEXT's.
    #[allow(clippy::too_many_arguments)]
    fn text_px(&mut self, s: &str, x: f32, y: f32, size: f32, c: Rgb, align: Align, track: f32, alpha: f32, halo: bool, flags: u8, anchor: (f32, f32)) {
        if !self.is_moving() || s.is_empty() || alpha <= 0.0 {
            return;
        }
        let w = text_width(s, size, track);
        let mut pen = match align {
            Align::Left => x,
            Align::Center => x - w / 2.0,
            Align::Right => x - w,
        };
        // points: the anchor, then (baseline y, 0), then (pen x, code point) a glyph
        let first = (self.pts.len() / 2) as u32;
        self.pts.extend_from_slice(&[anchor.0, anchor.1, y, 0.0]);
        let mut n = 0;
        for ch in s.chars() {
            let cp = ch as u32;
            self.pts.push(pen);
            self.pts.push(cp as f32);
            pen += advance(cp) * size / RENDER + track;
            n += 1;
        }
        self.cmds.push(Cmd { kind: TEXT, closed: halo as u8, r: c.0, g: c.1, b: c.2, pad: [flags, 0, 0], width: size, o0: alpha, o1: 0.0, first, count: n + 2 });
    }

    fn label(&mut self, s: &str, x: f32, y: f32, l: Lab) {
        let size = l.size();
        self.text_px(s, x, y, size, l.color(), l.align, l.tracking(), l.alpha, true, 0, (x, y));
    }
    fn label_width(s: &str, l: &Lab) -> f32 {
        text_width(s, l.size(), l.tracking())
    }

    // ---- IPA as strokes (vector.ts ipaGlyph) -------------------------------------------------------------
    fn ipa_glyph(&mut self, x: f32, y: f32, ipa: &str, size: f32, c: Rgb, alpha: f32) {
        let xh = size * 0.5;
        let r = xh * 0.48;
        let cy = y - xh / 2.0;
        let sw = (size * 0.07).max(0.9);
        let mut paths: Vec<Vec<(f32, f32)>> = Vec::new();
        let quad = |p0: (f32, f32), q: (f32, f32), p1: (f32, f32)| -> Vec<(f32, f32)> {
            (0..=12).map(|i| {
                let t = i as f32 / 12.0;
                let a = (1.0 - t) * (1.0 - t);
                let b = 2.0 * (1.0 - t) * t;
                let d = t * t;
                (a * p0.0 + b * q.0 + d * p1.0, a * p0.1 + b * q.1 + d * p1.1)
            }).collect()
        };
        let arc = |cx: f32, cyy: f32, rx: f32, ry: f32, a0: f32, a1: f32| -> Vec<(f32, f32)> {
            let n = 32;
            (0..=n).map(|i| {
                let an = a0 + (a1 - a0) * i as f32 / n as f32;
                (cx + rx * an.cos(), cyy + ry * an.sin())
            }).collect()
        };
        let tau = std::f32::consts::TAU;
        let mut glyph: Option<(&str, u8, (f32, f32))> = None;
        match ipa {
            "ɑ" => {
                let cc = x - 0.06 * size;
                paths.push(arc(cc, cy, r, xh / 2.0, 0.0, tau));
                paths.push(vec![(cc + r, y - xh), (cc + r, y)]);
            }
            "ɒ" => {
                let cc = x + 0.06 * size;
                paths.push(arc(cc, cy, r, xh / 2.0, 0.0, tau));
                paths.push(vec![(cc - r, y - xh), (cc - r, y)]);
            }
            "ɪ" => {
                paths.push(vec![(x, y - xh), (x, y)]);
                paths.push(vec![(x - xh * 0.3, y - xh), (x + xh * 0.3, y - xh)]);
                paths.push(vec![(x - xh * 0.3, y), (x + xh * 0.3, y)]);
            }
            "ɛ" | "ɜ" | "ɝ" => {
                let m = if ipa == "ɛ" { 1.0 } else { -1.0 };
                let mut p = quad((x + m * r * 0.9, y - xh * 0.92), (x - m * r * 1.1, y - xh * 1.08), (x - m * r * 0.25, cy));
                p.extend(quad((x - m * r * 0.25, cy), (x - m * r * 1.3, y + xh * 0.1), (x + m * r * 0.95, y - xh * 0.06)).into_iter().skip(1));
                paths.push(p);
                if ipa == "ɝ" {
                    paths.push(quad((x + r * 0.55, cy - xh * 0.1), (x + r * 1.4, cy - xh * 0.5), (x + r * 1.5, cy - xh * 0.15)));
                }
            }
            "ʊ" => {
                let mut p = quad((x - r * 1.15, y - xh), (x - r * 0.5, y - xh * 0.9), (x - r * 0.75, cy));
                p.extend(quad((x - r * 0.75, cy), (x - r, y), (x, y)).into_iter().skip(1));
                p.extend(quad((x, y), (x + r, y), (x + r * 0.75, cy)).into_iter().skip(1));
                p.extend(quad((x + r * 0.75, cy), (x + r * 0.5, y - xh * 0.9), (x + r * 1.15, y - xh)).into_iter().skip(1));
                paths.push(p);
            }
            "ʌ" => paths.push(vec![(x - r, y), (x, y - xh), (x + r, y)]),
            "ɤ" => {
                paths.push(vec![(x - r, y - xh), (x, y - xh * 0.1), (x + r, y - xh)]);
                let mut p = quad((x, y - xh * 0.1), (x - r * 0.5, y + xh * 0.4), (x, y + xh * 0.45));
                p.extend(quad((x, y + xh * 0.45), (x + r * 0.5, y + xh * 0.4), (x, y - xh * 0.1)).into_iter().skip(1));
                paths.push(p);
            }
            "ʃ" => {
                let mut p = quad((x + r * 0.9, y - xh * 1.9), (x, y - xh * 2.2), (x, y - xh));
                p.push((x, y + xh * 0.3));
                p.extend(quad((x, y + xh * 0.3), (x, y + xh * 0.95), (x - r * 0.9, y + xh * 0.7)).into_iter().skip(1));
                paths.push(p);
            }
            "θ" => {
                paths.push(arc(x, y - xh, r, xh, 0.0, tau));
                paths.push(vec![(x - r, y - xh), (x + r, y - xh)]);
            }
            "ŋ" => {
                paths.push(vec![(x - r, y), (x - r, y - xh)]);
                let mut p = quad((x - r, y - xh * 0.6), (x - r * 0.2, y - xh * 1.1), (x + r * 0.6, y - xh * 0.9));
                p.extend(quad((x + r * 0.6, y - xh * 0.9), (x + r, y - xh * 0.75), (x + r, y - xh * 0.4)).into_iter().skip(1));
                p.push((x + r, y + xh * 0.4));
                p.extend(quad((x + r, y + xh * 0.4), (x + r, y + xh * 0.85), (x + r * 0.3, y + xh * 0.8)).into_iter().skip(1));
                paths.push(p);
            }
            "ə" => {
                let mut p = vec![(x - r, cy)];
                // the bowl from its right end, round under and back up, to the top left
                let end = (-0.7f32).atan2(-0.75) + tau;
                p.extend(arc(x, cy, r, xh / 2.0, 0.0, end));
                paths.push(p);
            }
            "ɐ" => glyph = Some(("a", 1, (x, cy))),
            "ɔ" => glyph = Some(("c", 2, (x, y))),
            "ɯ" => glyph = Some(("m", 1, (x, cy))),
            "ɨ" => {
                glyph = Some(("i", 0, (x, y)));
                paths.push(vec![(x - r * 0.8, cy), (x + r * 0.8, cy)]);
            }
            "ø" => {
                glyph = Some(("o", 0, (x, y)));
                paths.push(vec![(x - r * 1.1, y + xh * 0.1), (x + r * 1.1, y - xh * 1.1)]);
            }
            _ => glyph = Some((ipa, 0, (x, y))),
        }
        if let Some((s, flags, anchor)) = glyph {
            // turned: centred on x with its baseline xh/2 under the centre, then half a turn about (x, cy)
            let by = if flags == 1 { cy + xh / 2.0 } else { y };
            self.text_px(s, x, by, size, c, Align::Center, 0.0, alpha, false, flags, anchor);
        }
        for p in paths {
            self.emit_px(LINE, &p, c, sw, alpha, false);
        }
    }

    // ---- the build ----------------------------------------------------------------------------------------
    /// The GPU drawing's list at time `now` (s, any clock; None: the last time + 1/20 s). False
    /// when nothing on screen changed (and `force` is false).
    pub fn build_rich(&mut self, force: bool, now: Option<f64>) -> bool {
        let Some(mut r) = self.rich.take() else { return false };
        let now = now.unwrap_or(r.last_now.map_or(0.0, |t| t + 0.05));
        let elapsed = r.last_now.map_or(0.05, |t| (now - t).clamp(0.0, 0.5));
        r.last_now = Some(now);
        r.dt = elapsed.min(0.05);
        r.clock += r.dt;
        // what the audio thread published
        let ts = self.snap.tele_serial();
        if ts != r.tele_seen {
            r.tele_seen = ts;
            self.snap.read_tele(&mut r.tele);
            r.have_tele = r.tele.n_ph + r.tele.n_or > 1;
        }
        if let Ok(s) = self.snap.said.lock() {
            r.said = *s;
        }
        if r.said.body.scale != r.body_scale || r.said.body.name != r.body_name {
            r.body_scale = r.said.body.scale;
            r.body_name = r.said.body.name;
            r.formant_key = None;
            r.static_dirty = true;
            self.rich = Some(r);
            let body = self.rich.as_ref().unwrap().said.body;
            self.set_body(body);
            r = self.rich.take().unwrap();
        }
        let (three_d, turn) = self.snap.view();
        if three_d != r.three_d {
            r.three_d = three_d;
            r.static_dirty = true;
        }
        r.turn = turn;
        let tele = if r.have_tele { Some(r.tele) } else { None };
        let rng = &mut r.rng;
        r.face.update(tele.as_ref(), r.said.beat_step, elapsed, rng);
        let clock = r.clock;
        let dt = r.dt;
        r.gaze.update(clock, dt, &mut r.rng);
        r.frames = r.frames.wrapping_add(1);
        self.rich = Some(r);
        let (a, _) = self.snap.posture();
        self.cmds.clear();
        self.pts.clear();
        self.alphas.clear();
        self.blend_max = false;
        self.draw(&a, 0.0);
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        const _: () = assert!(std::mem::size_of::<Cmd>() % 4 == 0 && std::mem::align_of::<Cmd>() >= 4);
        // SAFETY: Cmd is plain data (repr(C), 4-byte aligned, a whole number of words, no padding that
        // varies: pad is written); f32 and u32 have the same size and alignment
        let cw = unsafe { std::slice::from_raw_parts(self.cmds.as_ptr() as *const u32, self.cmds.len() * std::mem::size_of::<Cmd>() / 4) };
        fnv(&mut h, cw);
        let pw = unsafe { std::slice::from_raw_parts(self.pts.as_ptr() as *const u32, self.pts.len()) };
        fnv(&mut h, pw);
        let r = self.rich.as_mut().unwrap();
        let changed = force || h != r.last_hash;
        r.last_hash = h;
        changed
    }

    /// The whole picture in the desktop's order (anatomy.ts draw), through push() for the outlines
    /// that may be split into a static and a moving part, `moving` for the rest.
    pub(crate) fn draw_rich(&mut self, a: &HumanArtic) {
        let a = *a;
        let (f, hd) = self.compute(&a);
        let k = self.tract.scale();
        let mut r = self.rich.take().unwrap();
        let mv = self.is_moving();

        // deep structures, dim blue
        self.push(LINE, hd.get("inset"), BLUE_DIM, 0.9, 0.9, 0.9, false);
        self.push(LINE, hd.get("skull"), BLUE_DIM, 0.9, 1.0, 1.0, true);
        self.push(LINE, hd.get("brain"), BLUE_MID, 1.1, 1.0, 1.0, true);
        self.push(LINE, hd.get("sulcus"), BLUE_DIM, 0.9, 1.0, 1.0, false);
        self.push(LINE, hd.get("eye"), BLUE_MID, 1.1, 1.0, 1.0, false);
        let eye_c = v(6.5 * k, 15.4 * k);
        if mv {
            // the lens, moved by the gaze, fading as the lids close
            let off = 0.85 * k * r.gaze.yaw.cos();
            let pitch = r.gaze.pitch + r.face.look_up;
            let (cp, sp) = (pitch.cos(), pitch.sin());
            let lc = v(eye_c.x + off * cp, eye_c.y + off * sp);
            let (rx, ry) = ((0.18 + 0.2 * r.gaze.yaw.sin().abs()) * k, 0.42 * k);
            let lens: Vec<Vec2> = (0..=20).map(|i| {
                let an = i as f64 / 20.0 * std::f64::consts::TAU;
                let (x, y) = (an.cos() * rx, an.sin() * ry);
                v(lc.x + x * cp - y * sp, lc.y + x * sp + y * cp)
            }).collect();
            self.moving(LINE, &lens, BLUE_DIM, 0.9, (1.0 - smooth(0.45, 0.9, r.face.lid)) as f32, false);
            for (pts, w, o) in eye_features(eye_c, k, r.face.brow, r.face.lid) {
                self.moving(LINE, &pts, BLUE, w, o, false);
            }
        }
        for q in hd.list("vertebrae") {
            self.push(LINE, q, BLUE_DIM, 1.0, 1.0, 1.0, true);
        }
        self.push(LINE, hd.get("cord_a"), BLUE_DIM, 0.8, 0.8, 0.8, false);
        self.push(LINE, hd.get("cord_b"), BLUE_DIM, 0.8, 0.6, 0.6, false);
        self.push(LINE, hd.get("nasal"), BLUE_MID, 1.0, 1.0, 1.0, true);
        for q in hd.list("turbinates") {
            self.push(LINE, q, BLUE_DIM, 0.9, 1.0, 1.0, true);
        }
        self.push(LINE, hd.get("pal_oral"), BLUE_MID, 1.1, 1.0, 1.0, false);
        self.push(LINE, hd.get("pal_nasal"), BLUE_MID, 1.1, 1.0, 1.0, false);
        self.push(LINE, hd.get("hyoid"), BLUE_DIM, 1.0, 1.0, 1.0, false);
        self.push(LINE, hd.get("thyroid"), BLUE_DIM, 1.0, 1.0, 1.0, false);
        // the windpipe ends with the neck (CHIMERA runs it to -4.8 cm for every body, so a smaller
        // body's stuck out below its neck; the adult's is where it was)
        let neck_end = hd.get("neck_front").first().map_or(-4.6, |q| q.y) - 0.2 * k;
        for name in ["trachea_l", "trachea_r"] {
            let t = hd.get(name);
            if let [a, b] = t {
                let end = if b.y < neck_end && a.y > neck_end { let u = (a.y - neck_end) / (a.y - b.y); v(a.x + (b.x - a.x) * u, neck_end) } else { *b };
                self.push(LINE, &[*a, end], BLUE_MID, 1.0, 1.0, 1.0, false);
            } else {
                self.push(LINE, t, BLUE_MID, 1.0, 1.0, 1.0, false);
            }
        }
        for q in hd.list("rings") {
            if q.iter().all(|p| p.y >= neck_end) {
                self.push(LINE, q, BLUE_DIM, 0.9, 1.0, 1.0, true);
            }
        }

        let tele = if r.have_tele { Some(r.tele) } else { None };
        if mv && let Some(t) = tele.as_ref() {
            // the airway's cross-section lines, lit by the sound pressure there
            let ns = node_s(t);
            for g in &f.grid {
                let lvl = pressure_level(node_value(&t.pressure, &ns, g.s)).powf(0.85);
                let (p, q) = (self.hp(g.inner), self.hp(g.outer));
                self.seg_px(p, q, heat(lvl), 1.15, (0.35 + 0.65 * lvl) as f32, false);
            }
            self.particles(&mut r, &f, t, &ns);
            // afterglow: where the tongue, jaw and lips were a moment ago
            if r.clock - r.last_echo >= 0.028 {
                r.last_echo = r.clock;
                let bulge = |p: Vec2| puffed(&f, k, r.face.puff, p);
                let tongue: Vec<(f32, f32)> = f.tongue.iter().map(|p| self.hp(*p)).collect();
                let jaw: Vec<(f32, f32)> = hd.get("jaw_lower").iter().map(|p| self.hp(*p)).collect();
                let upper: Vec<(f32, f32)> = closed_chaikin(&f.upper_lip.iter().map(|p| bulge(*p)).collect::<Vec<_>>(), 2).iter().map(|p| self.hp(*p)).collect();
                let lower: Vec<(f32, f32)> = closed_chaikin(&f.lower_lip.iter().map(|p| bulge(*p)).collect::<Vec<_>>(), 2).iter().map(|p| self.hp(*p)).collect();
                r.echoes.push(Echo { t: r.clock, tongue, jaw, upper, lower });
                let c = r.clock;
                r.echoes.retain(|e| c - e.t <= 0.12);
            }
            // the MPC draws about 20 frames a second: an echo is the nearest within half a frame
            let tol = 0.016f64.max(r.dt * 0.6);
            let mut drawn: Vec<usize> = Vec::new();
            for (i, age) in ECHO_AGES.iter().enumerate() {
                let want = r.clock - age;
                let best = r.echoes.iter().enumerate().filter(|(_, e)| (e.t - want).abs() < tol && e.t < r.clock - 1e-6).min_by(|x, y| (x.1.t - want).abs().total_cmp(&(y.1.t - want).abs())).map(|(j, _)| j);
                let Some(j) = best else { continue };
                if drawn.contains(&j) {
                    continue;
                }
                drawn.push(j);
                let o = 0.1 + 0.07 * i as f32;
                let e = &r.echoes[j];
                let (t1, j1, u1, l1) = (e.tongue.clone(), e.jaw.clone(), e.upper.clone(), e.lower.clone());
                self.emit_px(LINE, &t1, GREEN, 1.0, o, false);
                self.emit_px(LINE, &j1, RED, 1.0, o * 0.9, false);
                self.emit_px(LINE, &u1, PINK, 1.0, o * 0.9, false);
                self.emit_px(LINE, &l1, PINK, 1.0, o * 0.9, false);
            }
        }

        // skin (puffed with the cheeks), airway walls, teeth, folds
        if mv {
            let puff = r.face.puff;
            let sl: Vec<Vec2> = hd.get("skin_lower").iter().map(|p| puffed(&f, k, puff, *p)).collect();
            let su: Vec<Vec2> = hd.get("skin_upper").iter().map(|p| puffed(&f, k, puff, *p)).collect();
            self.moving(HOT, &sl, BLUE, 1.7, 1.0, false);
            self.moving(HOT, &su, BLUE, 1.7, 1.0, false);
        }
        self.push(HOT, hd.get("outer_wall"), BLUE, 1.4, 1.0, 1.0, false);
        self.push(LINE, &f.inner, BLUE, 1.3, 0.9, 0.9, false);
        self.push(LINE, hd.get("glottis_wall"), BLUE, 1.2, 0.8, 0.8, false);
        let epi = &f.epiglottis[..f.epiglottis.len().min(3)];
        self.push(LINE, epi, BLUE, 2.2, 0.85, 0.85, false);
        self.push(LINE, hd.get("upper_teeth"), BLUE_MID, 1.1, 1.0, 1.0, true);
        self.push(LINE, hd.get("lower_teeth"), BLUE_MID, 1.1, 1.0, 1.0, false);
        self.push(LINE, hd.get("fold_l"), BLUE, 1.0, 1.0, 1.0, false);
        self.push(LINE, hd.get("fold_r"), BLUE, 1.0, 1.0, 1.0, false);

        // the four handled articulators: the fibres clipped to the tongue (the GPU's FILL marks
        // the tongue for the clip and paints nothing: the desktop leaves the tongue see-through)
        self.push(FILL, hd.get("tongue"), (0, 0, 0), 0.0, 1.0, 1.0, true);
        for q in hd.list("fibres") {
            self.push(CLIPPED, q, GREEN, 0.8, 0.32, 0.32, false);
        }
        // left open: its closing chord runs along the floor of the mouth
        self.push(HOT, &f.tongue, GREEN, 1.6, 1.0, 1.0, false);
        self.push(HOT, hd.get("jaw_lower"), RED, 1.5, 1.0, 1.0, false);
        self.push(LINE, hd.get("jaw_upper"), RED, 1.0, 0.45, 0.45, false);
        if mv {
            let puff = r.face.puff;
            let ul: Vec<Vec2> = f.upper_lip.iter().map(|p| puffed(&f, k, puff, *p)).collect();
            let ll: Vec<Vec2> = f.lower_lip.iter().map(|p| puffed(&f, k, puff, *p)).collect();
            self.moving(HOT, &closed_chaikin(&ul, 2), PINK, 1.5, 1.0, false);
            self.moving(HOT, &closed_chaikin(&ll, 2), PINK, 1.5, 1.0, false);
        }
        self.push(LINE, &closed_chaikin(&f.velum, 3), WHITE, 1.25, 0.92, 0.92, false);

        if mv {
            if let Some(t) = tele.as_ref() {
                self.turbulence(&mut r, &f, t);
            }
            self.calipers(&f);
            // handles (vector.ts handle, as drawn when not hovered)
            for (name, c, size) in [("tongue", GREEN, 8.0), ("tip", BLUE_MID, 5.0), ("jaw", RED, 7.0), ("lips", PINK, 7.0), ("velum", WHITE, 6.0), ("larynx", BLUE_MID, 5.0)] {
                self.handle_px(hd.handle(name), c, size, 0.9);
            }
            r.lips_px = self.hp(hd.handle("lips"));
            self.readouts(&mut r, &a, &f, tele.as_ref());
            self.mouth_words(&mut r);
        }
        self.rich = Some(r);
        self.keep_frame(&a, f, hd);
    }

    /// The 3D head (live3d.rs, CHIMERA's web view) seen from the Turn knob's angle, in the part of
    /// the box where the 2D view puts the head: projected here (anatomy3d.ts's camera: 24 degrees,
    /// 0.2 rad above, the face to the left as the 2D view has it), each point faded by the depth fog,
    /// the lines blended by their brightest. The readouts and the words at the mouth stay 2D.
    pub(crate) fn draw_3d(&mut self, a: &HumanArtic) {
        let a = *a;
        let (f, hd) = self.compute(&a);
        let mut r = self.rich.take().unwrap();
        let (p0, p1) = (self.hp(v(HEAD_X0, HEAD_Y1)), self.hp(v(HEAD_X1, HEAD_Y0)));
        let (rx0, ry0) = (p0.0.min(p1.0) as f64, p0.1.min(p1.1) as f64);
        let (rw, rh) = ((p1.0 - p0.0).abs().max(1.0) as f64, (p1.1 - p0.1).abs().max(1.0) as f64);
        let aspect = rw / rh;
        let body = r.said.body;
        let (target, d) = r.head3d.target_and_distance(&body, aspect);
        // Turn 0: the 2D view's side, the face to the left; 90: the face toward the screen
        let az = std::f64::consts::PI - (r.turn as f64).clamp(-180.0, 180.0).to_radians();
        let cam = Camera3 { eye: Anatomy3D::eye_at(target, d, az, 0.2), target };
        let face = Face3 { puff: r.face.puff, brow: r.face.brow, lid: r.face.lid, look_up: r.face.look_up, nod: r.face.nod, tilt: r.face.tilt };
        let gaze = Gaze3 { pitch: r.gaze.pitch, yaw: r.gaze.yaw };
        let tele = if r.have_tele { Some(r.tele) } else { None };
        let mut lines = std::mem::replace(&mut r.lines3, Lines3::new());
        lines.clear();
        r.head3d.update(&body, &f, &a, &hd, tele.as_ref(), &face, &gaze, &View3::default(), &cam, r.dt, &mut lines);
        // the camera's frame and a perspective projection into the head's part of the box
        let sub = |p: [f64; 3], q: [f64; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
        let norm = |p: [f64; 3]| {
            let l = dot(p, p).sqrt().max(1e-9);
            [p[0] / l, p[1] / l, p[2] / l]
        };
        let cross = |p: [f64; 3], q: [f64; 3]| [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]];
        let fw = norm(sub(cam.target, cam.eye));
        let right = norm(cross(fw, [0.0, 1.0, 0.0]));
        let up = cross(right, fw);
        let half = (FOV_DEG.to_radians() / 2.0).tan();
        // a world point -> px
        let project = |w: [f64; 3]| -> (f32, f32) {
            let rel = sub(w, cam.eye);
            let z = dot(rel, fw).max(1e-3);
            let nx = dot(rel, right) / (z * half * aspect);
            let ny = dot(rel, up) / (z * half);
            ((rx0 + (nx + 1.0) / 2.0 * rw) as f32, (ry0 + (1.0 - ny) / 2.0 * rh) as f32)
        };
        // the depth fog (live3d.rs fog_at, from the depth computed with the projection)
        let (fog_near, fog_far) = r.head3d.fog();
        let fog = |depth: f64| -> f32 {
            let t = ((depth - fog_near) / (fog_far - fog_near)).clamp(0.0, 1.0);
            (1.0 - t * t * (3.0 - 2.0 * t)) as f32
        };
        // the same projection in f32 for the lines, which are in the head's own frame: the camera as
        // the head sees it (turned back by the nod and the tilt) in place of every point turned
        let (eye_h, fw_h, right_h, up_h) = (r.head3d.eye(), r.head3d.to_head(fw), r.head3d.to_head(right), r.head3d.to_head(up));
        let f32v = |p: [f64; 3]| [p[0] as f32, p[1] as f32, p[2] as f32];
        let (eye32, fw32, right32, up32) = (f32v(eye_h), f32v(fw_h), f32v(right_h), f32v(up_h));
        let (sx, sy) = ((1.0 / (half * aspect)) as f32, (1.0 / half) as f32);
        let (ox, oy, hw, hh) = (rx0 as f32, ry0 as f32, (rw / 2.0) as f32, (rh / 2.0) as f32);
        // to 1/16 px and opacities to 1/256, as emit_px: what eases forever stops changing the picture
        // (rounded half away from zero through an integer, as f32::round does: the 32-bit MPCs have
        // no rounding instruction and round() is a library call)
        let q = |x: f32| ((x * 16.0 + if x >= 0.0 { 0.5 } else { -0.5 }) as i32) as f32 / 16.0;
        for l in &lines.lines {
            if l.count < 2 {
                continue;
            }
            let first = self.pts.len() / 2;
            self.alphas.resize(first, 1.0);
            let pts = lines.points(l);
            self.pts.reserve(2 * pts.len());
            self.alphas.reserve(pts.len());
            for (p, al) in pts.iter().zip(lines.alphas(l)) {
                let rel = [p[0] - eye32[0], p[1] - eye32[1], p[2] - eye32[2]];
                let depth = rel[0] * fw32[0] + rel[1] * fw32[1] + rel[2] * fw32[2];
                let iz = 1.0 / depth.max(1e-3);
                let nx = (rel[0] * right32[0] + rel[1] * right32[1] + rel[2] * right32[2]) * iz * sx;
                let ny = (rel[0] * up32[0] + rel[1] * up32[1] + rel[2] * up32[2]) * iz * sy;
                self.pts.push(q(ox + (nx + 1.0) * hw));
                self.pts.push(q(oy + (1.0 - ny) * hh));
                self.alphas.push(((al * fog(depth as f64) * 256.0 + 0.5) as i32) as f32 / 256.0);
            }
            let (cr, cg, cb) = l.rgb;
            self.cmds.push(Cmd { kind: if l.hot { HOT } else { LINE }, closed: l.closed as u8, r: cr, g: cg, b: cb, pad: [POINT_ALPHA, 0, 0], width: l.width, o0: 1.0, o1: 1.0, first: first as u32, count: l.count });
        }
        r.lines3 = lines;
        self.blend_max = true;
        // the readouts and the words at the mouth, on top, as in 2D (the lips where the camera sees them)
        let lips = hd.handle("lips");
        r.lips_px = project(r.head3d.to_world([lips.x as f32, lips.y as f32, 0.0]));
        self.readouts(&mut r, &a, &f, tele.as_ref());
        self.mouth_words(&mut r);
        self.rich = Some(r);
        self.keep_frame(&a, f, hd);
    }

    /// airflow streaks moving at the local particle speed u = U/A (anatomy.ts drawParticles)
    fn particles(&mut self, r: &mut Rich, f: &HumanFrame, t: &Tele, ns: &[f64]) {
        let n = t.n_ph + t.n_or;
        let l = f.lip_s;
        // nothing flows anywhere (silence): the streaks hold still, as they look, rather than
        // being dealt out again every few seconds (a picture that changes for nothing costs the
        // MPC a frame each time)
        let flowing = (0..n).any(|k| (t.flow[k] as f64 / (t.area[k] as f64).max(0.05)).abs() >= 3.0);
        let dt = if flowing { r.dt } else { 0.0 };
        let mut bands: [Vec<((f32, f32), (f32, f32))>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for i in 0..r.particles.len() {
            let s = r.particles[i].s;
            let flow = node_value(&t.flow[..n], ns, s);
            let area = node_value(&t.area[..n], ns, s).max(0.05);
            let u = flow / area;
            let vis = u.signum() * 2.2 * (u.abs() / 30.0).ln_1p();
            {
                let p = &mut r.particles[i];
                p.s += vis * dt;
                p.life -= dt * 0.25;
            }
            let p = &r.particles[i];
            if (p.s > l || p.s < 0.0 || p.life <= 0.0 || u.abs() < 3.0) && !(u.abs() < 3.0 && p.life > 0.0) {
                let (s0, u0, life) = (r.rng.next() * 0.8, r.rng.next() * 2.0 - 1.0, 0.6 + r.rng.next() * 0.8);
                let p = &mut r.particles[i];
                p.s = s0;
                p.u = u0;
                p.life = life;
                p.px = f64::NAN;
                continue;
            }
            let Some(pos) = grid_point(f, p.s, p.u) else { continue };
            let (x, y) = self.hp(pos);
            let p = &mut r.particles[i];
            if p.px.is_finite() {
                let band = ((vis.abs() / 6.0).min(1.0) * p.life.min(1.0) * 3.0).floor().clamp(0.0, 2.0) as usize;
                bands[band].push(((p.px as f32, p.py as f32), (x, y)));
            }
            p.px = x as f64;
            p.py = y as f64;
        }
        for (i, b) in bands.iter().enumerate() {
            for (a, c) in b {
                self.seg_px(*a, *c, STREAK, 1.1, 0.16 + 0.2 * i as f32, false);
            }
        }
    }

    /// white dots at the loudest noise source (anatomy.ts drawTurbulence)
    fn turbulence(&mut self, r: &mut Rich, f: &HumanFrame, t: &Tele) {
        if t.noise_level.is_nan() || t.noise_level <= 1.0 || t.noise_s < 0.0 {
            return;
        }
        let intensity = (t.noise_level.log10() / 3.2).min(1.0);
        if intensity <= 0.05 {
            return;
        }
        r.spark_seed = (r.spark_seed * 16807) % 2147483647;
        let mut seed = r.spark_seed;
        let mut rnd = || {
            seed = (seed * 16807) % 2147483647;
            seed as f64 / 2147483647.0
        };
        for _ in 0..30 {
            let (ds, u) = (rnd(), rnd());
            let Some(pos) = grid_point(f, t.noise_s + 0.2 + ds * 1.2, u * 2.0 - 1.0) else {
                continue;
            };
            let (rr, o) = (0.6 + rnd() * 1.4, 0.15 + 0.7 * intensity * rnd());
            let (x, y) = self.hp(pos);
            self.dot_px(x, y, rr as f32, SPARK, o as f32);
        }
    }

    /// the narrowest cross-section, with its area (anatomy.ts drawCalipers; facing left)
    fn calipers(&mut self, f: &HumanFrame) {
        let g = &f.grid;
        let mut mi = None;
        let mut ma = f64::INFINITY;
        for i in 2..g.len().saturating_sub(1) {
            if g[i].area < ma {
                ma = g[i].area;
                mi = Some(i);
            }
        }
        let Some(mi) = mi else { return };
        if ma >= 1.2 {
            return;
        }
        let (p0, p1) = (self.hp(g[mi].inner), self.hp(g[mi].outer));
        self.seg_px(p0, p1, WHITE, 1.4, 1.0, true);
        let (nx, ny) = (-(p1.1 - p0.1), p1.0 - p0.0);
        let nl = (nx * nx + ny * ny).sqrt().max(1e-6);
        for (x, y) in [p0, p1] {
            self.seg_px((x - nx / nl * 4.0, y - ny / nl * 4.0), (x + nx / nl * 4.0, y + ny / nl * 4.0), WHITE, 1.2, 1.0, false);
        }
        // in front of the lips is where Sing and Speak write the words: the label goes behind there
        let end = &g[g.len() - 1];
        let lips_x = self.hp(end.inner).0.min(self.hp(end.outer).0);
        let at_lips = p0.0.min(p1.0) - lips_x < (1.5 * self.view.scale) as f32;
        let (lx, align) = if at_lips { (p0.0.max(p1.0) + 10.0, Align::Left) } else { (p0.0.min(p1.0) - 10.0, Align::Right) };
        let ly = p0.1.min(p1.1) - 4.0;
        let text = if ma <= 0.0005 { "CLOSED".to_string() } else { format!("{ma:.2} CM²") };
        self.label(&text, lx, ly, Lab { align, ls: 0.12, ..Lab::new(11.0, WHITE) });
    }

    /// formants and the mode's info lines in front of the forehead; PLAY's four slots under the chin
    fn readouts(&mut self, r: &mut Rich, a: &HumanArtic, f: &HumanFrame, t: Option<&Tele>) {
        let mode = r.said.mode;
        let page = r.page;
        let text_page = matches!(page, PAGE_SING | PAGE_PLAY | PAGE_SPEAK | PAGE_BODY);
        if !text_page || mode == MODE_BEATBOX {
            return;
        }
        // the formants (the desktop measures them every fourth frame)
        if let Some(t) = t
            && t.fs > 0.0
            && (r.frames % 4 == 0 || r.formants.is_empty())
        {
            measure_formants(r, a, t.fs);
        }
        let x = 18.0f32;
        let mut y = 26.0f32;
        if r.formants.len() >= 3 {
            for (i, lab) in ["F1", "F2", "F3"].iter().enumerate() {
                let yy = y + i as f32 * 22.0;
                self.label(lab, x, yy, Lab { ls: 0.12, ..Lab::new(12.0, AMBER) });
                self.label(&format!("{}", r.formants[i].round() as i64), x + 78.0, yy, Lab { align: Align::Right, ls: 0.08, ..Lab::new(15.0, AMBER) });
            }
            self.label("HZ", x + 78.0, y + 64.0, Lab { align: Align::Right, ..Lab::new(LABEL_MIN, AMBER) });
            y += 110.0;
        }
        if r.clock - r.info_at >= 0.25 || r.clock < r.info_at || r.info_for != (mode, page, r.said.word_key, r.said.has_word) {
            r.info = info_lines(mode, a, f, t, &r.said).into_iter().map(|l| l.to_uppercase()).collect();
            r.info_at = r.clock;
            r.info_for = (mode, page, r.said.word_key, r.said.has_word);
        }
        for line in r.info.clone() {
            self.label(&line, x, y, Lab { ls: 0.14, ..Lab::new(LABEL_MIN, TEXT_SECONDARY) });
            y += 16.0;
        }
        if page != PAGE_PLAY {
            return;
        }
        let slots = slots(mode, a, f, &r.formants, r.body_name, r.body_scale, &r.said);
        let gx0 = 14.0f32;
        let gy0 = self.hp(v(0.0, 2.05)).1;
        let right = self.hp(v(3.35, 0.0)).0;
        let cell_w = ((right - gx0) / 2.0).max(60.0);
        let cell_h = ((r.h as f32 - 8.0 - gy0) / 2.0).clamp(56.0, 112.0);
        let big = (cell_h * 0.4).min(cell_w * 0.32).clamp(22.0, 44.0);
        for (i, s) in slots.iter().enumerate().take(4) {
            let cx = gx0 + (i % 2) as f32 * cell_w;
            let cy = gy0 + (i / 2) as f32 * cell_h;
            self.dot_px(cx + 6.0, cy + 4.0, 4.0, s.color, 1.0);
            self.label(&s.label.to_uppercase(), cx + 16.0, cy + 8.0, Lab { ls: 0.2, ..Lab::new(11.0, s.color) });
            let by = cy + 18.0 + big * 1.1;
            let long = s.value.chars().count() > 3;
            if s.ipa {
                self.ipa_glyph(cx + big * 0.6, by, &s.value, big * 1.45, s.color, 1.0);
            } else {
                self.label(&s.value.to_uppercase(), cx, by, Lab { ls: 0.04, ..Lab::new(if long { big * 0.82 } else { big }, s.color) });
            }
            if let Some(u) = s.unit {
                let (ux, uy) = if s.ipa { (cx + big * 1.5, by) } else if long { (cx, by + 18.0) } else { (cx + big * 1.64, by) };
                self.label(&u.to_uppercase(), ux, uy, Lab { ls: 0.16, ..Lab::new(11.0, s.color) });
            }
        }
    }

    /// the syllable sung or the word spoken, written in front of the lips as it sounds; a new one
    /// sends the last flying off (mouthWords.ts, facing left)
    fn mouth_words(&mut self, r: &mut Rich) {
        let mode = r.said.mode;
        let color = match mode {
            MODE_SING => GREEN,
            MODE_SPEAK => WHITE,
            _ => {
                r.trail.clear();
                return;
            }
        };
        let clock = r.clock;
        // advanceTrail
        let word = r.said.word().map(|w| (r.said.word_key, w.to_string()));
        let top_same = matches!((r.trail.last(), &word), (Some(top), Some((k, _))) if top.key == *k);
        if top_same {
            r.trail.last_mut().unwrap().left = None;
        } else {
            if let Some(top) = r.trail.last_mut()
                && top.left.is_none()
            {
                top.left = Some(clock);
            }
            if let Some((key, text)) = word {
                r.trail.push(TrailEntry { key, text, left: None });
            }
        }
        while !r.trail.is_empty() && (r.trail.len() > 8 || r.trail[0].left.is_some_and(|l| clock - l > FADE)) {
            r.trail.remove(0);
        }
        if r.trail.is_empty() {
            return;
        }
        let side = -1.0f32;
        let (lx, ly) = r.lips_px;
        let px_cm = self.view.scale as f32;
        let w = r.w as f32;
        let h = r.h as f32;
        let x0 = lx + side * px_cm * 1.2;
        let ahead = x0 - 14.0;
        let below = ahead < 60.0;
        let base = (px_cm * 1.7).clamp(26.0, 64.0);
        let by = (h - 14.0).min(ly + px_cm * 18.0);
        let mut newest_under = below;
        for e in r.trail.iter() {
            let age = e.left.map_or(0.0, |l| (clock - l) as f32);
            let u = (age / FADE as f32).min(1.0);
            let text = e.text.to_uppercase();
            let wide = text_width(&text, base, 0.0) * 1.08;
            let under = below || wide * LABEL_MIN / base > ahead;
            let room = if under { w - 16.0 } else { ahead };
            let size = (if wide > room { base * room / wide } else { base }) * (1.0 - 0.55 * u);
            let alpha = if e.left.is_none() { 1.0 } else { 0.75 * (1.0 - u).powf(1.5) };
            let l = Lab { ls: 0.05, alpha, ..Lab::new(size, color) };
            if e.left.is_none() {
                newest_under = under;
            }
            if under {
                let half = Live::label_width(&text, &l) / 2.0;
                let cx = lx.max(8.0 + half).min(w - 8.0 - half);
                self.label(&text, cx, by + age * 120.0, Lab { align: Align::Center, ..l });
            } else {
                self.label(&text, x0 + side * age * 240.0, ly + l.size() * 0.36 - age * 200.0, Lab { align: Align::Right, ..l });
            }
        }
        if !newest_under && r.trail.last().is_some_and(|e| e.left.is_none()) {
            self.dashed_px((lx + side * 10.0, ly), (x0 - side * 10.0, ly), 2.0, 5.0, color, 1.0, 0.7);
        }
    }
}

/// the side view's brow and lids (anatomy.ts eyeFeatures), body cm
fn eye_features(c: Vec2, k: f64, brow: f64, lid: f64) -> [(Vec<Vec2>, f32, f32); 3] {
    let (rx, ry) = (1.22 * k, 1.08 * k);
    let arc = |a0: f64, a1: f64| -> Vec<Vec2> { (0..=14).map(|i| { let an = a0 + (a1 - a0) * i as f64 / 14.0; v(c.x + rx * an.cos(), c.y + ry * an.sin()) }).collect() };
    let deg = std::f64::consts::PI / 180.0;
    let wide = brow.max(0.0);
    let up_end = 30.0 * deg + 14.0 * deg * wide;
    let lo = -32.0 * deg;
    let up = up_end + (lo - up_end) * lid;
    let raise = 0.42 * k * brow;
    let knit = 0.3 * k * (-brow).max(0.0);
    let b: Vec<Vec2> = (0..=12).map(|i| {
        let u = -1.0 + i as f64 / 6.0;
        let front = (1.0 + u) / 2.0;
        v(c.x + 0.1 * k + 0.9 * k * u, c.y + 1.4 * k + 0.2 * k * (1.0 - u * u) + raise - knit * front)
    }).collect();
    [(arc(100.0 * deg, up), 1.15, 0.9), (arc(-78.0 * deg, lo), 1.0, 0.75), (b, 1.4, 0.85)]
}

/// puffed cheeks: the outline above and below the lips swells forward (anatomy.ts puffProfile)
fn puffed(f: &HumanFrame, k: f64, puff: f64, p: Vec2) -> Vec2 {
    if puff.abs() < 0.01 || f.upper_lip.len() < 7 || f.lower_lip.len() < 7 {
        return p;
    }
    let l = v((f.upper_lip[6].x + f.lower_lip[6].x) / 2.0, (f.upper_lip[6].y + f.lower_lip[6].y) / 2.0);
    let out = 0.6 * k * puff;
    let dy = (p.y - l.y).abs() / (2.6 * k);
    if dy >= 1.0 {
        return p;
    }
    let w = (1.0 - dy * dy).powi(2) * smooth(0.03, 0.45, dy) * smooth(l.x - 1.2 * k, l.x - 0.5 * k, p.x);
    if w == 0.0 { p } else { v(p.x + out * w, p.y) }
}

/// Chaikin corner cutting of a closed outline (vector.ts chaikin: the ends meet)
fn closed_chaikin(p: &[Vec2], it: usize) -> Vec<Vec2> {
    let mut q: Vec<Vec2> = if p.len() > 1 && p[0].x == p[p.len() - 1].x && p[0].y == p[p.len() - 1].y { p[..p.len() - 1].to_vec() } else { p.to_vec() };
    for _ in 0..it {
        let n = q.len();
        if n < 2 {
            break;
        }
        let mut o = Vec::with_capacity(2 * n);
        for i in 0..n {
            let (a, b) = (q[i], q[(i + 1) % n]);
            o.push(v(a.x * 0.75 + b.x * 0.25, a.y * 0.75 + b.y * 0.25));
            o.push(v(a.x * 0.25 + b.x * 0.75, a.y * 0.25 + b.y * 0.75));
        }
        q = o;
    }
    if let Some(&f) = q.first() {
        q.push(f);
    }
    q
}

/// each telemetry node's distance from the glottis (cm)
fn node_s(t: &Tele) -> Vec<f64> {
    let mut s = Vec::with_capacity(t.n_ph + t.n_or);
    for i in 0..t.n_ph {
        s.push((i as f64 + 0.5) / t.n_ph as f64 * t.ph_len);
    }
    for i in 0..t.n_or {
        s.push(t.ph_len + (i as f64 + 0.5) / t.n_or as f64 * t.or_len);
    }
    s
}

/// the value at the node nearest s
fn node_value(values: &[f32], ns: &[f64], s: f64) -> f64 {
    let mut best = 0;
    let mut bd = f64::INFINITY;
    for (i, x) in ns.iter().enumerate() {
        let d = (x - s).abs();
        if d < bd {
            bd = d;
            best = i;
        }
    }
    values.get(best).copied().unwrap_or(0.0) as f64
}

/// a point across the airway at distance s from the glottis, u from -1 (inner wall) to 1 (outer)
fn grid_point(f: &HumanFrame, s: f64, u: f64) -> Option<Vec2> {
    let g = &f.grid;
    if g.len() < 2 {
        return None;
    }
    if s <= g[0].s {
        let t = (s / g[0].s.max(0.01)).max(0.0);
        let base = f.glottis;
        let mid = v((g[0].inner.x + g[0].outer.x) / 2.0, (g[0].inner.y + g[0].outer.y) / 2.0);
        let half = 0.35;
        return Some(v(base.x + (mid.x - base.x) * t + u * half * 0.5, base.y + (mid.y - base.y) * t));
    }
    let (mut lo, mut hi) = (0, g.len() - 1);
    if s >= g[hi].s {
        return None;
    }
    while hi - lo > 1 {
        let m = (lo + hi) >> 1;
        if g[m].s <= s {
            lo = m;
        } else {
            hi = m;
        }
    }
    let t = (s - g[lo].s) / (g[hi].s - g[lo].s).max(1e-6);
    let ix = g[lo].inner.x + (g[hi].inner.x - g[lo].inner.x) * t;
    let iy = g[lo].inner.y + (g[hi].inner.y - g[lo].inner.y) * t;
    let ox = g[lo].outer.x + (g[hi].outer.x - g[lo].outer.x) * t;
    let oy = g[lo].outer.y + (g[hi].outer.y - g[lo].outer.y) * t;
    let w = 0.5 + 0.5 * u * 0.82;
    Some(v(ix + (ox - ix) * w, iy + (oy - iy) * w))
}

/// The formants of articulation `a` for the voice's body (the desktop's VoiceModel.transfer:
/// 360 log-spaced frequencies 60 Hz to 8 kHz, injected at the first pharynx node, the glottis cut),
/// measured again only when the articulation moved by 0.01.
fn measure_formants(r: &mut Rich, a: &HumanArtic, fs: f64) {
    use chimera::airway::frequency::{find_peaks, transfer_function};
    use chimera::voice::human_airway::HumanAirway;
    let arr = [a.jaw, a.tb_x, a.tb_y, a.tt_x, a.tt_y, a.tt_curl, a.root, a.lip_ap, a.lip_prot, a.lip_width, a.labiodental, a.velum, a.larynx, a.epilarynx, a.ventricular, a.lateral, a.dorsum];
    let key: [i32; 17] = std::array::from_fn(|i| (arr[i] * 100.0).round() as i32);
    if r.formant_key == Some(key) && !r.formants.is_empty() {
        return;
    }
    let m = chimera::voice::human_voice::oversample_for(fs) as f64;
    let want = (fs * m, r.body_scale);
    if r.airway.is_none() || r.airway_for != want {
        r.airway = Some(HumanAirway::new(fs * m, r.said.body));
        r.airway_for = want;
    }
    let air = r.airway.as_mut().unwrap();
    air.apply(a, 0.0);
    let el = air.net.linear_elements();
    let freqs: Vec<f64> = (0..360).map(|i| 60.0 * (8000.0f64 / 60.0).powf(i as f64 / 359.0)).collect();
    let h = transfer_function(&el, air.pharynx.first_node(), &freqs, &[air.glottis_port]);
    r.formants = find_peaks(&freqs, &h.mag, 150.0).iter().map(|p| p.freq).take(5).collect();
    r.formant_key = Some(key);
}

const NOTE: [&str; 12] = ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"];
fn note_name(f0: f64) -> String {
    let m = (69.0 + 12.0 * (f0 / 440.0).log2()).round() as i64;
    format!("{}{}", NOTE[m.rem_euclid(12) as usize], m.div_euclid(12) - 1)
}

/// the epilarynx setting Sing's Ring control turns on (SingPanel.tsx RING)
const RING: f64 = 0.85;

/// the mode's small lines under the formants (AnatomyView tractInfo, SingPanel singInfo,
/// SpeakPanel speechInfo, BeatboxPanel beatInfo)
fn info_lines(mode: i32, a: &HumanArtic, f: &HumanFrame, t: Option<&Tele>, said: &Said) -> Vec<String> {
    let mut out = Vec::new();
    match mode {
        MODE_SING => {
            if let Some(t) = t
                && t.voicing > 0.3
            {
                out.push(format!("Note {} {:.0} Hz", note_name(t.f0), t.f0));
            }
            if let Some(w) = said.word() {
                out.push(format!("Syllable {w}"));
            }
            out.push(if a.epilarynx >= RING - 0.05 { "Ring on".into() } else { "Ring off".into() });
        }
        MODE_SPEAK => {
            if let Some(t) = t {
                out.push(if t.voicing > 0.3 { format!("Voiced {:.0} Hz", t.f0) } else { "Voiceless".into() });
                if t.noise_level > 1.0 && t.noise_s >= 0.0 {
                    out.push(format!("Noise at {:.1} cm", t.noise_s));
                }
                out.push(format!("Lungs {:.1} cmH₂O", t.p_lung));
            }
        }
        MODE_PLAY => {
            out.push(format!("Tract {:.1} cm", f.length));
            out.push(format!("Mouth {:.1} cm²", f.lip_area));
            if let Some(t) = t {
                out.push(format!("F0 {:.1} Hz", t.f0));
                out.push(format!("Lungs {:.1} cmH₂O", t.p_lung));
            }
        }
        _ => {}
    }
    out
}

struct Slot {
    label: &'static str,
    value: String,
    unit: Option<&'static str>,
    color: Rgb,
    ipa: bool,
}

/// the calibrated vowel nearest (F1, F2) for this body (AnatomyView nearestVowel)
fn nearest_vowel(f1: f64, f2: f64, body_name: &str, body_scale: f64) -> String {
    let table = chimera::phonetics::planner::vowel_table();
    let key = if body_name.to_lowercase().contains("female") {
        "female"
    } else if body_name.to_lowercase().contains("child") {
        "child"
    } else if body_name.to_lowercase().contains("male") {
        "male"
    } else if body_scale < 0.82 {
        "child"
    } else if body_scale < 0.95 {
        "female"
    } else {
        "male"
    };
    let Some(vs) = table.get(key).or_else(|| table.get("male")) else { return "-".into() };
    let mut best = String::from("-");
    let mut bd = f64::INFINITY;
    // the vowel space the chart and the pad have (analysis.ts: the catalog's vowels but the
    // Mandarin- and Finnish-only ones)
    for v in chimera::phonetics::vowel_data::VOWELS {
        if crate::NOT_ON_THE_MAP.contains(&v.ipa) {
            continue;
        }
        let Some(vt) = vs.get(v.ipa) else { continue };
        if vt.formants.len() < 2 {
            continue;
        }
        let d = ((f1 / vt.formants[0]).ln() * 2.2).hypot((f2 / vt.formants[1]).ln());
        if d < bd {
            bd = d;
            best = v.ipa.to_string();
        }
    }
    best
}

/// the four slots under the chin for the mode (AnatomyView articulatorSlots, SpeakPanel
/// speechSlots, BeatboxPanel beatSlots)
fn slots(mode: i32, a: &HumanArtic, f: &HumanFrame, formants: &[f64], body_name: &str, body_scale: f64, said: &Said) -> Vec<Slot> {
    let s = |label, value: String, unit, color, ipa| Slot { label, value, unit, color, ipa };
    match mode {
        MODE_SPEAK => {
            let lips = if a.lip_ap < 0.05 { "Closed" } else if a.lip_width < 0.55 { "Round" } else if a.lip_ap > 1.3 { "Open" } else { "Spread" };
            vec![
                match said.sound() {
                    Some(snd) => s("Sound", snd.to_string(), None, GREEN, true),
                    None => s("Sound", "-".into(), None, GREEN, false),
                },
                s("Jaw", format!("{:.1}", a.jaw), Some("cm"), RED, false),
                s("Lips", lips.into(), None, PINK, false),
                s("Soft palate", if f.velum_port > 0.02 { "Open".into() } else { "Shut".into() }, None, WHITE, false),
            ]
        }
        MODE_BEATBOX => vec![
            s("Jaw", format!("{:.1}", a.jaw), Some("cm"), RED, false),
            s("Lips", (if a.lip_ap < 0.05 { "Sealed" } else if a.lip_width < 0.55 { "Round" } else { "Open" }).into(), None, PINK, false),
            s("Larynx", format!("{}{:.1}", if a.larynx >= 0.0 { "+" } else { "" }, a.larynx), Some("cm"), GREEN, false),
            s("Soft palate", if f.velum_port > 0.02 { "Open".into() } else { "Shut".into() }, None, WHITE, false),
        ],
        _ => vec![
            if formants.len() >= 2 { s("Tongue", nearest_vowel(formants[0], formants[1], body_name, body_scale), None, GREEN, true) } else { s("Tongue", "-".into(), None, GREEN, false) },
            s("Jaw", format!("{:.1}", a.jaw), Some("cm"), RED, false),
            s("Lips", format!("{:.1}", a.lip_ap), Some("cm"), PINK, false),
            if f.velum_port > 0.02 { s("Soft palate", format!("{:.2}", f.velum_port), Some("cm²"), WHITE, false) } else { s("Soft palate", "Shut".into(), None, WHITE, false) },
        ],
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// The nod, tilt and brow against CHIMERA's expression.ts on the same 240 frames: a low note, a
    /// high one held long with vibrato, a step down, silence, then a 32-step beat that wraps.
    #[test]
    fn the_head_moves_as_the_web_views() {
        // every 12th frame of expression.ts (nod, tilt, brow)
        #[rustfmt::skip]
        const WEB: [[f64; 3]; 20] = [[0.000000000, 0.000343266, 0.000000000],
         [0.000000000, 0.029100770, 0.000000000],
         [0.128990727, 0.002171713, 0.941183528],
         [0.129922947, -0.014482729, 0.999796532],
         [0.130000476, -0.037448725, 0.999999296],
         [0.129999990, 0.032176730, 0.999999997],
         [0.130000000, 0.050624926, 1.000000000],
         [0.122578298, 0.016802710, 0.960933504],
         [0.112309624, -0.043736068, 0.877762945],
         [-0.085720394, 0.001945234, -0.683328219],
         [-0.091032973, -0.002157636, -0.699942326],
         [-0.090999538, 0.063855129, -0.699999800],
         [-0.044096129, 0.008420380, -0.328824691],
         [-0.027396121, 0.000072226, -0.072559988],
         [0.004371695, -0.000000136, -0.016011425],
         [0.004397157, -0.000000002, -0.003861595],
         [-0.001270847, -0.000000000, -0.000852118],
         [-0.025753081, -0.000000000, -0.000188032],
         [-0.011531399, -0.000000000, -0.000041492],
         [0.003822172, -0.000000000, -0.000010007]];
        let mut rng = Rng(1);
        let mut e = Expression::new(&mut rng);
        for i in 0..240usize {
            let t = i as f64 * 0.05;
            let on = t < 7.5;
            let f0 = if t < 1.5 {
                110.0
            } else if t < 5.5 {
                220.0 * 2f64.powf(0.5 * (2.0 * std::f64::consts::PI * 5.3 * t).sin() / 12.0 * if t > 2.5 { 1.0 } else { 0.0 })
            } else {
                98.0
            };
            let step = if t < 8.0 { -1 } else { (((t - 8.0) / 0.125 + 22.0).floor() as i32) % 32 };
            let (voicing, out_rms) = if on { (1.0, 0.1) } else { (0.0, 0.0) };
            let tele = Tele { f0, voicing, gate: voicing, out_rms, n_ph: 20, n_or: 24, ..Default::default() };
            e.update(Some(&tele), step, if i % 7 == 3 { 0.09 } else { 0.05 }, &mut rng);
            if i % 12 == 11 {
                for (a, b) in [e.nod, e.tilt, e.brow].iter().zip(WEB[i / 12]) {
                    assert!((a - b).abs() < 1e-8, "frame {i}: {a} for {b}");
                }
            }
        }
    }

    /// The head comes back to rest, so a silent voice's picture stops changing.
    #[test]
    fn the_head_settles_in_silence() {
        let mut rng = Rng(1);
        let mut e = Expression::new(&mut rng);
        let tele = |on: f64, f0| Tele { f0, voicing: on, gate: on, out_rms: 0.1 * on, n_ph: 20, n_or: 24, ..Default::default() };
        for i in 0..60 {
            e.update(Some(&tele(1.0, if i < 10 { 110.0 } else { 220.0 })), i / 3, 0.05, &mut rng);
        }
        assert!(e.nod.abs() > 0.02);
        for _ in 0..120 {
            e.update(Some(&tele(0.0, 0.0)), -1, 0.05, &mut rng);
        }
        assert!(e.nod.abs() < 1e-5 && e.tilt.abs() < 1e-5, "{} {}", e.nod, e.tilt);
    }
}
