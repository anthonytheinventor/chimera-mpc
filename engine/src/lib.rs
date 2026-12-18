//! CHIMERA's voice for the MPC: the engine with the settings that fit a 32-bit MPC, behind a
//! C interface the plugin's C++ calls (see `chimera_mpc.h`).
//!
//! Threads: `cm_new` and `cm_free` allocate and free, so the plugin calls them outside the audio
//! callback (`prepare`, the destructor). Everything else runs on the audio thread and allocates
//! nothing: the three preset body voices are built in `cm_new` and changing the body swaps one
//! in; the engine's own thread (`worker`) loads the dictionary, plans the lyrics and the spoken
//! lines, builds a blended body's voice, and frees what the audio thread hands back. The audio
//! thread only `try_lock`s what it shares with that thread.
//!
//! Every entry point catches a panic. After one the engine is marked failed and renders silence
//! from then on, so a bug can never take the MPC app down.
//!
//! Modes, as CHIMERA's own plugin has them:
//! - Sing: each note sings the next syllable of the chosen lyrics (CHIMERA's Singer).
//! - Play: notes sing one held posture, legato (the last key held sets the pitch).
//! - Speak: each note says the next line of the chosen text, its pitch moved by the key.
//! - Beatbox: the 16-step sequencer (its own tempo, or following the host's transport); notes
//!   below C3 hit drum sounds (General MIDI's map), notes from C3 up hum two octaves down.

mod close_mic;
mod limiter;
pub mod face;
pub mod head;
pub mod live;
mod live_font;
pub mod live_rich;
pub mod live3d;
pub mod pads;
pub mod texts;
mod worker;

use chimera::anatomy::human::{ArticKey, ArticPatch, BodyMix, HumanArtic, NEUTRAL};
use chimera::airway::network::{APPROX_KINETIC, APPROX_WALLS};
use chimera::control::score::{Gesture, Label};
use chimera::control::singer::Singer;
use chimera::engine::{Engine, default_f0};
use chimera::math::{exp, ln, midi_to_hz, pow};
use chimera::phonetics::beatbox::{BEAT_PRESETS, BeatStep, parse_beat};
use chimera::phonetics::planner::vowel_table;
use chimera::phonetics::sing::LiveSyllable;
use chimera::phonetics::vowel_data::VOWELS;
use chimera::voice::human_voice::{DEFAULT_SOURCE, HumanVoice, SCORE_GLIDE, SourcePatch, oversample_for};
use close_mic::CloseMic;
use std::ffi::{CStr, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use texts::{TextBank, Texts};
use worker::{Hub, Lyrics, Request, Speech, SylTexts, TRASH_ROOM, Trash, Voices};

/// The plugin's parameters, in the plugin's order (`src/CHIMERAMPC.cpp` declares the same list).
/// Values arrive in plain units.
pub mod p {
    pub const GAIN: usize = 0; // dB, on the voice's output level, before its limiter
    pub const BREATH: usize = 1; // cmH2O
    pub const PRESSED: usize = 2; // 0..1
    pub const BRIGHT: usize = 3; // 0..1
    pub const GLIDE: usize = 4; // s
    pub const BREATHY: usize = 5;
    pub const ROUGH: usize = 6;
    pub const FRY: usize = 7;
    pub const RING: usize = 8;
    pub const VIBRATO: usize = 9; // cents
    pub const VIBRATO_RATE: usize = 10; // Hz
    pub const BODY: usize = 11; // 0 male, 1 female, 2 child, 3 blend
    pub const BODY_FEMALE: usize = 12; // 0..1 (blend)
    pub const BODY_CHILD: usize = 13;
    pub const JAW: usize = 14; // cm
    pub const LIP_OPEN: usize = 15;
    pub const PROTRUDE: usize = 16;
    pub const ROUNDING: usize = 17; // 1 - lip width
    pub const ROOT: usize = 18;
    pub const TIP_CURL: usize = 19;
    pub const VELUM: usize = 20; // cm²
    pub const LARYNX: usize = 21; // cm
    pub const TWANG: usize = 22; // epilarynx 0..1
    pub const FALSE_FOLDS: usize = 23; // ventricular 0..1
    pub const TONGUE_FWD: usize = 24; // tongue body x (template cm)
    pub const TONGUE_UP: usize = 25; // tongue body y
    pub const TIP_FWD: usize = 26; // tongue tip x
    pub const TIP_UP: usize = 27; // tongue tip y
    pub const VOWEL_FRONT: usize = 28; // 0..1 of the body's F2 range
    pub const VOWEL_OPEN: usize = 29; // 0..1 of the body's F1 range
    pub const WHISPER: usize = 30; // 0/1
    pub const PITCH: usize = 31; // Hz
    pub const MODE: usize = 32; // 0 Sing, 1 Play, 2 Speak, 3 Beatbox
    pub const BREATHE: usize = 33; // 0/1: Play's held breath without a key
    pub const RESTART: usize = 34; // 0/1: lyrics and lines from their start when the transport starts
    pub const MPE: usize = 35; // 0/1: MPE (cm_mpe says which channels are note channels)
    pub const LYRICS: usize = 36; // slot 0..7
    pub const START_SYL: usize = 37; // where the lyrics start: 0..1 across the slot's syllables
    pub const SPEECH: usize = 38; // slot 0..7
    pub const START_LINE: usize = 39; // where the speech starts: 0..1 across the slot's lines
    pub const SPEECH_RATE: usize = 40; // x
    pub const IPA: usize = 41; // 0/1: the speech text is IPA
    pub const SPEAK: usize = 42; // momentary: say the next line
    pub const CONSONANT: usize = 43; // momentary: 0 none, 1.. worker::CONSONANTS (said in Speak)
    pub const PAD_VOWEL: usize = 44; // the vowel around it: worker::PAD_VOWELS
    pub const BEAT: usize = 45; // 0..6 a preset, 7 your beat (the C++ side writes a preset's steps)
    pub const TEMPO: usize = 46; // bpm
    pub const SWING: usize = 47; // 0..0.6
    pub const MIC: usize = 48; // 0/1: the close-mic sound in Beatbox
    pub const FOLLOW: usize = 49; // 0/1: follow the host's transport
    pub const PLAY_BEAT: usize = 50; // 0/1: the sequencer runs on its own tempo
    pub const STEP_1: usize = 51; // ..66: 0 rest, 1.. STEP_IDS
    pub const PAD: usize = 67; // momentary: 0 none, 1.. STEP_IDS
    // 68, 69: the screen's read-only displays (the C++ side's; the engine ignores them)
    pub const TYPE_INTO: usize = 70; // 0 speech, 1 lyrics
    pub const TYPE_SLOT: usize = 71; // 0..7
    pub const KEY: usize = 72; // momentary: 0 none, then texts::TextBank::key's keys
    // 73..83: the screen's read-only displays and the typing cursor (the C++ side's; ignored here)
    pub const PAD_NOTES: usize = 84; // Beatbox: pad 1's note 0..=PAD_BASE_MAX (chromatic), PAD_NOTES_CLASSIC or PAD_NOTES_LEARN
    pub const COUNT: usize = 85;
    // the plugin's parameters after these are its own: 85 Last Note, 86 and 87 the screen's Now
    // and Next (cm_now_next), 88..103 the steps' hum notes and 104..119 their accents (cm_step_notes)
}

const MODE_SING: i32 = 0;
const MODE_PLAY: i32 = 1;
const MODE_SPEAK: i32 = 2;
const MODE_BEATBOX: i32 = 3;

/// The steps' and pads' sounds, after "rest" / "none" (parameter value 0).
pub const STEP_IDS: [&str; 10] = ["B", "t", "Pf", "K", "^K", "!", "P!", "tss", "kch", "m"];
const STEPS: usize = 16;
/// An accented step's accent, as CHIMERA's ">" (beatbox::parse_beat); a pad's velocity is
/// multiplied by it, up to PAD_ACCENT_MAX.
pub const STEP_ACCENT: f64 = 1.3;
const PAD_ACCENT_MAX: f64 = 1.6;
/// The screen's NOW / NEXT: each at most this many bytes (one parameter's display text, which the
/// SDK framework keeps to 31), cut at a character boundary with "…"; the two with a line break.
pub const NOW_NEXT_TEXT: usize = 31;
const NOW_NEXT_BYTES: usize = 2 * NOW_NEXT_TEXT + 1;

/// The wheel's bend range each way (semitones) until cm_bend_range sets it, and its most, as
/// CHIMERA's plugin; an MPE note channel's.
const BEND_RANGE: f64 = 2.0;
const BEND_RANGE_MAX: f64 = 24.0;
const MPE_BEND_RANGE: f64 = 48.0;
/// MPE Bend Range's most, as the MPC's.
const MPE_BEND_RANGE_MAX: f64 = 96.0;

/// How MPE is set up (the MPC's MPE settings): the zone's main channel and its note channels
/// (0-based), a note's bend range, and whether pressure and slide move the voice. The default is
/// what CHIMERA MPC had before there were settings: the lower zone, 15 note channels, 48 semitones.
#[derive(Clone, Copy, PartialEq)]
struct Mpe {
    main: u8,
    first: u8,
    last: u8,
    range: f64,
    press: bool,
    slide: bool,
}

impl Mpe {
    fn new(upper: bool, channels: i32, range: f32, press: bool, slide: bool) -> Self {
        let n = channels.clamp(1, 15) as u8;
        let (main, first, last) = if upper { (15, 15 - n, 14) } else { (0, 1, n) };
        let range = if range.is_finite() { (range as f64).clamp(0.0, MPE_BEND_RANGE_MAX) } else { MPE_BEND_RANGE };
        Mpe { main, first, last, range, press, slide }
    }

    fn is_note_channel(&self, ch: usize) -> bool {
        (self.first as usize..=self.last as usize).contains(&ch)
    }
}

impl Default for Mpe {
    fn default() -> Self {
        Mpe::new(false, 15, MPE_BEND_RANGE as f32, true, true)
    }
}
/// Full pressure raises the breath by this fraction of the Breath parameter; the breath's most;
/// how far a full slide moves the brightness from where the note started; the glide of pressure
/// and brightness to a new value (s). As CHIMERA's plugin.
const PRESSURE_DEPTH: f64 = 0.75;
const BREATH_MAX: f64 = 22.0;
const SLIDE_DEPTH: f64 = 1.0;
const EXPR_GLIDE: f64 = 0.012;
/// Pad pressure reaches the breath over this time constant (s). The MPC's pads send pressure in big
/// jumps (0 to 127 in one message); taken at EXPR_GLIDE, such a jump on a held note blew the folds open
/// in one oversized pulse, and the output limiter turned it into a crackle.
const PRESS_GLIDE: f64 = 0.12;
/// Most keys held at once that legato falls back through.
const MAX_KEYS: usize = 16;
/// Lyrics and speech slots.
pub const SLOTS: usize = 8;
/// What a slot sings before its lyrics are ready, or when it is empty: CHIMERA's default.
pub const DEFAULT_LYRICS: &str = "Hello there, I am a voice made of air.";
/// Speak: the key that speaks at the body's natural pitch, and how far a key moves it
/// (semitones); a line's time 0 comes this long after its note (s). As CHIMERA's plugin.
const SPEECH_ROOT: f64 = 60.0;
const SPEECH_RANGE: f64 = 24.0;
const SPEECH_LEAD: f64 = 0.03;
/// Beatbox: notes from this one up hum, this many semitones down; a hum's tag and longest length;
/// a pad hit's length (s). As CHIMERA's plugin.
const HUM_FROM: u8 = 60;
/// The MPC's pads 1-16 in Beatbox each play the sound of the BEATBOX square with the same number.
/// Which notes the pads send depends on the plugin track's Pad Perform settings and the pad bank,
/// so Pad 1 Note (p::PAD_NOTES) says it: a chromatic layout from that note (36, Chromatic C1, by
/// default), the classic MPC layout, or Learn (the next note in Beatbox is pad 1's). Pad notes
/// come first; other keys below C3 keep the General MIDI drum map, and keys from C3 up hum.
pub const PAD_NOTE_FIRST: u8 = 36;
/// Pad 1 Note's highest chromatic start (pad 16 is then note 127), and its last two choices.
pub const PAD_BASE_MAX: u8 = 112;
pub const PAD_NOTES_CLASSIC: u8 = 113;
pub const PAD_NOTES_LEARN: u8 = 114;
/// Custom: each pad's own note, from a table (the plugin's Pad Map 1-16, which Learn All fills).
pub const PAD_NOTES_CUSTOM: u8 = 115;
/// Learn All: the next 16 notes in Beatbox are pads 1 to 16, in order (any layout: Pad Perform's
/// scales, a bank, a hand-made map). The plugin then writes them to Pad Map and picks Custom.
pub const PAD_NOTES_LEARN_ALL: u8 = 116;
/// How the plugin maps the pads (its Pads parameter, cm_pad_layout): by Pad 1 Note as above; Auto
/// (pads.rs works the layout out from the notes); Learn 4 (the next four notes are pads 1 to 4, and
/// pads.rs finds the layout they begin; if the MPC has none, the learning goes on to pad 16); or
/// learned from four, by Pad Map, which a later note can still correct.
pub const PADS_BY_NOTE: i32 = 0;
pub const PADS_AUTO: i32 = 1;
pub const PADS_LEARN_4: i32 = 2;
pub const PADS_FROM_4: i32 = 3;
/// The classic MPC note map (Akai's "Classic MPC" pad note preset, the MPC 3000 / 2000 drum
/// layout), pads A01-A16. A learned pad 1 sending note 37 picks it.
pub const CLASSIC_PADS: [u8; 16] = [37, 36, 42, 82, 40, 38, 46, 44, 48, 47, 45, 43, 49, 55, 51, 53];

/// The BEATBOX square (0..16) a note plays with Pad 1 Note at `setting`, if it is a pad's.
pub fn pad_square(note: u8, setting: u8) -> Option<usize> {
    match setting {
        0..=PAD_BASE_MAX => (setting..setting + STEPS as u8).contains(&note).then(|| (note - setting) as usize),
        PAD_NOTES_CLASSIC => CLASSIC_PADS.iter().position(|&n| n == note),
        _ => None,
    }
}

/// The square a note plays with a table of the pads' notes (Custom).
pub fn pad_square_in(note: u8, map: &[u8; STEPS]) -> Option<usize> {
    map.iter().position(|&n| n == note)
}

/// Pad 1 Note's setting when pad 1 sends `note`: 37 (classic MPC pad A01) is the classic layout,
/// any other note starts a chromatic one (at most PAD_BASE_MAX).
pub fn learned_pad_notes(note: u8) -> u8 {
    if note == CLASSIC_PADS[0] { PAD_NOTES_CLASSIC } else { note.min(PAD_BASE_MAX) }
}
/// Beatbox's own beat while it follows the MPC's transport: each step is scheduled this long
/// before its point on the timeline, so its sound has room for its set-up (a mouth sound needs 100
/// to 174 ms before its hit) and the hit lands on the step. CHIMERA's desktop plugin instead lands
/// every hit this long after its point and reports that as latency; the MPC does not compensate a
/// plugin's latency, so on the MPC that only made the voice late (and with it, live playing).
/// Notes the voice receives (pads, drum keys, Sing's notes) can't be seen coming: they sound as
/// soon as the mouth can make them, with the transport running or not.
pub const BEAT_LOOKAHEAD: f64 = 0.18;

/// How hard a key is played, as the breath it sends: CHIMERA's Singer's curve (0.62 at the
/// softest, 1 near velocity 96, up to 1.14 at 127), used in Play too.
fn breath_for_velocity(velocity: u8) -> f64 {
    let v = velocity as f64;
    0.62 + 0.4 * (v / 96.0).clamp(0.0, 1.0) + 0.12 * ((v - 96.0) / 31.0).max(0.0)
}
const HUM_DOWN: u8 = 24;
const HUM_TAG: f64 = -1.0;
const HUM_LEN: f64 = 3600.0;
const BEAT_HIT_LEN: f64 = 0.18;

/// The output tone of a voice at 1x, by mode (nothing when oversampled: HQ, or a rate below 40 kHz,
/// keeps CHIMERA's own output filters). Geometry every 4 samples
/// steps the airway's coefficients at fs/4, which the jet's flow turns into a tone there (a
/// "chirp") at consonant onsets, releases and closures: both tones keep a notch on it.
/// - Sing, Play and Speak (beat-lab air study, fitted to CHIMERA's desktop plugin, 2x): the 1x
///   airway loses the top octave and puts a bump near 5.3 kHz; a +12 dB high shelf from 11.5 kHz, a
///   cut on the bump, a narrow cut beside the notch (it and the shelf leave the chirp out), a zero at
///   Nyquist, and the turbulence noise as the network makes it. The voice's 4-16 kHz spectrum comes
///   within 2 dB of the desktop's on average (7.9 dB with the beatbox tone).
/// - Beatbox ("fix C"): the shelf would lift the click before each hit, so the hits keep the darker
///   tone: 10 dB off the airway's whistles near 10 kHz, the Nyquist zero, and the noise at its 96 kHz
///   design level (the network's noise grows as 1/fs^2 at a lower rate: bright hiss).
/// The frequencies were fitted at 44.1 kHz and move with the rate (the 1x airway's do).
pub(crate) fn set_tone(v: &mut HumanVoice, fs: f64, beatbox: bool) {
    if (v.fs - fs).abs() > 1.0 {
        return;
    }
    let k = fs / 44100.0;
    if beatbox {
        v.airway.net.noise_scale = fs / 96000.0;
        v.set_output_filters(fs / 4.0, 1500.0, 0.0, 0);
        v.add_output_nyquist_zero(0.8);
        v.add_output_peak(10300.0 * k, 2.0, -10.0);
    } else {
        v.airway.net.noise_scale = 1.0;
        v.set_output_filters(fs / 4.0, 1431.0 * k, 0.0, 0);
        v.add_output_nyquist_zero(0.8);
        v.add_output_peak(5259.0 * k, 4.08, -11.7);
        v.add_output_peak(11411.0 * k, 4.0, -21.6);
        v.add_output_shelf(11459.0 * k, 1.0, 12.0);
    }
}

/// A voice with the MPC settings: 1x at 44.1 and 48 kHz, lean trachea and nose sections,
/// the geometry every 4 control steps and every 4 samples, no second geometry pass after a
/// contact correction, the cheaper arithmetic and the single-precision (NEON) airway.
/// HQ: plain 2x at 44.1 and 48 kHz, as CHIMERA's desktop plugin runs, without the 1x tone filters
/// (set_tone) but with fix C, and a small shelf at the top; about twice the standard voice's
/// instructions. (The fork's lean 2x step was tried for HQ and left out: geometry every 16 samples
/// puts a click on the kick's release and a buzz at 5.5 kHz on hums that the desktop does not
/// have; click study 2026-11-28.)
pub(crate) fn mpc_voice(fs: f64, body: BodyMix, hq: bool) -> Box<HumanVoice> {
    let os = if fs >= 40000.0 { if hq { 2 } else { 1 } } else { oversample_for(fs) };
    let mut v = Box::new(HumanVoice::with_sections(fs, body.body(), os, 2.0, 1.4));
    v.set_anat_every(4);
    v.set_geo_every(4);
    v.set_contact_reapply(false);
    v.airway.net.approx = APPROX_WALLS | APPROX_KINETIC;
    v.set_fast_airway(true);
    v.set_scope(false); // nothing here shows it; the rest of the telemetry: ChimeraMpc::render
    if os == 1 || hq {
        // what the anatomy every 4 control steps leaves (beat-lab "fix C"), at 1x and in HQ alike:
        // a closure's slew limits taken in 4 steps and the tongue kept out of the palate between
        // anatomy passes (the ticks before a hit, clicks on plosives and late releases; the desktop
        // runs the anatomy every step and has none of them)
        v.set_slew_substeps(4);
        v.contact_predict = true;
    }
    set_tone(&mut v, fs, false);
    if hq && os == 2 {
        // HQ's one filter (fitted to the desktop plugin like set_tone's): with fix C the MPC
        // settings at 2x come within 0.2 dB of the desktop up to 16 kHz and 1.6 dB bright at
        // 20 kHz; this shelf takes the top down to match
        v.add_output_shelf(19465.0 * fs / 44100.0, 1.0, -2.65);
    }
    v.set_source(&SourcePatch::f0(default_f0(body)));
    // a voice's first control step sizes some of its buffers: do it here, not on the audio thread
    v.render(&mut [0.0; 128]);
    v
}

pub(crate) const BODIES: [BodyMix; 3] = [BodyMix::MALE, BodyMix::FEMALE, BodyMix::CHILD];
const BODY_NAMES: [&str; 3] = ["male", "female", "child"];

// ---------------------------------------------------------------- the vowel pad

/// The articulators the vowel pad sets, in the order `cm_vowel_posture` returns them.
const PAD_KEYS: [ArticKey; 9] = [ArticKey::TbX, ArticKey::TbY, ArticKey::Jaw, ArticKey::LipAp, ArticKey::LipProt, ArticKey::LipWidth, ArticKey::Root, ArticKey::Larynx, ArticKey::TtCurl];
/// The vowels the pad leaves out (Mandarin and Finnish only, as CHIMERA's own pad).
pub(crate) const NOT_ON_THE_MAP: [&str; 7] = ["ɿ", "ʅ", "u̠", "ʊ̠", "æ̞", "u̝", "ɑ̠"];

#[derive(Clone, Copy)]
struct PadVowel {
    f1: f64,
    f2: f64,
    artic: [f64; 9],
}

/// One body's pad: its calibrated vowels and the pad's F1 and F2 ranges (Hz).
struct Pad {
    vowels: Vec<PadVowel>,
    f1: (f64, f64),
    f2: (f64, f64),
}

fn pad_for(b: usize) -> Pad {
    let table = vowel_table().get(BODY_NAMES[b]);
    let mut vowels = Vec::new();
    for v in VOWELS {
        if NOT_ON_THE_MAP.contains(&v.ipa) {
            continue;
        }
        let Some(t) = table.and_then(|t| t.get(v.ipa)) else { continue };
        if t.formants.len() < 2 {
            continue;
        }
        let mut artic = [0.0; 9];
        for (i, k) in PAD_KEYS.iter().enumerate() {
            artic[i] = t.artic.get(*k).unwrap_or(NEUTRAL.get(*k));
        }
        vowels.push(PadVowel { f1: t.formants[0], f2: t.formants[1], artic });
    }
    // CHIMERA's pad ranges per body (VowelMap.tsx)
    let (f1, f2) = [((230.0, 950.0), (700.0, 2700.0)), ((280.0, 1150.0), (800.0, 3200.0)), ((300.0, 1250.0), (900.0, 3500.0))][b];
    Pad { vowels, f1, f2 }
}

impl Pad {
    /// The pad's posture at (front, open), 0..1 each: CHIMERA's own blend of the four nearest
    /// calibrated vowels (inverse distance cubed in log formants, F1 counted 2.2 times).
    fn posture(&self, front: f64, open: f64) -> [f64; 9] {
        let lerp_log = |r: (f64, f64), u: f64| exp(ln(r.0) + u.clamp(0.0, 1.0) * (ln(r.1) - ln(r.0)));
        let f2 = lerp_log(self.f2, front);
        let f1 = lerp_log(self.f1, open);
        let mut best = [(0.0f64, 0usize); 4];
        let mut n = 0;
        for (i, v) in self.vowels.iter().enumerate() {
            let d = ((ln(f1 / v.f1) * 2.2).powi(2) + ln(f2 / v.f2).powi(2)).sqrt();
            let w = 1.0 / (d + 0.02).powi(3);
            let mut j = n.min(3);
            if n < 4 {
                n += 1;
            } else if w <= best[3].0 {
                continue;
            }
            while j > 0 && best[j - 1].0 < w {
                best[j] = best[j - 1];
                j -= 1;
            }
            best[j] = (w, i);
        }
        let mut out = [0.0; 9];
        if n == 0 {
            for (i, k) in PAD_KEYS.iter().enumerate() {
                out[i] = NEUTRAL.get(*k);
            }
            return out;
        }
        let sum: f64 = best[..n].iter().map(|b| b.0).sum();
        for (w, i) in &best[..n] {
            for (o, a) in out.iter_mut().zip(self.vowels[*i].artic.iter()) {
                *o += a * w / sum;
            }
        }
        out
    }
}

// ---------------------------------------------------------------- the face on the screen

pub use face::VELUM_FRAMES;

/// The upper incisor's edge in the male body (cm): the lips frames follow the lower lip tucking
/// under it.
fn male_incisor() -> (f64, f64) {
    let t = chimera::anatomy::human::HumanVocalTract::new(chimera::anatomy::human::BODY_MALE);
    t.palate().last().map_or((7.1, 7.95), |q| (q.x, q.y))
}

// ---------------------------------------------------------------- the engine

/// Which voice the engine is playing.
#[derive(Clone, Copy, PartialEq)]
enum Playing {
    Preset(usize),
    Blend((f32, f32)),
}

/// The host's transport this block.
#[derive(Clone, Copy, Default)]
struct Transport {
    playing: bool,
    bpm: Option<f64>,
    beats: Option<f64>,
}

/// Sing's slide from note to note, as CHIMERA's plugin (SingGlide): Glide sets it between notes
/// that overlap, and back to a key still down; a note after a silence takes its pitch in 30 ms.
#[derive(Clone, Copy, PartialEq)]
enum SingGlide {
    Off,
    On,
    /// the last key let go during a slide: it ends at the Glide it had
    Tail(f64),
}

pub struct ChimeraMpc {
    engine: Engine,
    fs: f64,
    /// the preset voices not playing (the playing one's entry is None)
    voices: [Option<Box<HumanVoice>>; 3],
    playing: Playing,
    pads: [Pad; 3],
    singer: Singer,
    hub: Arc<Hub>,
    /// the worker thread, joined when the engine is freed (it runs code in this library: the host
    /// may unload the library right after closing the plugin)
    worker: Option<std::thread::JoinHandle<()>>,
    /// what goes back to the worker to be freed, while the trash is locked (room reserved)
    to_trash: Vec<Trash>,
    /// each slot's syllables once ready (moved in, never freed here)
    lyrics: Lyrics,
    /// each slot's syllables' texts, for the screen (all slots stay here; the singer takes none)
    syl_texts: SylTexts,
    /// the syllable last sung (the Singer's sung(), kept after its note ends) and the line last
    /// said, for the screen's NOW
    sing_now: Option<usize>,
    speech_said: Option<usize>,
    /// GPU Face (live_rich.rs): the line being said (slot, body, line, its start on the voice
    /// clock), a count of notes sung and lines said (the words' keys), the telemetry kept for it
    /// and when it was last published (voice clock)
    speech_line: Option<(usize, usize, usize, f64)>,
    mouth_key: u32,
    live_tele: chimera::voice::human_voice::VoiceTelemetry,
    live_tele_at: f64,
    /// samples the airway's telemetry still runs: cm_live_publish asks for it each block, and
    /// without it (GPU Face off) nothing reads it
    live_left: usize,
    /// the screen's "NOW\nNEXT" and a serial that moves when it changes
    now_next: [u8; NOW_NEXT_BYTES],
    now_next_len: usize,
    now_next_serial: u32,
    /// each step's hum note (MIDI, 0: the hum's own note) and accent (0 / 1), from cm_step_notes;
    /// `steps_dirty` when they changed and the sequencer has not had them yet
    step_notes: [f32; STEPS],
    step_accents: [f32; STEPS],
    steps_dirty: bool,
    /// the slot the singer holds (its Vec is in the singer, the slot's entry is empty)
    sung_slot: Option<usize>,
    /// the Singer's own first lyrics ("ah"), parked: dropping them would free on the audio thread
    first_lyrics: Vec<LiveSyllable>,
    speech: Option<Speech>,
    speech_cursor: usize,
    /// the last drum sound heard (1.. STEP_IDS, for the screen's pads) and a count of hits
    hit_pad: i32,
    /// the BEATBOX square last heard (1..16: a pad hit, or the beat reaching that step) and a count
    step_lit: i32,
    step_serial: i32,
    /// the last note played (any mode; -1 none) and a count of notes, for the screen
    last_note: i32,
    note_serial: i32,
    /// Pad 1 Note learned while the parameter says Learn (the plugin then writes it there)
    pad_learned: Option<u8>,
    /// Custom: each pad's note (the plugin's Pad Map 1-16, passed each block)
    pad_map: [u8; STEPS],
    /// Learn All: the pads learned so far, in order, and how many
    learn_map: [u8; STEPS],
    learn_next: usize,
    /// How the pads are mapped (PADS_*), Auto's window, and the window the plugin last passed
    pad_layout: i32,
    auto: pads::Auto,
    auto_told: u16,
    /// Moves when Learn 4 (or a note that corrects it) has filled pad_map: the plugin saves it
    fit_serial: i32,
    hit_serial: i32,
    /// the voice clock up to which the sequencer's hits have been looked at
    hit_clock: f64,
    /// the playing voice's own output level (its body's), and the Gain on it now (linear, smoothed)
    base_gain: f64,
    gain_now: f64,
    /// the request last sent to the worker
    sent: Option<Request>,
    /// the voices' quality (all of them: the playing one and the parked presets), and the HQ
    /// switch (cm_set_hq): the worker builds them all again when the two differ
    hq: bool,
    hq_wanted: bool,
    params: [f32; p::COUNT],
    /// the parameters as last applied (NaN: never)
    applied: [f32; p::COUNT],
    mode: i32,
    keys: [u8; MAX_KEYS],
    /// Play: each held key's velocity (the sounding key's sets the breath)
    key_velocity: [u8; 128],
    n_keys: usize,
    /// Beatbox: the keys humming (newest last)
    hums: [u8; MAX_KEYS],
    n_hums: usize,
    key_bend: f64,
    /// MIDI expression: each channel's bend (0..1, 0.5 at rest), pressure and slide (CC 74), the
    /// slide where the sounding note started, each key's pressure, each key's channel
    bend: [f32; 16],
    last_bend: f32,
    /// the wheel's range each way, semitones (the plugin's Bend Range)
    bend_range: f64,
    /// Sing's slide between notes
    sing_glide: SingGlide,
    pressure: [f32; 16],
    slide: [f32; 16],
    slide_origin: [f32; 16],
    key_pressure: [f32; 128],
    note_channel: [u8; 128],
    /// the note whose channel the expression follows, and that channel
    expr_note: Option<u8>,
    expr_channel: u8,
    /// Speak and Beatbox: the last key down
    last_on: Option<u8>,
    /// the breath and brightness sent to the voice, gliding to where the expression puts them
    expr_now: (f64, f64),
    /// the pad pressure the breath follows, glided toward the pressure at PRESS_GLIDE
    press_sm: f64,
    /// MPE's zone, bend range and Press / Slide switches (cm_mpe)
    mpe: Mpe,
    /// the MPE switch as the bend last saw it
    mpe_seen: f32,
    transport: Transport,
    following: bool,
    /// the steps follow_first played, with their hit times (the tests read them)
    #[cfg(test)]
    first_hits: Vec<(i64, f64)>,
    close_mic: CloseMic,
    /// the output limiter, with lookahead (the voice runs limiter::HEADROOM lower)
    limiter: limiter::Limiter,
    /// the screen's face: its smoothed output level and the frames last picked
    face: face::FaceState,
    incisor: (f64, f64),
    texts: Texts,
    /// keys typed while the bank was locked, to type at the next block
    pending_keys: [u8; 32],
    n_pending: usize,
    /// what the typed slot ends with, for the screen, and a serial that moves when it changes
    preview: [u8; texts::PREVIEW_BYTES],
    preview_len: usize,
    preview_serial: u32,
    preview_dirty: bool,
    /// the typing cursor, in characters before the end of the slot (0: at the end)
    text_cursor: usize,
    failed: bool,
}

impl ChimeraMpc {
    fn new(fs: f64, content: Option<String>, texts: Texts) -> ChimeraMpc {
        let mut engine = Engine::new(fs);
        let mut male = mpc_voice(fs, BODIES[0], false);
        // the engine's own first voice (CHIMERA's default settings) is not used: freed here
        engine.install_voice(&mut male, BODIES[0]);
        drop(male);
        let base_gain = engine.voice().output_gain;
        // the playing voice runs limiter::HEADROOM lower: the plugin's own limiter makes it up
        engine.voice_mut().output_gain = base_gain * limiter::HEADROOM;
        let hub = Hub::new();
        let worker = worker::start(hub.clone(), fs, content, texts.clone());
        let mut e = ChimeraMpc {
            worker,
            engine,
            fs,
            voices: [None, Some(mpc_voice(fs, BODIES[1], false)), Some(mpc_voice(fs, BODIES[2], false))],
            hq: false,
            hq_wanted: false,
            playing: Playing::Preset(0),
            pads: [pad_for(0), pad_for(1), pad_for(2)],
            singer: Singer::new(),
            hub,
            to_trash: Vec::with_capacity(TRASH_ROOM),
            lyrics: Vec::new(),
            syl_texts: Vec::new(),
            sing_now: None,
            speech_said: None,
            speech_line: None,
            mouth_key: 0,
            live_tele: {
                let mut t = chimera::voice::human_voice::VoiceTelemetry::default();
                t.reserve(live_rich::MAXN, &mut Vec::new());
                t
            },
            live_tele_at: f64::NEG_INFINITY,
            live_left: 0,
            now_next: [0; NOW_NEXT_BYTES],
            now_next_len: 0,
            now_next_serial: 0,
            step_notes: [0.0; STEPS],
            step_accents: [0.0; STEPS],
            steps_dirty: false,
            sung_slot: None,
            first_lyrics: Vec::new(),
            speech: None,
            speech_cursor: 0,
            hit_pad: 0,
            step_lit: 0,
            step_serial: 0,
            last_note: -1,
            note_serial: 0,
            pad_learned: None,
            pad_map: core::array::from_fn(|i| PAD_NOTE_FIRST + i as u8),
            learn_map: [0; STEPS],
            learn_next: 0,
            pad_layout: PADS_BY_NOTE,
            auto: pads::Auto::new(),
            auto_told: pads::AUTO_FIRST,
            fit_serial: 0,
            hit_serial: 0,
            hit_clock: 0.0,
            base_gain,
            gain_now: 1.0,
            sent: None,
            params: defaults(),
            applied: [f32::NAN; p::COUNT],
            mode: MODE_SING,
            keys: [0; MAX_KEYS],
            key_velocity: [100; 128],
            n_keys: 0,
            hums: [0; MAX_KEYS],
            n_hums: 0,
            key_bend: 1.0,
            bend: [0.5; 16],
            last_bend: 0.5,
            bend_range: BEND_RANGE,
            sing_glide: SingGlide::Off,
            pressure: [0.0; 16],
            slide: [0.5; 16],
            slide_origin: [0.5; 16],
            key_pressure: [0.0; 128],
            note_channel: [0; 128],
            expr_note: None,
            expr_channel: 0,
            last_on: None,
            expr_now: (f64::NAN, f64::NAN),
            press_sm: 0.0,
            mpe: Mpe::default(),
            mpe_seen: f32::NAN,
            transport: Transport::default(),
            following: false,
            #[cfg(test)]
            first_hits: Vec::new(),
            close_mic: CloseMic::new(fs),
            limiter: limiter::Limiter::new(fs),
            face: face::FaceState::new(),
            incisor: male_incisor(),
            texts,
            pending_keys: [0; 32],
            n_pending: 0,
            preview: [0; texts::PREVIEW_BYTES],
            preview_len: 0,
            preview_serial: 0,
            preview_dirty: true,
            text_cursor: 0,
            failed: false,
        };
        e.apply_params();
        e.send_request();
        e
    }

    /// The preset body nearest the voice playing (for the vowel pad and the spoken lines).
    fn preset(&self) -> usize {
        match self.playing {
            Playing::Preset(b) => b,
            Playing::Blend((f, c)) => {
                let mix = BodyMix::new(f as f64, c as f64);
                BODIES.iter().position(|x| x.preset() == Some(mix.nearest())).unwrap_or(0)
            }
        }
    }

    /// Play `voice` (built for `what`); the voice it replaces goes back to its slot or out.
    fn install(&mut self, mut voice: Box<HumanVoice>, what: Playing) {
        let mix = match what {
            Playing::Preset(b) => BODIES[b],
            Playing::Blend((f, c)) => BodyMix::new(f as f64, c as f64),
        };
        // the outgoing voice gets its own level back (Gain is on the playing one only)
        self.engine.voice_mut().output_gain = self.base_gain;
        self.engine.install_voice(&mut voice, mix);
        self.engine.voice_mut().carry_pitch(&voice);
        // the mode's tone (a voice is built with Sing's)
        set_tone(self.engine.voice_mut(), self.fs, self.mode == MODE_BEATBOX);
        self.base_gain = self.engine.voice().output_gain;
        self.engine.voice_mut().output_gain = self.base_gain * self.gain_now * limiter::HEADROOM;
        // what is sounding carries on in the new voice (a Blend arrives whenever the worker has
        // built it, in the middle of a held note): the old score's gestures move onto the new
        // clock, so a held Sing note, a hum, a line being said and its tags (a key's release)
        // all continue. While the sequencer runs it schedules its own hits again (install_voice),
        // so the old score's hits not yet begun stay behind.
        let delta = self.engine.voice().clock - voice.clock;
        let now = voice.clock;
        let beat_runs = {
            let b = self.engine.beat();
            b.playing || b.following()
        };
        let incoming = self.engine.voice_mut();
        for g in voice.score.gestures() {
            if g.end() <= now || (beat_runs && g.tag.is_none() && now < g.t0 - g.ramp_in) {
                continue;
            }
            let mut g = *g;
            g.t0 += delta;
            g.t1 += delta;
            incoming.score.add(g);
        }
        self.singer.rebase(delta);
        // Play: the held key's pitch (install_voice starts the new voice at the body's own), or
        // with no key the pitch the outgoing voice had (the Pitch knob's or the last key's: the
        // Breathe drone keeps it)
        if self.mode == MODE_PLAY {
            let f0 = if self.n_keys > 0 { midi_to_hz(self.keys[self.n_keys - 1] as f64) } else { voice.source.f0 };
            self.engine.set_source(&SourcePatch::f0(f0));
        }
        // the new voice's clock starts at zero: the beat's hits are looked at from there
        self.hit_clock = self.engine.clock();
        // the outgoing voice is parked (a preset) or thrown out (a blend): what it still had
        // scheduled (beat hits, a pad, a line) must not play when it comes back
        voice.cancel_score();
        match self.playing {
            Playing::Preset(b) => self.voices[b] = Some(voice),
            Playing::Blend(_) => self.trash(Trash::Voice(voice)),
        }
        self.playing = what;
        self.singer.body = mix;
        // the new voice took over the source and posture; the parameters set the rest again
        // (the lyrics stay: the singer keeps its syllables)
        // (the lyrics stay: the singer keeps its syllables; the momentary controls keep what they
        // had, or a held pad, consonant or key would act again)
        // (and the start syllable, speech slot and start line keep theirs, or a body change
        // would send Sing and Speak back to where they start; Pad 1 Note keeps its, or a Learn
        // or Learn All under way would start over)
        let kept = self.applied;
        self.applied = [f32::NAN; p::COUNT];
        for i in [p::LYRICS, p::SPEAK, p::CONSONANT, p::PAD, p::KEY, p::START_SYL, p::SPEECH, p::START_LINE, p::PAD_NOTES] {
            self.applied[i] = kept[i];
        }
    }

    fn trash(&mut self, t: Trash) {
        if self.to_trash.len() < TRASH_ROOM {
            self.to_trash.push(t);
        } else {
            // the worker has not taken anything for a long time: leak rather than free here
            std::mem::forget(t);
        }
    }

    /// Hand the trash to the worker and send it the request, if their locks are free.
    fn talk_to_worker(&mut self) {
        if !self.to_trash.is_empty()
            && let Ok(mut t) = self.hub.trash.try_lock()
        {
            while let Some(x) = self.to_trash.pop() {
                if t.len() == t.capacity() {
                    self.to_trash.push(x);
                    break;
                }
                t.push(x);
            }
        }
        self.send_request();
        // what the worker has made
        let Ok(mut o) = self.hub.out.try_lock() else { return };
        let lyrics = o.lyrics.take();
        let speech = o.speech.take();
        let blend = o.blend.take();
        let voices = o.voices.take();
        drop(o);
        if let Some(v) = voices {
            self.take_voices(v);
        }
        if let Some((mut l, texts)) = lyrics {
            // the texts come with their syllables: the screen's NOW starts over
            let old = core::mem::replace(&mut self.syl_texts, texts);
            if !old.is_empty() {
                self.trash(Trash::Texts(old));
            }
            self.sing_now = None;
            match self.sung_slot {
                Some(s) if s < l.len() => {
                    // the singer takes the slot's new syllables; its old ones go out
                    let new = core::mem::take(&mut l[s]);
                    let old = self.singer.set_syllables(new);
                    self.trash(Trash::Syllables(old));
                    self.singer.set_cursor(self.start_syl());
                }
                _ => self.applied[p::LYRICS] = f32::NAN,
            }
            let old = core::mem::replace(&mut self.lyrics, l);
            if !old.is_empty() {
                self.trash(Trash::Lyrics(old));
            }
        }
        if let Some(s) = speech {
            // the line last said stays NOW unless the slot's lines changed (typed)
            let slot = self.speech_slot();
            if self.speech.as_ref().is_none_or(|o| o.texts.get(slot) != s.texts.get(slot)) {
                self.speech_said = None;
            }
            let first = self.speech.is_none();
            self.speech_line = None;
            if let Some(old) = self.speech.replace(s) {
                self.trash(Trash::Speech(old));
            }
            // the first lines: Start Line can point among them now
            self.speech_cursor = if first { self.start_line() } else { self.speech_cursor.min(self.lines_len().saturating_sub(1)) };
        }
        if let Some((mix, hq, v)) = blend {
            if hq == self.hq && self.wanted_blend() == Some(mix) && self.playing != Playing::Blend(mix) {
                self.install(v, Playing::Blend(mix));
            } else {
                self.trash(Trash::Voice(v));
            }
        }
    }

    /// HQ switched: the worker's voices at the new quality replace every voice at once. The
    /// playing one changes over as at a body change (what is sounding carries on); a Blend that
    /// has none in the set keeps playing until its own arrives.
    fn take_voices(&mut self, v: Voices) {
        let Voices { hq, mut presets, blend } = v;
        self.hq = hq;
        match (blend, self.playing) {
            (Some((mix, b)), _) if self.wanted_blend() == Some(mix) => self.install(b, Playing::Blend(mix)),
            (b, Playing::Preset(i)) => {
                if let Some((_, b)) = b {
                    self.trash(Trash::Voice(b));
                }
                if let Some(n) = presets[i].take() {
                    self.install(n, Playing::Preset(i));
                }
            }
            (b, Playing::Blend(_)) => {
                if let Some((_, b)) = b {
                    self.trash(Trash::Voice(b));
                }
            }
        }
        // the parked presets: the new ones take their places (the playing body's slot stays
        // empty: install parked the outgoing voice there)
        for (i, n) in presets.iter_mut().enumerate() {
            let n = n.take();
            let old = if self.playing == Playing::Preset(i) {
                if let Some(n) = n {
                    self.trash(Trash::Voice(n));
                }
                self.voices[i].take()
            } else {
                match n {
                    Some(n) => self.voices[i].replace(n),
                    None => None,
                }
            };
            if let Some(old) = old {
                self.trash(Trash::Voice(old));
            }
        }
    }

    fn wanted_blend(&self) -> Option<(f32, f32)> {
        (self.params[p::BODY].round() as i32 == 3).then(|| (self.params[p::BODY_FEMALE], self.params[p::BODY_CHILD]))
    }

    fn send_request(&mut self) {
        let r = Request { speech_rate: self.params[p::SPEECH_RATE], ipa: self.params[p::IPA] >= 0.5, blend: self.wanted_blend(), hq: self.hq_wanted };
        if self.sent == Some(r) {
            return;
        }
        if let Ok(mut q) = self.hub.request.try_lock() {
            *q = Some(r);
            self.sent = Some(r);
        }
    }

    // --- lyrics and lines

    fn sing_slot(&mut self, slot: usize) {
        if slot >= self.lyrics.len() || self.sung_slot == Some(slot) {
            return;
        }
        let incoming = core::mem::take(&mut self.lyrics[slot]);
        if incoming.is_empty() {
            return;
        }
        let outgoing = self.singer.set_syllables(incoming);
        self.sing_now = None;
        match self.sung_slot {
            Some(prev) => self.lyrics[prev] = outgoing,
            None => self.first_lyrics = outgoing,
        }
        self.sung_slot = Some(slot);
    }

    /// The syllable Start Syl points at in the slot being sung (its position across them).
    fn start_syl(&self) -> usize {
        self.syl_at(self.params[p::START_SYL])
    }

    /// The syllable a Start Syl position lands on in the slot being sung.
    fn syl_at(&self, position: f32) -> usize {
        let n = self.sung_slot.and_then(|s| self.syl_texts.get(s)).map_or(0, |t| t.len());
        texts::position_index(position, n)
    }

    /// The line Start Line points at in the speech slot (its position across its lines).
    fn start_line(&self) -> usize {
        texts::position_index(self.params[p::START_LINE], self.lines_len())
    }

    fn speech_slot(&self) -> usize {
        (self.params[p::SPEECH].round().max(0.0) as usize).min(SLOTS - 1)
    }

    fn lines_len(&self) -> usize {
        self.speech.as_ref().map_or(0, |s| s.lines[self.speech_slot()][self.preset()].len())
    }

    /// Say the next line at this pitch ratio (the whole contour moves through the bend).
    fn say_next(&mut self, key_bend: f64) {
        let (slot, b) = (self.speech_slot(), self.preset());
        let n = self.speech.as_ref().map_or(0, |s| s.lines[slot][b].len());
        if n == 0 {
            return;
        }
        let i = self.speech_cursor % n;
        self.key_bend = key_bend;
        self.update_bend();
        if let Some(s) = self.speech.as_ref() {
            let g: &[Gesture] = &s.lines[slot][b][i];
            let t0 = self.engine.schedule(g, SPEECH_LEAD, true);
            self.speech_line = Some((slot, b, i, t0));
            self.mouth_key = self.mouth_key.wrapping_add(1);
        }
        self.speech_said = Some(i);
        self.speech_cursor = (i + 1) % n;
    }

    /// Say consonant `c` (an index into worker::CONSONANTS) between two of the Pad Vowel.
    fn say_pad(&mut self, c: usize) {
        let v = (self.params[p::PAD_VOWEL].round().max(0.0) as usize).min(worker::PAD_VOWELS.len() - 1);
        let b = self.preset();
        self.key_bend = 1.0;
        self.update_bend();
        if let Some(g) = self.speech.as_ref().and_then(|s| s.pads.get(c)).map(|p| &p[v][b]) {
            self.engine.schedule(g, SPEECH_LEAD, true);
            self.speech_line = None;
        }
    }

    // --- beatbox

    /// Square `i` as the sequencer and the pads play it: its sound, its hum note (None: the hum's
    /// own, BASS_NOTE) and its accent.
    fn beat_step(&self, i: usize) -> Option<BeatStep> {
        let k = self.params[p::STEP_1 + i].round() as usize;
        let n = self.step_notes[i];
        let note = (n >= 1.0).then(|| n.round().min(127.0) as f64);
        let accent = (self.step_accents[i] >= 0.5).then_some(STEP_ACCENT);
        (1..=STEP_IDS.len()).contains(&k).then(|| BeatStep { id: Label::new(STEP_IDS[k - 1]), note, accent })
    }

    /// When a hit asked for now lands: as soon as the mouth can make it (see BEAT_LOOKAHEAD).
    fn beat_time(&mut self, id: &str) -> f64 {
        let wait = self.engine.beat_lead(id);
        self.engine.clock() + wait
    }

    fn beat_hit(&mut self, id: &str, accent: f64) {
        self.beat_hit_step(BeatStep { id: Label::new(id), note: None, accent: None }, accent);
    }

    /// A hit of `step` (its note, and its accent times `accent`: a pad's velocity).
    fn beat_hit_step(&mut self, mut step: BeatStep, accent: f64) {
        let id = step.id;
        self.show_hit(id.as_str());
        step.accent = Some((accent * step.accent.unwrap_or(1.0)).min(PAD_ACCENT_MAX));
        let hit = self.beat_time(id.as_str());
        self.engine.beat_hit_at(&step, hit, BEAT_HIT_LEN, None);
    }

    /// Gain moves the voice's own output level, before its limiter (after it, a boost clipped);
    /// smoothed over about 20 ms.
    fn follow_gain(&mut self, n: usize) {
        let target = pow(10.0, self.params[p::GAIN].clamp(-60.0, 24.0) as f64 / 20.0);
        if (target - self.gain_now).abs() < 1e-6 {
            return;
        }
        let k = 1.0 - exp(-(n as f64) / (0.02 * self.fs));
        self.gain_now += (target - self.gain_now) * k;
        if (target - self.gain_now).abs() < 1e-4 * target {
            self.gain_now = target;
        }
        self.engine.voice_mut().output_gain = self.base_gain * self.gain_now * limiter::HEADROOM;
    }

    /// The screen lights BEATBOX square `i` (0..16).
    fn show_step(&mut self, i: usize) {
        self.step_lit = i as i32 + 1;
        self.step_serial = self.step_serial.wrapping_add(1);
    }

    /// The screen lights this sound's pad.
    fn show_hit(&mut self, id: &str) {
        if let Some(k) = STEP_IDS.iter().position(|s| *s == id) {
            self.hit_pad = k as i32 + 1;
            self.hit_serial = self.hit_serial.wrapping_add(1);
        }
    }

    /// The sequencer's steps whose hits the voice clock has passed since the last look.
    fn show_beat_hits(&mut self) {
        let now = self.engine.clock();
        let beat = self.engine.beat();
        let (mut latest, mut id, mut step_latest, mut step) = (self.hit_clock, None, self.hit_clock, None);
        if beat.playing || beat.following() {
            let steps = beat.steps();
            for (n, t) in beat.recent_hits() {
                if t > self.hit_clock && t <= now && !steps.is_empty() {
                    let i = n.rem_euclid(steps.len() as i64) as usize;
                    if t >= step_latest {
                        step_latest = t;
                        step = Some(i);
                    }
                    if t >= latest
                        && let Some(s) = &steps[i]
                    {
                        latest = t;
                        id = STEP_IDS.iter().position(|x| *x == s.id.as_str());
                    }
                }
            }
        }
        self.hit_clock = now;
        if let Some(k) = id {
            self.hit_pad = k as i32 + 1;
            self.hit_serial = self.hit_serial.wrapping_add(1);
        }
        if let Some(i) = step {
            self.show_step(i % STEPS);
        }
    }

    fn start_hum(&mut self, midi: u8, accent: f64) {
        self.show_hit("m");
        let hit = self.beat_time("m");
        self.engine.release_at(HUM_TAG, hit);
        let step = BeatStep { id: Label::new("m"), note: Some((midi.saturating_sub(HUM_DOWN)) as f64), accent: Some(accent) };
        self.engine.beat_hit_at(&step, hit, HUM_LEN, Some(HUM_TAG));
    }

    fn stop_hum(&mut self) {
        let t = self.beat_time("m");
        self.engine.release_at(HUM_TAG, t);
    }

    fn follow_beat(&mut self, samples: usize) {
        let t = self.transport;
        let host = (self.mode == MODE_BEATBOX && self.params[p::FOLLOW] >= 0.5 && t.playing).then_some(()).and(t.beats.zip(t.bpm)).filter(|(_, bpm)| *bpm > 0.0);
        match host {
            Some((beats, bpm)) => {
                // The beat is followed BEAT_LOOKAHEAD ahead of the host's position with each hit
                // put that long later again, so it lands on its step with its set-up done ahead.
                // The pattern is one bar long, so at a whole-bar loop the steps followed past the
                // loop's end are the loop start's own.
                let ahead = BEAT_LOOKAHEAD * bpm / 60.0;
                if !self.following {
                    self.engine.set_beat_playing(false);
                    self.following = true;
                    self.follow_first(beats, beats + ahead, bpm);
                }
                let end = beats + samples as f64 / self.fs * bpm / 60.0;
                self.engine.beat_follow(beats + ahead, end + ahead, bpm, BEAT_LOOKAHEAD);
            }
            None if self.following => {
                self.following = false;
                self.engine.beat_stop_following();
                self.engine.set_beat_tempo(Some(self.params[p::TEMPO] as f64), None);
                self.engine.set_beat_playing(self.mode == MODE_BEATBOX && self.params[p::PLAY_BEAT] >= 0.5);
            }
            None => {}
        }
    }

    /// Starting to follow the host: the steps from `beats` to `end` (its first BEAT_LOOKAHEAD) can't
    /// all be set up as the rest are. Each lands on its step when its own sound's set-up fits before
    /// it, else as soon as the mouth can make it; one that would then land at or after the next
    /// sound's own time is left out, so the steps keep their order and none piles onto the next.
    /// The steps from `end` on are follow()'s, on time. No allocation.
    fn follow_first(&mut self, beats: f64, end: f64, bpm: f64) {
        const SPB: f64 = 4.0; // steps per beat (BeatPlayer::STEPS_PER_BEAT)
        let len = self.engine.beat().steps().len() as i64;
        if len == 0 {
            return;
        }
        let swing = self.engine.beat().swing;
        // where step n falls (beats), with swing on the odd steps, as BeatPlayer::step_beat
        let step_beat = |n: i64| n as f64 / SPB + if n % 2 == 1 { swing * 0.5 / SPB } else { 0.0 };
        let (spb, now) = (60.0 / bpm, self.engine.clock());
        let mut n = ((beats * SPB).floor() - 1.0).max(0.0) as i64;
        while step_beat(n) < beats - 1e-9 {
            n += 1;
        }
        for _ in 0..64 {
            let at = step_beat(n);
            if at >= end - 1e-9 {
                break;
            }
            let steps = self.engine.beat().steps();
            let cell = steps[(n % len) as usize];
            // a sound lasts until the next one
            let mut rests = 0;
            while rests < len - 1 && steps[((n + 1 + rests) % len) as usize].is_none() {
                rests += 1;
            }
            if let Some(cell) = cell {
                let on_time = now + (at - beats) * spb;
                let next = now + (step_beat(n + 1 + rests) - beats) * spb;
                let hit = on_time.max(now + self.engine.beat_lead(cell.id.as_str()));
                if hit < next - 1e-9 {
                    self.engine.beat_hit_at(&cell, hit, (1 + rests) as f64 * spb / SPB, None);
                    #[cfg(test)]
                    self.first_hits.push((n, hit));
                }
            }
            n += 1;
        }
    }

    // --- parameters

    fn apply_params(&mut self) {
        let q = self.params;
        let was = self.applied;
        let changed = |i: usize| q[i].to_bits() != was[i].to_bits();
        // body: a preset at once; a blend once the worker has built its voice
        if changed(p::BODY) || changed(p::BODY_FEMALE) || changed(p::BODY_CHILD) {
            let b = q[p::BODY].round() as i32;
            if (0..3).contains(&b) && self.playing != Playing::Preset(b as usize) {
                let b = b as usize;
                if let Some(v) = self.voices[b].take() {
                    self.install(v, Playing::Preset(b));
                }
            }
        }
        let was = self.applied;
        let changed = |i: usize| q[i].to_bits() != was[i].to_bits();
        if changed(p::MODE) {
            let m = q[p::MODE].round() as i32;
            if m != self.mode {
                // a mode change ends whatever was sounding
                self.stop_notes();
                // Beatbox has its own tone (set_tone): switched on the way in and out
                if (m == MODE_BEATBOX) != (self.mode == MODE_BEATBOX) {
                    set_tone(self.engine.voice_mut(), self.fs, m == MODE_BEATBOX);
                }
                self.mode = m;
                self.key_bend = 1.0;
                self.update_bend();
                // the gate belongs to Play: entering it, the keys held (none) and Breathe decide;
                // leaving it, the other modes start from a closed gate (their gestures breathe).
                // stop_notes ran in the old mode, so neither had happened yet: a gate left open
                // by Breathe kept the voice on in Play with no key held
                if m == MODE_PLAY {
                    self.update_gate();
                } else {
                    self.engine.set_gate(0.0);
                }
            }
        }
        let source = [p::BREATH, p::PRESSED, p::BRIGHT, p::GLIDE, p::BREATHY, p::ROUGH, p::FRY, p::VIBRATO, p::VIBRATO_RATE, p::WHISPER, p::MODE];
        if source.iter().any(|&i| changed(i)) {
            // while singing, the notes' own gestures carry the vibrato (as CHIMERA's plugin)
            let depth = if self.mode == MODE_PLAY { q[p::VIBRATO] as f64 } else { 0.0 };
            self.singer.vibrato = q[p::VIBRATO] as f64;
            if changed(p::VIBRATO) && self.mode == MODE_SING {
                // the notes' gestures hold the depth they were planned with: the held note's too
                self.engine.set_sung_vibrato(self.singer.vibrato);
            }
            self.apply_glide();
            // the breath and brightness come from the expression (render)
            self.engine.set_source(&SourcePatch {
                tension: Some(q[p::PRESSED] as f64),
                breathiness: Some(q[p::BREATHY] as f64),
                roughness: Some(q[p::ROUGH] as f64),
                fry: Some(q[p::FRY] as f64),
                vibrato_depth: Some(depth),
                vibrato_rate: Some(q[p::VIBRATO_RATE] as f64),
                voiced: Some(q[p::WHISPER] < 0.5),
                ..Default::default()
            });
        }
        if (p::JAW..=p::TIP_UP).any(changed) || changed(p::RING) {
            let x = |i: usize| q[i] as f64;
            // Ring and Twang both move the epilarynx (CHIMERA's plugin sets Ring there; Twang is
            // the articulator): the larger one wins
            let epi = x(p::RING).max(x(p::TWANG));
            // the tip rests where the jaw and tongue body put it until its own controls move
            let tip_free = q[p::TIP_FWD] == NEUTRAL.tt_x as f32 && q[p::TIP_UP] == NEUTRAL.tt_y as f32;
            let mut a = ArticPatch::default()
                .with(ArticKey::Jaw, x(p::JAW))
                .with(ArticKey::LipAp, x(p::LIP_OPEN))
                .with(ArticKey::LipProt, x(p::PROTRUDE))
                .with(ArticKey::LipWidth, 1.0 - x(p::ROUNDING))
                .with(ArticKey::Root, x(p::ROOT))
                .with(ArticKey::TtCurl, x(p::TIP_CURL))
                .with(ArticKey::Velum, x(p::VELUM))
                .with(ArticKey::Larynx, x(p::LARYNX))
                .with(ArticKey::Epilarynx, epi)
                .with(ArticKey::Ventricular, x(p::FALSE_FOLDS))
                .with(ArticKey::TbX, x(p::TONGUE_FWD))
                .with(ArticKey::TbY, x(p::TONGUE_UP));
            if !tip_free {
                a = a.with(ArticKey::TtX, x(p::TIP_FWD)).with(ArticKey::TtY, x(p::TIP_UP));
            }
            self.engine.set_artic(&a, Some(tip_free));
        }
        if changed(p::PITCH) && !was[p::PITCH].is_nan() && self.mode == MODE_PLAY {
            // the Pitch control sets the pitch, as a key does (the last one moved wins)
            self.engine.set_source(&SourcePatch::f0(q[p::PITCH] as f64));
        }
        if changed(p::LYRICS) {
            self.sing_slot((q[p::LYRICS].round().max(0.0) as usize).min(SLOTS - 1));
        }
        // Start Syl and Start Line move the cursor when they land on another syllable or line: the
        // plugin moves them by the smallest step there is to make the MPC redraw their labels
        // (a slot changed, or its text was planned again), and that must not send a song or the
        // speech back to its start
        let syl_moved = changed(p::START_SYL) && self.syl_at(q[p::START_SYL]) != self.syl_at(was[p::START_SYL]);
        if syl_moved || changed(p::LYRICS) {
            self.singer.set_cursor(self.start_syl());
        }
        let n_lines = self.lines_len();
        let line_moved = changed(p::START_LINE) && texts::position_index(q[p::START_LINE], n_lines) != texts::position_index(was[p::START_LINE], n_lines);
        if changed(p::SPEECH) || line_moved {
            self.speech_cursor = self.start_line();
        }
        if changed(p::SPEECH) {
            self.speech_said = None;
        }
        if changed(p::SPEAK) && q[p::SPEAK] >= 0.5 && was[p::SPEAK] < 0.5 && self.mode == MODE_SPEAK {
            self.say_next(1.0);
        }
        if changed(p::CONSONANT) && q[p::CONSONANT] >= 0.5 && self.mode == MODE_SPEAK {
            self.say_pad(q[p::CONSONANT].round() as usize - 1);
        }
        // the sequencer
        if (p::STEP_1..p::STEP_1 + STEPS).any(changed) || self.steps_dirty {
            self.steps_dirty = false;
            let mut steps = [None; STEPS];
            for (i, s) in steps.iter_mut().enumerate() {
                *s = self.beat_step(i);
            }
            self.engine.set_beat_steps(&steps);
        }
        if changed(p::TEMPO) || changed(p::SWING) {
            self.engine.set_beat_tempo(Some(q[p::TEMPO] as f64), Some(q[p::SWING] as f64));
        }
        if (changed(p::PLAY_BEAT) || changed(p::MODE)) && !self.following {
            self.engine.set_beat_playing(self.mode == MODE_BEATBOX && q[p::PLAY_BEAT] >= 0.5);
        }
        if changed(p::PAD) && q[p::PAD] >= 0.5 && self.mode == MODE_BEATBOX {
            let k = q[p::PAD].round() as usize;
            if (1..=STEP_IDS.len()).contains(&k) {
                self.beat_hit(STEP_IDS[k - 1], 1.0);
            }
        }
        if changed(p::BREATHE) || changed(p::MODE) {
            // Breathe switched on (or Play entered with it on) with no key down sounds at the Pitch
            // control's pitch, whatever key played last
            if self.n_keys == 0 {
                self.drone_pitch();
            }
            self.update_gate();
        }
        if changed(p::PAD_NOTES) {
            // a new setting (Learn picked again, or the learned one written back) starts over
            self.pad_learned = None;
            self.learn_next = 0;
        }
        // the keyboard types only while the MPC's sequence is stopped: Key is automatable (the MPC
        // takes screen taps only on such parameters), so taps recorded as automation would type
        // again at every pass of the sequence
        if changed(p::KEY) && q[p::KEY] >= 0.5 && !self.transport.playing && self.n_pending < self.pending_keys.len() {
            self.pending_keys[self.n_pending] = q[p::KEY].round() as u8;
            self.n_pending += 1;
        }
        if changed(p::TYPE_INTO) || changed(p::TYPE_SLOT) {
            self.preview_dirty = true;
        }
        self.applied = q;
        self.type_keys();
    }

    /// A tap on a momentary control (Key, Pad, Consonant, Speak), caught by the plugin the moment
    /// the MPC set it: a quick tap can come and go between two blocks, so the parameter alone
    /// misses it. `value` is the step the control was set to.
    fn tap(&mut self, index: usize, value: usize) {
        self.apply_params();
        match index {
            // the keyboard types only while the sequence is stopped (see apply_params)
            p::KEY if value >= 1 && !self.transport.playing && self.n_pending < self.pending_keys.len() => {
                self.pending_keys[self.n_pending] = value as u8;
                self.n_pending += 1;
                self.type_keys();
            }
            p::PAD if self.mode == MODE_BEATBOX && (1..=STEP_IDS.len()).contains(&value) => self.beat_hit(STEP_IDS[value - 1], 1.0),
            p::CONSONANT if self.mode == MODE_SPEAK && value >= 1 => self.say_pad(value - 1),
            p::SPEAK if self.mode == MODE_SPEAK && value >= 1 => self.say_next(1.0),
            _ => {}
        }
    }

    /// Type the keys waiting, and work out the preview again, if the bank is free.
    fn type_keys(&mut self) {
        if self.n_pending == 0 && !self.preview_dirty {
            return;
        }
        let Ok(mut b) = self.texts.try_lock() else { return };
        let (t, s) = ((self.params[p::TYPE_INTO].round().max(0.0) as usize).min(1), (self.params[p::TYPE_SLOT].round().max(0.0) as usize).min(SLOTS - 1));
        for i in 0..self.n_pending {
            b.key(t, s, self.pending_keys[i] as usize, self.text_cursor);
        }
        self.n_pending = 0;
        self.preview_len = b.preview(t, s, self.text_cursor, &mut self.preview);
        drop(b);
        self.preview_dirty = false;
        self.preview_serial = self.preview_serial.wrapping_add(1);
    }

    /// GPU Face (live_rich.rs): the mode, the body, and what is being sung or said now, into the
    /// snapshot. The audio thread, once a block; never waits and allocates nothing.
    fn publish_said(&self, snap: &live::Snapshot) {
        let Ok(mut said) = snap.said.try_lock() else { return };
        said.mode = self.mode;
        said.body = self.engine.voice().airway.body;
        said.has_word = false;
        said.sound_len = 0;
        said.beat_step = self.engine.beat_step() as i32;
        match self.mode {
            MODE_SING => {
                let text = self.sing_now.zip(self.sung_slot).and_then(|(i, slot)| self.syl_texts.get(slot).and_then(|t| t.get(i)));
                if let (Some(t), Some(_)) = (text, self.singer.sounding_note()) {
                    said.word_len = live_rich::fit(t, &mut said.word);
                    said.word_key = self.mouth_key;
                    said.has_word = true;
                }
            }
            MODE_SPEAK => {
                if let Some((slot, b, i, t0)) = self.speech_line
                    && let Some(sp) = self.speech.as_ref().and_then(|s| s.spans.get(slot)).and_then(|s| s[b].get(i))
                {
                    let t = self.engine.clock() - t0;
                    if let Some((w, text)) = sp.word_at(t) {
                        said.word_len = live_rich::fit(text, &mut said.word);
                        said.word_key = self.mouth_key.wrapping_mul(64).wrapping_add(w as u32);
                        said.has_word = true;
                    }
                    if let Some(snd) = sp.sound_at(t) {
                        said.sound_len = live_rich::fit(snd, &mut said.sound);
                    }
                }
            }
            _ => {}
        }
    }

    /// The screen's NOW and NEXT: in Sing the syllable last sung and the one the next note sings,
    /// in Speak the line last said and the one the next note says; nothing in the other modes.
    fn now_next_texts(&self) -> (&str, &str) {
        fn pick(t: &[String], i: Option<usize>) -> &str {
            i.and_then(|i| t.get(i)).map_or("", |s| s.as_str())
        }
        match self.mode {
            MODE_SING => match self.sung_slot.and_then(|s| self.syl_texts.get(s)) {
                Some(t) if !t.is_empty() => (pick(t, self.sing_now), pick(t, Some(self.singer.cursor()))),
                // before the lyrics are ready a note sings "ah"
                _ => ("", "ah"),
            },
            MODE_SPEAK => match self.speech.as_ref().and_then(|s| s.texts.get(self.speech_slot())) {
                Some(t) if !t.is_empty() => (pick(t, self.speech_said), pick(t, Some(self.speech_cursor % t.len()))),
                _ => ("", ""),
            },
            _ => ("", ""),
        }
    }

    /// Work out "NOW\nNEXT" again; the serial moves if it changed. Allocation-free.
    fn update_now_next(&mut self) {
        let mut buf = [0u8; NOW_NEXT_BYTES];
        let (now, next) = self.now_next_texts();
        let mut len = fit_text(now, &mut buf, 0);
        buf[len] = b'\n';
        len = fit_text(next, &mut buf, len + 1);
        if buf[..len] != self.now_next[..self.now_next_len] {
            self.now_next = buf;
            self.now_next_len = len;
            self.now_next_serial = self.now_next_serial.wrapping_add(1);
        }
    }

    /// Play with no key down and Breathe on: the voice sounds at the Pitch control's pitch (a key
    /// sets the pitch only while it is held). With Breathe off the gate is closed, and the pitch is
    /// left alone so a release tail does not slide.
    fn drone_pitch(&mut self) {
        if self.mode == MODE_PLAY && self.n_keys == 0 && self.params[p::BREATHE] >= 0.5 && !self.params[p::PITCH].is_nan() {
            self.engine.set_source(&SourcePatch::f0(self.params[p::PITCH] as f64));
        }
    }

    fn update_gate(&mut self) {
        if self.mode != MODE_PLAY {
            return; // Sing, Speak and Beatbox breathe with their gestures
        }
        let on = self.n_keys > 0 || self.params[p::BREATHE] >= 0.5;
        self.engine.set_gate(if on { 1.0 } else { 0.0 });
    }

    /// Glide (s) as the mode takes it, and the bends' own 30 ms, as CHIMERA's plugin: in Sing it is
    /// the slide from note to note (see SingGlide); in Play the slide between keys. A bend follows
    /// the wheel in both, however long Glide is.
    fn apply_glide(&mut self) {
        let knob = self.params[p::GLIDE] as f64;
        let (source, score, bend) = match (self.mode, self.sing_glide) {
            (MODE_SING, SingGlide::On) => (knob.max(DEFAULT_SOURCE.glide), knob.max(SCORE_GLIDE), Some(SCORE_GLIDE)),
            (MODE_SING, SingGlide::Tail(g)) => (DEFAULT_SOURCE.glide, g, Some(SCORE_GLIDE)),
            (MODE_SING, SingGlide::Off) => (DEFAULT_SOURCE.glide, SCORE_GLIDE, Some(SCORE_GLIDE)),
            (MODE_PLAY, _) => (knob, SCORE_GLIDE, Some(SCORE_GLIDE)),
            // Speak and Beatbox: their plans set the pitch; Glide is only the way between them
            _ => (knob.max(DEFAULT_SOURCE.glide), SCORE_GLIDE, None),
        };
        self.engine.set_score_glide(score);
        self.engine.set_bend_glide(bend);
        self.engine.set_source(&SourcePatch { glide: Some(source), ..Default::default() });
    }

    /// The engine's bend: the key's transposition (Speak), the wheel, the sounding note's own
    /// bend (MPE).
    fn update_bend(&mut self) {
        let mpe = self.params[p::MPE] >= 0.5;
        let wheel = if mpe { self.bend[self.mpe.main as usize] } else { self.last_bend } as f64;
        let ch = self.expr_channel as usize;
        let note = if mpe && self.mpe.is_note_channel(ch) { pow(2.0, (self.bend[ch] as f64 - 0.5) * 2.0 * self.mpe.range / 12.0) } else { 1.0 };
        self.engine.set_bend(self.key_bend * pow(2.0, (wheel - 0.5) * 2.0 * self.bend_range / 12.0) * note);
    }

    /// The breath and brightness the expression asks for: the sounding note's pressure on the
    /// Breath dial, its slide (MPE) on the Bright dial.
    fn expression(&self) -> (f64, f64) {
        let ch = self.expr_channel as usize;
        let press = self.press_sm;
        // Play: the sounding key's velocity, as Sing's notes take it (Breathe alone: the dial)
        let vel = if self.mode == MODE_PLAY && self.n_keys > 0 { breath_for_velocity(self.key_velocity[self.keys[self.n_keys - 1] as usize]) } else { 1.0 };
        let breath = (self.params[p::BREATH] as f64 * vel * (1.0 + PRESSURE_DEPTH * press)).min(BREATH_MAX);
        let slide = if self.params[p::MPE] >= 0.5 && self.mpe.slide { (self.slide[ch] - self.slide_origin[ch]) as f64 * SLIDE_DEPTH } else { 0.0 };
        (breath, (self.params[p::BRIGHT] as f64 + slide).clamp(0.0, 1.0))
    }

    /// Glide the breath and brightness toward the expression over this many samples.
    fn glide_expression(&mut self, samples: usize) {
        // the pad pressure, glided (see PRESS_GLIDE)
        let ch = self.expr_channel as usize;
        let mut press = self.pressure[ch].max(self.expr_note.map_or(0.0, |n| self.key_pressure[n as usize])) as f64;
        if self.params[p::MPE] >= 0.5 {
            // the main channel's pressure is every note's; MPE Press On off: none of it counts
            press = if self.mpe.press { press.max(self.pressure[self.mpe.main as usize] as f64) } else { 0.0 };
        }
        if (press - self.press_sm).abs() < 1e-4 {
            self.press_sm = press;
        } else {
            self.press_sm += (press - self.press_sm) * (1.0 - exp(-(samples as f64) / (self.fs * PRESS_GLIDE)));
        }
        let (b, r) = self.expression();
        let (nb, nr) = if self.expr_now.0.is_nan() {
            (b, r)
        } else {
            let (ob, or) = self.expr_now;
            if (b - ob).abs() < 0.005 && (r - or).abs() < 0.0005 {
                return;
            }
            let k = 1.0 - exp(-(samples as f64) / (self.fs * EXPR_GLIDE));
            (ob + (b - ob) * k, or + (r - or) * k)
        };
        self.expr_now = (nb, nr);
        self.engine.set_source(&SourcePatch { pressure: Some(nb), brightness: Some(nr), ..Default::default() });
    }

    /// The note sounding now, whose channel the expression follows.
    fn sounding(&self) -> Option<u8> {
        match self.mode {
            MODE_SING => self.singer.sounding_note(),
            MODE_PLAY => (self.n_keys > 0).then(|| self.keys[self.n_keys - 1]),
            _ => self.last_on,
        }
    }

    fn follow_expression(&mut self) {
        let Some(note) = self.sounding() else { return };
        self.expr_note = Some(note);
        self.expr_channel = self.note_channel[note as usize];
        self.update_bend();
    }

    /// A raw MIDI message (status with its channel, two data bytes).
    fn midi(&mut self, status: u8, d1: u8, d2: u8) {
        let ch = (status & 0x0F) as usize;
        let key = (d1 & 127) as usize;
        match status & 0xF0 {
            0x90 if d2 > 0 => {
                // a controller need not send a closing zero; the slide starts from here
                self.note_channel[key] = ch as u8;
                self.slide_origin[ch] = self.slide[ch];
                self.key_pressure[key] = 0.0;
                self.last_on = Some(key as u8);
                self.note_on(key as u8, d2.min(127));
                self.follow_expression();
            }
            0x80 | 0x90 => {
                self.note_off(key as u8);
                self.follow_expression();
            }
            0xE0 => {
                let v = ((d1 as u32 | ((d2 as u32) << 7)) as f32 / 16383.0).clamp(0.0, 1.0);
                self.bend[ch] = v;
                self.last_bend = v;
                self.update_bend();
            }
            0xD0 => self.pressure[ch] = d1 as f32 / 127.0,
            0xA0 => self.key_pressure[key] = d2 as f32 / 127.0,
            0xB0 => match d1 {
                74 => self.slide[ch] = d2 as f32 / 127.0,
                120 | 123 => self.stop_notes(),
                _ => {}
            },
            _ => {}
        }
    }

    // --- notes

    /// Pad 1 Note now: the parameter, or what Learn learned while it still says Learn.
    fn pad_notes(&self) -> u8 {
        let s = (self.params[p::PAD_NOTES].round().max(0.0) as u8).min(PAD_NOTES_LEARN_ALL);
        if s == PAD_NOTES_LEARN { self.pad_learned.unwrap_or(s) } else { s }
    }

    /// Learn All or Learn 4 is waiting for the next pad.
    fn learning(&self) -> bool {
        match self.pad_layout {
            PADS_BY_NOTE => self.params[p::PAD_NOTES].round() as i32 == PAD_NOTES_LEARN_ALL as i32,
            l => l == PADS_LEARN_4,
        }
    }

    /// Learn All, Learn 4: this note is the next pad's (a pad struck twice by mistake does not skip
    /// a square: the same note again replays the last one learned). Learn 4 ends at the fourth when
    /// the MPC has a layout that begins with the four.
    fn learn_pad(&mut self, note: u8) -> Option<usize> {
        let i = self.learn_next;
        if i > 0 && self.learn_map[i - 1] == note {
            return Some(i - 1);
        }
        if i >= STEPS {
            return None;
        }
        self.learn_map[i] = note;
        self.learn_next = i + 1;
        if self.pad_layout == PADS_LEARN_4 && i == 3 {
            self.fit_pads(None);
        }
        Some(i)
    }

    /// Pad Map from its first four pads (Learn 4's while it learns), with `note` on one of the rest.
    fn fit_pads(&mut self, note: Option<u8>) {
        let four = if self.pad_layout == PADS_LEARN_4 { &self.learn_map } else { &self.pad_map };
        if let Some(map) = pads::fit(&four[..4], note) {
            self.pad_map = map;
            self.pad_layout = PADS_FROM_4;
            self.fit_serial = self.fit_serial.wrapping_add(1);
        }
    }

    /// The square a note plays in Beatbox, if it is a pad's.
    fn square_for(&mut self, note: u8) -> Option<usize> {
        if self.learning() {
            return self.learn_pad(note);
        }
        match self.pad_layout {
            PADS_AUTO => self.auto.square(note),
            PADS_FROM_4 => {
                if pad_square_in(note, &self.pad_map).is_none() {
                    // not on a pad of the layout found: one that also begins with the four may have it
                    self.fit_pads(Some(note));
                }
                pad_square_in(note, &self.pad_map)
            }
            _ => {
                let mut pads = self.pad_notes();
                if pads == PAD_NOTES_LEARN {
                    // Learn: this note is pad 1's, and plays square 1
                    pads = learned_pad_notes(note);
                    self.pad_learned = Some(pads);
                }
                if pads == PAD_NOTES_CUSTOM { pad_square_in(note, &self.pad_map) } else { pad_square(note, pads) }
            }
        }
    }

    fn note_on(&mut self, note: u8, velocity: u8) {
        self.apply_params();
        self.last_note = note as i32;
        self.note_serial = self.note_serial.wrapping_add(1);
        match self.mode {
            MODE_SING => {
                self.singer.delay = 0.0;   // at once, sequenced or live (see BEAT_LOOKAHEAD)
                match self.singer.sounding_note() {
                    Some(prev) if prev != note => self.sing_glide = SingGlide::On,
                    Some(_) => {}
                    None => self.sing_glide = SingGlide::Off,
                }
                self.apply_glide();
                self.singer.note_on(&mut self.engine, note, velocity as f64);
                if let Some(i) = self.singer.sung() {
                    self.sing_now = Some(i);
                }
                self.mouth_key = self.mouth_key.wrapping_add(1);
            }
            MODE_SPEAK => {
                let semitones = (note as f64 - SPEECH_ROOT).clamp(-SPEECH_RANGE, SPEECH_RANGE);
                self.say_next(pow(2.0, semitones / 12.0));
            }
            MODE_BEATBOX => {
                let accent = (velocity as f64 / 100.0).clamp(0.4, 1.25);
                if let Some(i) = self.square_for(note) {
                    // a pad: its square lights, and plays the sound in it (a rest stays silent)
                    self.show_step(i);
                    if let Some(s) = self.beat_step(i) {
                        self.beat_hit_step(s, accent);
                    }
                } else if note >= HUM_FROM {
                    self.remove_hum(note);
                    if self.n_hums < MAX_KEYS {
                        self.hums[self.n_hums] = note;
                        self.n_hums += 1;
                    }
                    self.start_hum(note, accent);
                } else if let Some(id) = drum_pad(note) {
                    self.beat_hit(id, accent);
                }
            }
            _ => {
                self.key_velocity[note as usize & 127] = velocity;
                self.remove_key(note);
                if self.n_keys == MAX_KEYS {
                    self.keys.copy_within(1.., 0);
                    self.n_keys -= 1;
                }
                self.keys[self.n_keys] = note;
                self.n_keys += 1;
                self.engine.set_source(&SourcePatch::f0(midi_to_hz(note as f64)));
                self.update_gate();
            }
        }
    }

    fn note_off(&mut self, note: u8) {
        match self.mode {
            MODE_SING => {
                self.singer.delay = 0.0;
                let was = self.singer.sounding_note();
                self.singer.note_off(&mut self.engine, note);
                match self.singer.sounding_note() {
                    // back to a key still down: a slide too
                    Some(n) if Some(n) != was => self.sing_glide = SingGlide::On,
                    None if self.sing_glide == SingGlide::On => self.sing_glide = SingGlide::Tail((self.params[p::GLIDE] as f64).max(SCORE_GLIDE)),
                    _ => return,
                }
                self.apply_glide();
            }
            // a line is a one-shot: it ends by itself, or when the next one cuts it
            MODE_SPEAK => {}
            MODE_BEATBOX => {
                // only hums are held; a pad's note (even from C3 up) ends nothing
                if note < HUM_FROM || !self.hums[..self.n_hums].contains(&note) {
                    return;
                }
                let was_top = self.n_hums > 0 && self.hums[self.n_hums - 1] == note;
                self.remove_hum(note);
                if was_top {
                    if self.n_hums > 0 {
                        self.start_hum(self.hums[self.n_hums - 1], 1.0);
                    } else {
                        self.stop_hum();
                    }
                }
            }
            _ => {
                self.remove_key(note);
                if self.n_keys > 0 {
                    // legato: back to the most recent key still held
                    self.engine.set_source(&SourcePatch::f0(midi_to_hz(self.keys[self.n_keys - 1] as f64)));
                } else {
                    // the last key up: Breathe's drone goes back to the Pitch control's pitch
                    self.drone_pitch();
                }
                self.update_gate();
            }
        }
    }

    fn remove_key(&mut self, note: u8) {
        if let Some(i) = self.keys[..self.n_keys].iter().position(|&k| k == note) {
            self.keys.copy_within(i + 1..self.n_keys, i);
            self.n_keys -= 1;
        }
    }

    fn remove_hum(&mut self, note: u8) {
        if let Some(i) = self.hums[..self.n_hums].iter().position(|&k| k == note) {
            self.hums.copy_within(i + 1..self.n_hums, i);
            self.n_hums -= 1;
        }
    }

    /// Stop everything the keys are doing (mode change, transport stop, all notes off).
    fn stop_notes(&mut self) {
        self.singer.stop_all(&mut self.engine);
        self.sing_glide = SingGlide::Off;
        self.apply_glide();
        self.n_keys = 0;
        if self.mode == MODE_SPEAK {
            self.engine.stop_speech();
            self.key_bend = 1.0;
            self.update_bend();
        }
        if self.mode == MODE_BEATBOX && self.n_hums > 0 {
            self.n_hums = 0;
            let now = self.engine.clock();
            self.engine.release_at(HUM_TAG, now);
        }
        // no key down any more: Breathe's drone (if on) goes back to the Pitch control's pitch
        self.drone_pitch();
        self.update_gate();
    }

    fn set_transport(&mut self, t: Transport, samples: usize) {
        let was = self.transport;
        let started = t.playing && !was.playing;
        let jumped = t.playing && was.playing && matches!((t.beats, was.beats), (Some(now), Some(last)) if now < last - 1e-3);
        self.transport = t;
        if (started || jumped) && self.params[p::RESTART] >= 0.5 {
            self.singer.set_cursor(self.start_syl());
            self.speech_cursor = self.start_line();
        }
        if was.playing && !t.playing {
            self.stop_notes();
        }
        self.follow_beat(samples);
    }

    fn render(&mut self, out: &mut [f32]) {
        self.talk_to_worker();
        self.apply_params();
        if self.preview_serial == 0 || self.n_pending > 0 {
            self.preview_dirty |= self.preview_serial == 0;
            self.type_keys();
        }
        if self.params[p::MPE].to_bits() != self.mpe_seen.to_bits() {
            self.mpe_seen = self.params[p::MPE];
            self.update_bend();
        }
        self.glide_expression(out.len());
        self.follow_gain(out.len());
        self.engine.voice_mut().set_telemetry(self.live_left > 0);
        self.live_left = self.live_left.saturating_sub(out.len());
        self.engine.render(out);
        // (a non-finite sample would stay in the limiter's lookahead: it never gets there)
        for x in out.iter_mut() {
            if !x.is_finite() {
                *x = 0.0;
            }
        }
        self.limiter.process(out);
        self.show_beat_hits();
        if self.mode == MODE_BEATBOX && self.params[p::MIC] >= 0.5 {
            // a non-finite sample would stay in the close mic's filter and compressor state for
            // good: it never gets that far
            for x in out.iter_mut() {
                if !x.is_finite() {
                    *x = 0.0;
                }
            }
            self.close_mic.process(out);
        }
        let mut energy = 0.0f64;
        for x in out.iter_mut() {
            if !x.is_finite() {
                *x = 0.0;
            }
            energy += (*x as f64) * (*x as f64);
        }
        // the screen's sound layer follows the output level (cm_face)
        self.face.energy += energy;
        self.face.samples += out.len();
    }
}

impl Drop for ChimeraMpc {
    fn drop(&mut self) {
        // cm_free runs off the audio thread: wait for the worker to finish its step (it looks at
        // `quit` between steps), so none of its code runs after the library may be unloaded
        self.hub.quit.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

/// `s` into `out` at `at`, at most NOW_NEXT_TEXT bytes: cut at a character boundary with "…" if
/// longer, a line break read as a space. Returns where it ends.
fn fit_text(s: &str, out: &mut [u8], at: usize) -> usize {
    const MORE: &str = "…";
    let s = s.trim();
    let cut = if s.len() <= NOW_NEXT_TEXT {
        s.len()
    } else {
        let mut n = NOW_NEXT_TEXT - MORE.len();
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        n
    };
    let body = s[..cut].trim_end();
    let mut end = at;
    for &b in body.as_bytes() {
        out[end] = if b == b'\n' || b == b'\r' { b' ' } else { b };
        end += 1;
    }
    if cut < s.len() {
        out[end..end + MORE.len()].copy_from_slice(MORE.as_bytes());
        end += MORE.len();
    }
    end
}

/// General MIDI's drum keys -> beatbox sounds, as CHIMERA's plugin maps them.
pub fn drum_pad(midi: u8) -> Option<&'static str> {
    Some(match midi {
        35 | 36 => "B",
        37 => "K",
        38 => "Pf",
        39 => "!",
        40 => "^K",
        41 | 43 | 45 | 47 | 48 | 50 => "P!",
        42 | 44 | 51 | 53 | 59 => "t",
        46 => "tss",
        49 | 52 | 55 | 57 => "kch",
        _ => return None,
    })
}

/// A beat preset, worked out once (parse_beat allocates): its steps as parameter values, tempo,
/// swing, hum notes and accents.
struct PresetTable {
    steps: [f32; STEPS],
    bpm: f32,
    swing: f32,
    notes: [f32; STEPS],
    accents: [f32; STEPS],
}

static PRESET_TABLES: std::sync::OnceLock<Vec<PresetTable>> = std::sync::OnceLock::new();

/// Every beat preset's table. Filled by cm_new (outside the audio callback), so the audio thread
/// only reads it.
fn preset_tables() -> &'static [PresetTable] {
    PRESET_TABLES.get_or_init(|| {
        (0..BEAT_PRESETS.len())
            .map(|i| {
                let (steps, bpm, swing) = preset_steps(i).unwrap_or(([0.0; STEPS], 96.0, 0.0));
                let (notes, accents) = preset_notes(i).unwrap_or(([0.0; STEPS], [0.0; STEPS]));
                PresetTable { steps, bpm, swing, notes, accents }
            })
            .collect()
    })
}

/// A beat preset as step parameter values (0 rest, 1.. STEP_IDS), with its tempo and swing.
pub fn preset_steps(i: usize) -> Option<([f32; STEPS], f32, f32)> {
    let pr = BEAT_PRESETS.get(i)?;
    let mut out = [0.0f32; STEPS];
    for (o, s) in out.iter_mut().zip(parse_beat(pr.text)) {
        *o = s.and_then(|s| STEP_IDS.iter().position(|id| *id == s.id.as_str())).map_or(0.0, |k| (k + 1) as f32);
    }
    Some((out, pr.bpm as f32, pr.swing as f32))
}

/// A beat preset's hum notes (MIDI, 0: the hum's own note) and accents (0 / 1), step by step.
pub fn preset_notes(i: usize) -> Option<([f32; STEPS], [f32; STEPS])> {
    let pr = BEAT_PRESETS.get(i)?;
    let (mut notes, mut accents) = ([0.0f32; STEPS], [0.0f32; STEPS]);
    for ((n, a), s) in notes.iter_mut().zip(accents.iter_mut()).zip(parse_beat(pr.text)) {
        if let Some(s) = s {
            *n = s.note.map_or(0.0, |x| x as f32);
            *a = if s.accent.is_some_and(|x| x > 1.0) { 1.0 } else { 0.0 };
        }
    }
    Some((notes, accents))
}

/// CHIMERA's own defaults (the voice source's) and the neutral posture, in parameter order.
fn defaults() -> [f32; p::COUNT] {
    let s = DEFAULT_SOURCE;
    let n = NEUTRAL;
    let mut d = [0.0f32; p::COUNT];
    d[p::GAIN] = 0.0;
    d[p::BREATH] = s.pressure as f32;
    d[p::PRESSED] = s.tension as f32;
    d[p::BRIGHT] = s.brightness as f32;
    d[p::GLIDE] = SCORE_GLIDE as f32; // CHIMERA's plugin: the slide Sing always had
    d[p::BREATHY] = s.breathiness as f32;
    d[p::ROUGH] = s.roughness as f32;
    d[p::FRY] = s.fry as f32;
    d[p::RING] = 0.0;
    d[p::VIBRATO] = 35.0;
    d[p::VIBRATO_RATE] = s.vibrato_rate as f32;
    d[p::BODY] = 0.0;
    d[p::BODY_FEMALE] = 0.5;
    d[p::BODY_CHILD] = 0.0;
    d[p::JAW] = n.jaw as f32;
    d[p::LIP_OPEN] = n.lip_ap as f32;
    d[p::PROTRUDE] = n.lip_prot as f32;
    d[p::ROUNDING] = (1.0 - n.lip_width) as f32;
    d[p::ROOT] = n.root as f32;
    d[p::TIP_CURL] = n.tt_curl as f32;
    d[p::VELUM] = n.velum as f32;
    d[p::LARYNX] = n.larynx as f32;
    d[p::TWANG] = n.epilarynx as f32;
    d[p::FALSE_FOLDS] = n.ventricular as f32;
    d[p::TONGUE_FWD] = n.tb_x as f32;
    d[p::TONGUE_UP] = n.tb_y as f32;
    d[p::TIP_FWD] = n.tt_x as f32;
    d[p::TIP_UP] = n.tt_y as f32;
    d[p::VOWEL_FRONT] = 0.5;
    d[p::VOWEL_OPEN] = 0.5;
    d[p::WHISPER] = 0.0;
    d[p::PITCH] = s.f0 as f32;
    d[p::MODE] = MODE_SING as f32;
    d[p::BREATHE] = 0.0;
    d[p::RESTART] = 1.0;
    d[p::MPE] = 0.0;
    d[p::LYRICS] = 0.0;
    d[p::START_SYL] = 0.0;
    d[p::SPEECH] = 0.0;
    d[p::START_LINE] = 0.0;
    d[p::SPEECH_RATE] = 1.0;
    d[p::IPA] = 0.0;
    d[p::SPEAK] = 0.0;
    d[p::CONSONANT] = 0.0;
    d[p::PAD_VOWEL] = 0.0;
    d[p::BEAT] = 0.0;
    let (steps, bpm, swing) = preset_steps(0).unwrap_or(([0.0; STEPS], 96.0, 0.0));
    d[p::TEMPO] = bpm;
    d[p::SWING] = swing;
    d[p::MIC] = 1.0;
    d[p::FOLLOW] = 1.0;
    d[p::PLAY_BEAT] = 0.0;
    d[p::STEP_1..p::STEP_1 + STEPS].copy_from_slice(&steps);
    d[p::PAD] = 0.0;
    d[p::PAD_NOTES] = PAD_NOTE_FIRST as f32;
    d
}

// ---------------------------------------------------------------- the C interface

/// Runs `f` on the engine unless it has failed; a panic marks it failed.
fn guarded(h: *mut ChimeraMpc, f: impl FnOnce(&mut ChimeraMpc)) {
    // SAFETY: the plugin passes the pointer cm_new returned, and calls one function at a time
    let Some(e) = (unsafe { h.as_mut() }) else { return };
    if e.failed {
        return;
    }
    if catch_unwind(AssertUnwindSafe(|| f(&mut *e))).is_err() {
        e.failed = true;
    }
}

/// The text bank for the words typed on the MPC (see `texts`): one per plugin, kept for its whole
/// life and given to every engine it makes. Free it with `cm_texts_free` after the last engine.
#[unsafe(no_mangle)]
pub extern "C" fn cm_texts_new() -> *const TextBankHandle {
    catch_unwind(|| Arc::into_raw(texts::new_bank()) as *const TextBankHandle).unwrap_or(std::ptr::null())
}

/// An opaque name for the text bank on the C side.
pub struct TextBankHandle;

fn bank_of(t: *const TextBankHandle) -> Option<Texts> {
    if t.is_null() {
        return None;
    }
    // SAFETY: from cm_texts_new and not yet freed: a new counted reference, the plugin's kept
    let raw = t as *const std::sync::Mutex<TextBank>;
    unsafe {
        Arc::increment_strong_count(raw);
        Some(Arc::from_raw(raw))
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_texts_free(t: *const TextBankHandle) {
    if !t.is_null() {
        // SAFETY: the plugin's own reference, given back once
        let _ = catch_unwind(|| drop(unsafe { Arc::from_raw(t as *const std::sync::Mutex<TextBank>) }));
    }
}

/// The typed texts for the project, into `out` (up to `cap` bytes); returns the bytes they need
/// (call again with more room if that is more than `cap`). The host's thread (it may wait).
#[unsafe(no_mangle)]
pub extern "C" fn cm_texts_save(t: *const TextBankHandle, out: *mut u8, cap: i32) -> i32 {
    let Some(bank) = bank_of(t) else { return 0 };
    catch_unwind(AssertUnwindSafe(|| {
        let data = match bank.lock() {
            Ok(b) => b.save(),
            Err(e) => e.into_inner().save(),
        };
        if !out.is_null() && cap as usize >= data.len() {
            // SAFETY: the caller gives room for cap bytes
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), out, data.len()) };
        }
        data.len() as i32
    }))
    .unwrap_or(0)
}

/// The Start Syl (`lines` 0) or Start Line (1) knob's label at `position` (0..1) in `slot`: the
/// syllable's or line's number and text ("37 lo"), NUL-terminated into `out` (cut at a character
/// boundary). Returns its length. On the host's thread: it locks the bank, which the audio thread
/// only ever tries to lock.
#[unsafe(no_mangle)]
pub extern "C" fn cm_texts_label(t: *const TextBankHandle, lines: i32, slot: i32, position: f32, out: *mut u8, cap: i32) -> i32 {
    let Some(bank) = bank_of(t) else { return 0 };
    if out.is_null() || cap <= 0 {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let s = match bank.lock() {
            Ok(b) => b.label(lines != 0, slot.max(0) as usize, position),
            Err(_) => return 0,
        };
        let mut n = s.len().min(cap as usize - 1);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        // SAFETY: the caller gives cap bytes
        let o = unsafe { std::slice::from_raw_parts_mut(out, cap as usize) };
        o[..n].copy_from_slice(&s.as_bytes()[..n]);
        o[n] = 0;
        n as i32
    }))
    .unwrap_or(0)
}

/// Moves when a knob's labels change (a slot planned again with other syllables or lines), so
/// the plugin has the host read them again: lines 0 = Start Syl's syllables, 1 = Start Line's lines.
#[unsafe(no_mangle)]
pub extern "C" fn cm_texts_label_generation(t: *const TextBankHandle, lines: i32) -> u32 {
    bank_of(t).and_then(|b| b.lock().ok().map(|b| b.label_generation[(lines != 0) as usize] as u32)).unwrap_or(0)
}

/// A project's typed texts (as cm_texts_save wrote them). Returns 1 if they were ours. The host's
/// thread (it may wait); the engine plans them again after the usual pause.
#[unsafe(no_mangle)]
pub extern "C" fn cm_texts_load(t: *const TextBankHandle, data: *const u8, len: i32) -> i32 {
    let Some(bank) = bank_of(t) else { return 0 };
    if data.is_null() || len <= 0 {
        return 0;
    }
    // SAFETY: the caller gives len bytes
    let d = unsafe { std::slice::from_raw_parts(data, len as usize) };
    catch_unwind(AssertUnwindSafe(|| match bank.lock() {
        Ok(mut b) => b.load(d) as i32,
        Err(e) => e.into_inner().load(d) as i32,
    }))
    .unwrap_or(0)
}

/// The preview of the slot being typed into (what it ends with, "_" for the cursor), into `out`
/// as UTF-8 (NUL-terminated, up to `cap` bytes); returns a serial that moves whenever it changes.
#[unsafe(no_mangle)]
pub extern "C" fn cm_text_preview(h: *mut ChimeraMpc, out: *mut u8, cap: i32) -> u32 {
    let mut serial = 0;
    guarded(h, |e| {
        serial = e.preview_serial;
        if !out.is_null() && cap > 0 {
            let n = e.preview_len.min(cap as usize - 1);
            // SAFETY: the caller gives room for cap bytes
            unsafe {
                std::ptr::copy_nonoverlapping(e.preview.as_ptr(), out, n);
                *out.add(n) = 0;
            }
        }
    });
    serial
}

/// A new engine at this sample rate, or null. `content_dir` (or null) is the plugin's Content
/// folder, with `lyrics.txt`, `speech.txt` and `cmudict.txt.gz`; `texts` (or null) the plugin's
/// text bank (cm_texts_new). Allocates and starts the engine's thread: call it outside the audio
/// callback.
#[unsafe(no_mangle)]
pub extern "C" fn cm_new(sample_rate: f64, content_dir: *const c_char, texts: *const TextBankHandle) -> *mut ChimeraMpc {
    if !(sample_rate.is_finite() && sample_rate > 8000.0) {
        return std::ptr::null_mut();
    }
    // SAFETY: a NUL-terminated string from the plugin, or null
    let content = (!content_dir.is_null()).then(|| unsafe { CStr::from_ptr(content_dir) }.to_string_lossy().into_owned());
    let bank = bank_of(texts).unwrap_or_else(texts::new_bank);
    catch_unwind(AssertUnwindSafe(|| {
        // the beat presets' tables, here and not on the audio thread (cm_beat_preset reads them)
        preset_tables();
        Box::into_raw(Box::new(ChimeraMpc::new(sample_rate, content, bank)))
    }))
    .unwrap_or(std::ptr::null_mut())
}

/// Frees an engine from cm_new (null is fine). Call it outside the audio callback.
#[unsafe(no_mangle)]
pub extern "C" fn cm_free(h: *mut ChimeraMpc) {
    if !h.is_null() {
        // SAFETY: from cm_new, freed once
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(h) })));
    }
}

/// The parameter defaults, in parameter order, into `out` (`n` values at most). Returns how
/// many parameters the engine has.
#[unsafe(no_mangle)]
pub extern "C" fn cm_param_defaults(out: *mut f32, n: i32) -> i32 {
    let Ok(d) = catch_unwind(defaults) else { return 0 };
    if !out.is_null() && n > 0 {
        let k = (n as usize).min(p::COUNT);
        // SAFETY: the caller gives room for n values
        unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), out, k) };
    }
    p::COUNT as i32
}

/// Set every parameter at once (`n` plain values in parameter order); applied at the next render.
#[unsafe(no_mangle)]
pub extern "C" fn cm_set_params(h: *mut ChimeraMpc, values: *const f32, n: i32) {
    if values.is_null() || n <= 0 {
        return;
    }
    // SAFETY: the caller gives n values
    let v = unsafe { std::slice::from_raw_parts(values, (n as usize).min(p::COUNT)) };
    // a value that is not a number (a corrupt project) is left out: the one held stays (a NaN
    // would stay in the smoothed gain and expression for good)
    guarded(h, |e| {
        for (d, &x) in e.params.iter_mut().zip(v) {
            if x.is_finite() {
                *d = x;
            }
        }
    });
}

/// The host's transport for the block about to render (`samples` frames). `beats` is the song
/// position in quarter notes when `beats_valid`; `bpm` when `bpm_valid`.
#[unsafe(no_mangle)]
pub extern "C" fn cm_transport(h: *mut ChimeraMpc, playing: i32, bpm_valid: i32, bpm: f64, beats_valid: i32, beats: f64, samples: i32) {
    let t = Transport { playing: playing != 0, bpm: (bpm_valid != 0 && bpm.is_finite()).then_some(bpm), beats: (beats_valid != 0 && beats.is_finite()).then_some(beats) };
    guarded(h, |e| e.set_transport(t, samples.max(0) as usize));
}

/// The vowel pad's posture at (front, open), 0..1 each, for the body playing: 9 values into
/// `out`, in the order tongue fwd, tongue up, jaw, lips open, protrude, lip width (1 - rounding),
/// tongue root, larynx, tip curl.
#[unsafe(no_mangle)]
pub extern "C" fn cm_vowel_posture(h: *mut ChimeraMpc, front: f32, open: f32, out: *mut f32) {
    if out.is_null() {
        return;
    }
    guarded(h, |e| {
        let a = e.pads[e.preset()].posture(front as f64, open as f64);
        // SAFETY: the caller gives room for 9 values
        let o = unsafe { std::slice::from_raw_parts_mut(out, 9) };
        for (o, x) in o.iter_mut().zip(a.iter()) {
            *o = *x as f32;
        }
    });
}

/// Beat preset `index` as the 16 step parameter values, its tempo and swing. Returns 0 when there
/// is no such preset.
#[unsafe(no_mangle)]
pub extern "C" fn cm_beat_preset(index: i32, steps16: *mut f32, bpm: *mut f32, swing: *mut f32) -> i32 {
    if steps16.is_null() || bpm.is_null() || swing.is_null() || index < 0 {
        return 0;
    }
    match catch_unwind(|| preset_tables().get(index as usize).map(|t| (t.steps, t.bpm, t.swing))) {
        Ok(Some((s, b, w))) => {
            // SAFETY: the caller gives room for 16 values and one each
            unsafe {
                std::ptr::copy_nonoverlapping(s.as_ptr(), steps16, STEPS);
                *bpm = b;
                *swing = w;
            }
            1
        }
        _ => 0,
    }
}

/// Beat preset `index`'s hum notes (16 values: a MIDI note, or 0 for the hum's own note) and
/// accents (16 values, 0 or 1). Returns 0 when there is no such preset.
#[unsafe(no_mangle)]
pub extern "C" fn cm_beat_preset_notes(index: i32, notes16: *mut f32, accents16: *mut f32) -> i32 {
    if notes16.is_null() || accents16.is_null() || index < 0 {
        return 0;
    }
    match catch_unwind(|| preset_tables().get(index as usize).map(|t| (t.notes, t.accents))) {
        Ok(Some((n, a))) => {
            // SAFETY: the caller gives room for 16 values each
            unsafe {
                std::ptr::copy_nonoverlapping(n.as_ptr(), notes16, STEPS);
                std::ptr::copy_nonoverlapping(a.as_ptr(), accents16, STEPS);
            }
            1
        }
        _ => 0,
    }
}

/// The steps' hum notes (16 values: a MIDI note, or 0 for the hum's own note, BASS_NOTE) and
/// accents (16 values, 0 or 1), as the sequencer and the pads play the squares. Once a block, on
/// the audio thread; the sequencer takes them at the next render when they changed.
#[unsafe(no_mangle)]
pub extern "C" fn cm_step_notes(h: *mut ChimeraMpc, notes16: *const f32, accents16: *const f32) {
    if notes16.is_null() || accents16.is_null() {
        return;
    }
    // SAFETY: the caller gives 16 values each
    let (n, a) = unsafe { (std::slice::from_raw_parts(notes16, STEPS), std::slice::from_raw_parts(accents16, STEPS)) };
    guarded(h, |e| {
        let same = |x: &[f32], y: &[f32]| x.iter().zip(y).all(|(p, q)| p.to_bits() == q.to_bits());
        if !same(n, &e.step_notes) || !same(a, &e.step_accents) {
            e.step_notes.copy_from_slice(n);
            e.step_accents.copy_from_slice(a);
            e.steps_dirty = true;
        }
    });
}

/// The screen's NOW and NEXT as "NOW\nNEXT" into `out` (UTF-8, NUL-terminated, up to `cap`
/// bytes; each part at most NOW_NEXT_TEXT bytes): in Sing the syllable last sung and the one the
/// next note sings, in Speak the line last said and the one the next note says, empty in the
/// other modes. Returns a serial that moves whenever either changes. Once a block, on the audio
/// thread; allocates nothing.
#[unsafe(no_mangle)]
pub extern "C" fn cm_now_next(h: *mut ChimeraMpc, out: *mut u8, cap: i32) -> u32 {
    let mut serial = 0;
    guarded(h, |e| {
        e.update_now_next();
        serial = e.now_next_serial;
        if !out.is_null() && cap > 0 {
            // cut short only at a character boundary
            let mut n = e.now_next_len.min(cap as usize - 1);
            while n > 0 && n < e.now_next_len && e.now_next[n] & 0xC0 == 0x80 {
                n -= 1;
            }
            // SAFETY: the caller gives room for cap bytes
            unsafe {
                std::ptr::copy_nonoverlapping(e.now_next.as_ptr(), out, n);
                *out.add(n) = 0;
            }
        }
    });
    serial
}

/// After a state load: the momentary controls' values as they now stand do not act.
#[unsafe(no_mangle)]
pub extern "C" fn cm_settle(h: *mut ChimeraMpc) {
    guarded(h, |e| {
        for i in [p::SPEAK, p::CONSONANT, p::PAD, p::KEY] {
            e.applied[i] = e.params[i];
        }
        // a load may have brought other typed texts: the WORDS preview is worked out again
        e.preview_dirty = true;
    });
}

/// A tap on a momentary control (parameter `index`: Key, Pad, Consonant or Speak), set to step
/// `value`. The plugin catches taps as the host sets them and passes them here from the audio
/// thread; it then sends those parameters as 0 in cm_set_params, so a tap acts once.
#[unsafe(no_mangle)]
pub extern "C" fn cm_tap(h: *mut ChimeraMpc, index: i32, value: i32) {
    if index < 0 || value < 0 {
        return;
    }
    guarded(h, |e| e.tap(index as usize, value as usize));
}

/// A raw MIDI message: status (with its channel) and two data bytes. Notes, pitch bend, channel
/// and key pressure, CC 74 (MPE slide) and all-notes-off.
#[unsafe(no_mangle)]
pub extern "C" fn cm_midi(h: *mut ChimeraMpc, status: i32, d1: i32, d2: i32) {
    guarded(h, |e| e.midi((status & 0xFF) as u8, (d1 & 0x7F) as u8, (d2 & 0x7F) as u8));
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_note_on(h: *mut ChimeraMpc, note: i32, velocity: i32) {
    if !(0..128).contains(&note) {
        return;
    }
    if velocity <= 0 {
        return cm_note_off(h, note);
    }
    guarded(h, |e| e.note_on(note as u8, velocity.min(127) as u8));
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_note_off(h: *mut ChimeraMpc, note: i32) {
    if !(0..128).contains(&note) {
        return;
    }
    guarded(h, |e| e.note_off(note as u8));
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_all_notes_off(h: *mut ChimeraMpc) {
    guarded(h, |e| e.stop_notes());
}

/// The wheel's bend range each way, 0..24 semitones (the plugin's Bend Range; 2 until it is set).
/// Once a block. MPE note channels have their own (cm_mpe).
#[unsafe(no_mangle)]
pub extern "C" fn cm_bend_range(h: *mut ChimeraMpc, semitones: f32) {
    let r = if semitones.is_finite() { (semitones as f64).clamp(0.0, BEND_RANGE_MAX) } else { BEND_RANGE };
    guarded(h, |e| {
        if e.bend_range != r {
            e.bend_range = r;
            e.update_bend();
        }
    });
}

/// How MPE is set up, while the MPE parameter is on: the zone (0 lower: main channel 1, note channels
/// from 2 up; 1 upper: main channel 16, note channels from 15 down), its note channels (1..15), a
/// note's bend range each way (0..96 semitones), and whether pressure and slide move the voice
/// (0/1). Once a block. Until it is set: lower, 15, 48, 1, 1.
#[unsafe(no_mangle)]
pub extern "C" fn cm_mpe(h: *mut ChimeraMpc, zone: i32, channels: i32, bend_range: f32, press: i32, slide: i32) {
    let mpe = Mpe::new(zone == 1, channels, bend_range, press != 0, slide != 0);
    guarded(h, |e| {
        if e.mpe != mpe {
            e.mpe = mpe;
            e.update_bend();
        }
    });
}

/// Pitch bend, -1..1 of the wheel's range (cm_bend_range).
#[unsafe(no_mangle)]
pub extern "C" fn cm_pitch_bend(h: *mut ChimeraMpc, bend: f32) {
    let b = if bend.is_finite() { bend.clamp(-1.0, 1.0) as f64 } else { 0.0 };
    guarded(h, |e| {
        e.last_bend = ((b + 1.0) * 0.5) as f32;
        e.bend[0] = e.last_bend;
        e.update_bend();
    });
}

/// Render `n` mono samples into `out` (silence once the engine has failed).
#[unsafe(no_mangle)]
pub extern "C" fn cm_render(h: *mut ChimeraMpc, out: *mut f32, n: i32) {
    if out.is_null() || n <= 0 {
        return;
    }
    // SAFETY: the caller gives room for n samples
    let buf = unsafe { std::slice::from_raw_parts_mut(out, n as usize) };
    buf.fill(0.0);
    guarded(h, |e| e.render(buf));
    // SAFETY: as in guarded
    if unsafe { h.as_ref() }.is_some_and(|e| e.failed) {
        buf.fill(0.0);
    }
}

/// 1 once the lyrics and spoken lines are ready (Sing sings "ah" until then, Speak is silent).
#[unsafe(no_mangle)]
pub extern "C" fn cm_lyrics_ready(h: *const ChimeraMpc) -> i32 {
    // SAFETY: as in guarded
    unsafe { h.as_ref() }.map_or(0, |e| (!e.lyrics.is_empty() && e.speech.is_some()) as i32)
}

/// 1 when the voice playing is the one the Body parameters ask for (a blend takes a moment).
#[unsafe(no_mangle)]
pub extern "C" fn cm_body_ready(h: *const ChimeraMpc) -> i32 {
    // SAFETY: as in guarded
    unsafe { h.as_ref() }.map_or(0, |e| match e.wanted_blend() {
        Some(mix) => (e.playing == Playing::Blend(mix)) as i32,
        None => (e.playing == Playing::Preset((e.params[p::BODY].round().max(0.0) as usize).min(2))) as i32,
    })
}

/// What the screen shows now: `out[0]` 0 (it was the old 33-pose face strip's frame; the Face
/// parameter stays, unused), `out[1]` the soft palate's frame (0 shut, then 1..VELUM_FRAMES-1
/// open), `out[2]` the last drum sound heard (0 none, 1.. STEP_IDS: the screen's pads), `out[3]` a
/// count that moves at every hit. Cheap; call it once a block.
#[unsafe(no_mangle)]
pub extern "C" fn cm_display(h: *mut ChimeraMpc, out: *mut i32) {
    if out.is_null() {
        return;
    }
    guarded(h, |e| {
        let v = face::velum_frame(e.engine.voice().artic.x.velum) as i32;
        // SAFETY: the caller gives room for 4 values
        unsafe {
            *out = 0;
            *out.add(1) = v;
            *out.add(2) = e.hit_pad;
            *out.add(3) = e.hit_serial;
        }
    });
}

/// The face's layers now (see `face`): `out[0]` the jaw's frame, `out[1]` the tongue's, `out[2]`
/// the upper lip's, `out[3]` the lower lip's (in the strip of the jaw shown), `out[4]` the
/// larynx's, `out[5]` the sound level (0 silent, up to 5), from the output since the last call. A few hundred multiply-adds, nothing allocated;
/// call it once a block.
#[unsafe(no_mangle)]
pub extern "C" fn cm_face(h: *mut ChimeraMpc, out: *mut i32) {
    if out.is_null() {
        return;
    }
    guarded(h, |e| {
        let x = e.engine.voice().artic.x;
        let t = face::tongue_frame(&x, e.face.tongue);
        e.face.tongue = t;
        let shown = [face::jaw_frame(x.jaw), t, face::upper_frame(&x, e.incisor), face::lower_frame(&x, e.incisor), face::larynx_frame(x.larynx), e.face.sound_frame(e.fs)];
        // SAFETY: the caller gives room for 6 values
        let o = unsafe { std::slice::from_raw_parts_mut(out, 6) };
        for (o, s) in o.iter_mut().zip(shown) {
            *o = s as i32;
        }
    });
}

/// How many frames each of `cm_face`'s layers has (6 values into `out`, the same order).
#[unsafe(no_mangle)]
pub extern "C" fn cm_face_frames(out: *mut i32) {
    if out.is_null() {
        return;
    }
    // SAFETY: the caller gives room for 6 values
    let o = unsafe { std::slice::from_raw_parts_mut(out, 6) };
    for (o, n) in o.iter_mut().zip(face::FRAMES) {
        *o = n as i32;
    }
}

/// The frames `cm_face` reports for the rest posture (silent), in its order: the display
/// parameters' defaults, so the screen shows the face at rest before the first report.
#[unsafe(no_mangle)]
pub extern "C" fn cm_face_rest(out: *mut i32) {
    if out.is_null() {
        return;
    }
    let _ = catch_unwind(|| {
        // the rest posture as the voice holds it: the tongue tip resting where the jaw and the
        // tongue body put it
        let mut a = chimera::anatomy::human::NEUTRAL;
        let tip = chimera::anatomy::human::rest_tip(a.jaw, a.tb_x, a.tb_y);
        (a.tt_x, a.tt_y) = (tip.x, tip.y);
        let inc = male_incisor();
        let shown = [face::jaw_frame(a.jaw), face::tongue_frame(&a, usize::MAX), face::upper_frame(&a, inc), face::lower_frame(&a, inc), face::larynx_frame(a.larynx), 0];
        // SAFETY: the caller gives room for 6 values
        let o = unsafe { std::slice::from_raw_parts_mut(out, 6) };
        for (o, s) in o.iter_mut().zip(shown) {
            *o = s as i32;
        }
    });
}

/// The voice's articulators now (for the offline tools: examples/fit_face.rs). Not for the plugin.
pub fn live_artic(h: *const ChimeraMpc) -> Option<HumanArtic> {
    // SAFETY: as in guarded
    unsafe { h.as_ref() }.map(|e| e.engine.voice().artic.x)
}

/// The BEATBOX square last heard (0 none, 1..16: a pad hit or the beat reaching that step) into
/// `out[0]`, and a count that moves at every one into `out[1]`. Cheap; once a block.
#[unsafe(no_mangle)]
pub extern "C" fn cm_step_lit(h: *mut ChimeraMpc, out: *mut i32) {
    if out.is_null() {
        return;
    }
    guarded(h, |e| {
        // SAFETY: the caller gives room for 2 values
        unsafe {
            *out = e.step_lit;
            *out.add(1) = e.step_serial;
        }
    });
}

/// The notes, for the screen and for Learn: `out[0]` the last note played (0..127, -1 none),
/// `out[1]` a count that moves at every note, `out[2]` the Pad 1 Note setting learned while the
/// parameter says Learn (-1 otherwise: the plugin writes it into the parameter). Cheap; once a block.
#[unsafe(no_mangle)]
pub extern "C" fn cm_pad_notes(h: *mut ChimeraMpc, out: *mut i32) {
    if out.is_null() {
        return;
    }
    guarded(h, |e| {
        let learned = if e.params[p::PAD_NOTES].round() as i32 == PAD_NOTES_LEARN as i32 { e.pad_learned.map_or(-1, |s| s as i32) } else { -1 };
        // SAFETY: the caller gives room for 3 values
        unsafe {
            *out = e.last_note;
            *out.add(1) = e.note_serial;
            *out.add(2) = learned;
        }
    });
}

/// The typing cursor: how many characters before the end of the slot the keys type (0: at the
/// end). The audio thread, once a block; a move redraws the preview.
#[unsafe(no_mangle)]
pub extern "C" fn cm_text_cursor(h: *mut ChimeraMpc, from_end: i32) {
    let c = from_end.max(0) as usize;
    guarded(h, |e| {
        if e.text_cursor != c {
            e.text_cursor = c;
            e.preview_dirty = true;
        }
    });
}

/// The HQ switch (the plugin's HQ parameter): 1 for the voices at plain 2x. Once a block; the
/// worker builds them, and they take over when ready (cm_hq_ready).
#[unsafe(no_mangle)]
pub extern "C" fn cm_set_hq(h: *mut ChimeraMpc, on: i32) {
    guarded(h, |e| e.hq_wanted = on != 0);
}

/// 1 when the voices are at the quality the HQ switch asks for (they take a moment to build).
#[unsafe(no_mangle)]
pub extern "C" fn cm_hq_ready(h: *const ChimeraMpc) -> i32 {
    // SAFETY: the plugin's handle, or null
    unsafe { h.as_ref() }.map_or(0, |e| (e.hq == e.hq_wanted) as i32)
}

/// Custom's table: each pad's note (16 values, the plugin's Pad Map 1-16). Once a block.
#[unsafe(no_mangle)]
pub extern "C" fn cm_pad_map(h: *mut ChimeraMpc, map: *const i32) {
    if map.is_null() {
        return;
    }
    // SAFETY: the caller gives 16 values
    let m = unsafe { std::slice::from_raw_parts(map, STEPS) };
    guarded(h, |e| {
        for (d, &v) in e.pad_map.iter_mut().zip(m) {
            *d = v.clamp(0, 127) as u8;
        }
    });
}

/// How the pads are mapped (PADS_*) and Auto's window (the plugin's Pads and Auto Layout). Once a
/// block. A window the plugin did not get from here (a project's) is taken as it is.
#[unsafe(no_mangle)]
pub extern "C" fn cm_pad_layout(h: *mut ChimeraMpc, layout: i32, window: i32) {
    guarded(h, |e| {
        let layout = layout.clamp(PADS_BY_NOTE, PADS_FROM_4);
        if layout != e.pad_layout {
            e.pad_layout = layout;
            e.pad_learned = None;
            e.learn_next = 0;
        }
        let window = window.clamp(0, pads::AUTO_MAX as i32) as u16;
        if window != e.auto_told && window != e.auto.id() {
            e.auto.set(window);
        }
        e.auto_told = window;
    });
}

/// What the notes have said about the pads, into `out` (3 values): `out[0]` the mapping now
/// (PADS_*: Learn 4 ends by itself), `out[1]` Auto's window, `out[2]` a count that moves when Learn 4,
/// or a note that corrected it, filled the pads' notes (cm_pad_fit). Cheap; once a block.
#[unsafe(no_mangle)]
pub extern "C" fn cm_pad_state(h: *const ChimeraMpc, out: *mut i32) {
    // SAFETY: the plugin's handle (the audio thread's own), or null
    let Some(e) = (unsafe { h.as_ref() }) else { return };
    if out.is_null() {
        return;
    }
    // SAFETY: the caller gives room for 3 values
    unsafe {
        *out = e.pad_layout;
        *out.add(1) = e.auto.id() as i32;
        *out.add(2) = e.fit_serial;
    }
}

/// The pads' notes as Learn 4 filled them, into `out` (16 values), for Pad Map.
#[unsafe(no_mangle)]
pub extern "C" fn cm_pad_fit(h: *const ChimeraMpc, out: *mut i32) {
    // SAFETY: the plugin's handle (the audio thread's own), or null
    let Some(e) = (unsafe { h.as_ref() }) else { return };
    if out.is_null() {
        return;
    }
    for (i, &n) in e.pad_map.iter().enumerate() {
        // SAFETY: the caller gives room for 16 values
        unsafe { *out.add(i) = n as i32 };
    }
}

/// Learn All's (and Learn 4's) progress into `out` (18 values): `out[0]` the next pad to hit (0..15) while
/// learning, 16 when all are learned, -1 when not learning; `out[1]` unused (0); `out[2..18]`
/// the notes learned so far.
#[unsafe(no_mangle)]
pub extern "C" fn cm_pad_learn(h: *mut ChimeraMpc, out: *mut i32) {
    if out.is_null() {
        return;
    }
    guarded(h, |e| {
        let learning = e.learning();
        // SAFETY: the caller gives room for 18 values
        unsafe {
            *out = if learning { e.learn_next as i32 } else { -1 };
            *out.add(1) = 0;
            for i in 0..STEPS {
                *out.add(2 + i) = e.learn_map[i] as i32;
            }
        }
    });
}

/// 1 once a panic has silenced the engine.
#[unsafe(no_mangle)]
pub extern "C" fn cm_failed(h: *const ChimeraMpc) -> i32 {
    // SAFETY: as in guarded
    unsafe { h.as_ref() }.map_or(1, |e| e.failed as i32)
}

// ---- GPU Face (experimental; see live.rs) ----------------------------------------------------

/// What the audio thread publishes for the GPU Face drawing thread (one per plugin, kept for its
/// whole life). Free it with `cm_live_snap_free` after the last engine and drawer are gone.
pub struct LiveSnapHandle;

#[unsafe(no_mangle)]
pub extern "C" fn cm_live_snap_new() -> *const LiveSnapHandle {
    catch_unwind(|| Arc::into_raw(Arc::new(live::Snapshot::default())) as *const LiveSnapHandle).unwrap_or(std::ptr::null())
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_live_snap_free(s: *const LiveSnapHandle) {
    if !s.is_null() {
        // SAFETY: made by cm_live_snap_new, freed once
        drop(unsafe { Arc::from_raw(s as *const live::Snapshot) });
    }
}

/// The audio thread, once a block after `cm_face`: the articulators and the smoothed output level
/// into the snapshot (atomic stores only, nothing allocated).
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_publish(h: *mut ChimeraMpc, s: *const LiveSnapHandle) {
    if s.is_null() {
        return;
    }
    guarded(h, |e| {
        // SAFETY: the plugin keeps the snapshot alive while engines publish into it
        let snap = unsafe { &*(s as *const live::Snapshot) };
        snap.publish(&e.engine.voice().artic.x, e.face.level);
        e.live_left = (e.fs * 0.25) as usize;
        // the airway's telemetry for the GPU drawing, about 60 times a second (it averages the
        // pressure over the time since the last)
        let clock = e.engine.clock();
        if !(clock - e.live_tele_at < 1.0 / 60.0 && clock >= e.live_tele_at) {
            e.live_tele_at = clock;
            e.engine.telemetry(&mut e.live_tele);
            let t = live_rich::Tele::from_voice(&e.live_tele, &e.engine.voice().airway, e.fs);
            snap.publish_tele(&t);
        }
        e.publish_said(snap);
    });
}

/// A drawer for GPU Face on the GPU (live_rich.rs): the desktop anatomy view's look and extras in
/// a `box_w` x `box_h` px box.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_new_rich(s: *const LiveSnapHandle, box_w: f64, box_h: f64) -> *mut live::Live {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    catch_unwind(|| {
        // SAFETY: a live snapshot from cm_live_snap_new; the drawer takes its own reference
        let snap = unsafe {
            Arc::increment_strong_count(s as *const live::Snapshot);
            Arc::from_raw(s as *const live::Snapshot)
        };
        Box::into_raw(Box::new(live::Live::new_rich(snap, box_w, box_h)))
    })
    .unwrap_or(std::ptr::null_mut())
}

/// The GPU drawer's list at time `now` (s, the drawing thread's clock): as cm_live_build.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_build_at(l: *mut live::Live, force: i32, now: f64) -> i32 {
    // SAFETY: a drawer from cm_live_new_rich, used by one thread
    let Some(lv) = (unsafe { l.as_mut() }) else { return -1 };
    match catch_unwind(AssertUnwindSafe(|| lv.build_rich(force != 0, Some(now)))) {
        Ok(true) => lv.cmds.len() as i32,
        Ok(false) => 0,
        Err(_) => -1,
    }
}

/// The skin's page under the head (live_rich.rs PAGE_*; 0 unknown), as the canvas marks it.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_set_page(l: *mut live::Live, page: i32) {
    // SAFETY: a drawer from cm_live_new_rich, used by one thread
    if let Some(r) = unsafe { l.as_mut() }.and_then(|lv| lv.rich.as_mut()) {
        r.page = page;
    }
}

/// 1 when the static picture must be built again (cm_live_build_static): the body changed.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_static_dirty(l: *const live::Live) -> i32 {
    // SAFETY: a drawer from cm_live_new
    unsafe { l.as_ref() }.and_then(|lv| lv.rich.as_ref()).is_some_and(|r| r.static_dirty) as i32
}

/// A drawer for the GPU Face thread: the head in the head box at `scale` px per cm, body cm
/// (`x0`, `y1`) at the box's top-left corner, mirrored in a box `box_w` px wide when `mirror`.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_new(s: *const LiveSnapHandle, scale: f64, x0: f64, y1: f64, box_w: f64, mirror: i32) -> *mut live::Live {
    if s.is_null() {
        return std::ptr::null_mut();
    }
    catch_unwind(|| {
        // SAFETY: a live snapshot from cm_live_snap_new; the drawer takes its own reference
        let snap = unsafe {
            Arc::increment_strong_count(s as *const live::Snapshot);
            Arc::from_raw(s as *const live::Snapshot)
        };
        Box::into_raw(Box::new(live::Live::new(snap, live::View { scale, x0, y1, box_w, mirror: mirror != 0 })))
    })
    .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_live_free(l: *mut live::Live) {
    if !l.is_null() {
        // SAFETY: made by cm_live_new, freed once
        drop(unsafe { Box::from_raw(l) });
    }
}

/// The draw list for the posture now: the number of commands, 0 when nothing changed since the last
/// build (unless `force`), -1 if it failed. Read it with `cm_live_cmds` and `cm_live_points`.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_build(l: *mut live::Live, force: i32) -> i32 {
    // SAFETY: a drawer from cm_live_new, used by one thread
    let Some(lv) = (unsafe { l.as_mut() }) else { return -1 };
    match catch_unwind(AssertUnwindSafe(|| lv.build(force != 0))) {
        Ok(true) => lv.cmds.len() as i32,
        Ok(false) => 0,
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_live_cmds(l: *const live::Live) -> *const live::Cmd {
    // SAFETY: a drawer from cm_live_new
    unsafe { l.as_ref() }.map_or(std::ptr::null(), |lv| lv.cmds.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn cm_live_points(l: *const live::Live) -> *const f32 {
    // SAFETY: a drawer from cm_live_new
    unsafe { l.as_ref() }.map_or(std::ptr::null(), |lv| lv.pts.as_ptr())
}

/// The static picture's draw list (the parts of the head that never move), read like a build's:
/// the number of commands, -1 if it failed.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_build_static(l: *mut live::Live) -> i32 {
    // SAFETY: a drawer from cm_live_new, used by one thread
    let Some(lv) = (unsafe { l.as_mut() }) else { return -1 };
    catch_unwind(AssertUnwindSafe(|| lv.build_static() as i32)).unwrap_or(-1)
}

/// Tests only (tools/live_face_test.cpp): put a check posture into the snapshot, as dump_face's
/// "postures" have them: 0 rest, 1 /ɑ/, 2 /i/, 3 /u/, 4 /p/ (lips shut); `level` the output's mean
/// square.
#[unsafe(no_mangle)]
pub extern "C" fn cm_live_snap_posture(s: *const LiveSnapHandle, which: i32, level: f64) {
    if s.is_null() {
        return;
    }
    let _ = catch_unwind(|| {
        use chimera::anatomy::human::{NEUTRAL, rest_tip};
        use chimera::phonetics::planner::vowel_table;
        let vowel = |ipa: &str| vowel_table().get("male").and_then(|v| v.get(ipa)).map(|v| v.artic.apply_to(&NEUTRAL)).unwrap_or(NEUTRAL);
        let mut a = match which {
            1 => vowel("ɑ"),
            2 => vowel("i"),
            3 => vowel("u"),
            4 => {
                let mut a = NEUTRAL;
                a.lip_ap = -0.2;
                a.jaw = 0.35;
                a
            }
            _ => NEUTRAL,
        };
        let tip = rest_tip(a.jaw, a.tb_x, a.tb_y);
        (a.tt_x, a.tt_y) = (tip.x, tip.y);
        // SAFETY: a live snapshot from cm_live_snap_new
        unsafe { &*(s as *const live::Snapshot) }.publish(&a, level);
    });
}

#[cfg(test)]
mod beat_timing {
    use super::*;
    use std::ffi::CString;

    /// Beatbox following the host's transport (120 bpm from beat 0): every step after the first
    /// BEAT_LOOKAHEAD lands exactly on its point on the timeline (even steps only: the odd ones
    /// carry swing). The steps before it land on time when their set-up fits, else as soon as the
    /// mouth can make them, always before the next sound's time, so the beat starts in order.
    #[test]
    fn the_followed_beat_lands_on_its_steps() {
        let fs = 44100.0;
        let dir = CString::new(format!("{}/../Content", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let h = cm_new(fs, dir.as_ptr(), std::ptr::null());
        assert!(!h.is_null());
        let mut params = vec![0.0f32; p::COUNT];
        cm_param_defaults(params.as_mut_ptr(), p::COUNT as i32);
        params[p::MODE] = 3.0;
        params[p::FOLLOW] = 1.0;
        let mut buf = [0.0f32; 128];
        let block = |h: *mut ChimeraMpc, playing: i32, b: f64, buf: &mut [f32; 128]| {
            cm_transport(h, playing, 1, 120.0, 1, b, 128);
            cm_set_params(h, params.as_ptr(), p::COUNT as i32);
            cm_render(h, buf.as_mut_ptr(), 128);
        };
        for _ in 0..(0.3 * fs / 128.0) as usize {
            block(h, 0, 0.0, &mut buf);
        }
        // SAFETY: the live handle from cm_new, used on this thread only
        let clock0 = unsafe { (*h).engine.clock() };
        let mut seen = std::collections::BTreeMap::new();
        let mut b = 0.0;
        for _ in 0..(3.0 * fs / 128.0) as usize {
            block(h, 1, b, &mut buf);
            b += 128.0 / fs * 2.0;
            for (n, t) in unsafe { (*h).engine.beat().recent_hits() } {
                seen.insert(n, t);
            }
        }
        let ahead_beats = BEAT_LOOKAHEAD * 2.0;
        let mut checked = 0;
        for (&n, &t) in &seen {
            let at = n as f64 / 4.0;
            assert!(at >= ahead_beats - 1e-9, "step {n} (beat {at}) was followed, not started");
            if n % 2 == 1 {
                continue;
            }
            let on_time = clock0 + at * 0.5;
            assert!((t - on_time).abs() < 1e-6, "step {n} (beat {at}): hit at {t:.6}, wanted {on_time:.6}");
            checked += 1;
        }
        assert!(checked >= 10, "only {checked} even steps followed: {seen:?}");
        // the start: in order, none early, each before the next step's time and the first
        // followed hit, each exactly when its set-up allows (or on time)
        // SAFETY: as above
        let first = unsafe { (*h).first_hits.clone() };
        assert!(!first.is_empty(), "nothing played at the start");
        let first_followed = seen.values().cloned().fold(f64::INFINITY, f64::min);
        let mut last = f64::NEG_INFINITY;
        for &(n, t) in &first {
            let on_time = clock0 + n as f64 / 4.0 * 0.5;
            let steps = unsafe { (*h).engine.beat().steps() };
            let id = steps[n as usize % steps.len()].unwrap().id;
            let lead = unsafe { (*h).engine.beat_lead(id.as_str()) };
            assert!(t >= on_time - 1e-9 && t > last && t < first_followed, "start step {n}: hit at {t:.6} (on time {on_time:.6}, last {last:.6})");
            // (the odd steps' on time carries swing)
            if n % 2 == 0 {
                let want = on_time.max(clock0 + lead);
                assert!((t - want).abs() < 1e-6, "start step {n}: hit at {t:.6}, wanted {want:.6}");
            }
            last = t;
        }
        cm_free(h);
    }
}
