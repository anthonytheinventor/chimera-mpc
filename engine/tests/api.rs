//! The engine through its C interface, as the plugin drives it: Sing mode advances through the
//! lyrics from Content/, and the vowel pad reaches the vowels it should. Each test writes a WAV
//! to build/listen/ to hear the result.
use chimera_mpc_engine::*;
use std::ffi::CString;

const FS: f64 = 44100.0;

fn content_dir() -> String {
    format!("{}/../Content", env!("CARGO_MANIFEST_DIR"))
}

fn write_wav(name: &str, x: &[f32]) {
    let dir = format!("{}/../build/listen", env!("CARGO_MANIFEST_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut b = Vec::with_capacity(44 + x.len() * 4);
    let data = (x.len() * 4) as u32;
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&(FS as u32).to_le_bytes());
    b.extend_from_slice(&((FS as u32) * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for v in x {
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(format!("{dir}/{name}"), b).unwrap();
}

struct Rig {
    h: *mut ChimeraMpc,
    params: Vec<f32>,
    /// the squares' hum notes (MIDI, 0 the hum's own) and accents, as the plugin sends them
    notes: [f32; 16],
    accents: [f32; 16],
    out: Vec<f32>,
}

impl Rig {
    fn new() -> Rig {
        let dir = CString::new(content_dir()).unwrap();
        let h = cm_new(FS, dir.as_ptr(), std::ptr::null());
        assert!(!h.is_null());
        let mut params = vec![0.0f32; p::COUNT];
        cm_param_defaults(params.as_mut_ptr(), p::COUNT as i32);
        Rig { h, params, notes: [0.0; 16], accents: [0.0; 16], out: Vec::new() }
    }

    /// An engine whose text bank was loaded with `bank` (cm_texts_save's format) first.
    fn with_texts(bank: &[u8]) -> Rig {
        let t = cm_texts_new();
        assert_eq!(cm_texts_load(t, bank.as_ptr(), bank.len() as i32), 1);
        let dir = CString::new(content_dir()).unwrap();
        let h = cm_new(FS, dir.as_ptr(), t);
        // the engine holds its own reference to the bank
        cm_texts_free(t);
        assert!(!h.is_null());
        let mut params = vec![0.0f32; p::COUNT];
        cm_param_defaults(params.as_mut_ptr(), p::COUNT as i32);
        Rig { h, params, notes: [0.0; 16], accents: [0.0; 16], out: Vec::new() }
    }

    fn set(&mut self, i: usize, v: f32) {
        self.params[i] = v;
    }

    fn render(&mut self, seconds: f64) {
        let mut buf = [0.0f32; 128];
        for _ in 0..(seconds * FS / 128.0) as usize {
            cm_set_params(self.h, self.params.as_ptr(), p::COUNT as i32);
            cm_step_notes(self.h, self.notes.as_ptr(), self.accents.as_ptr());
            cm_render(self.h, buf.as_mut_ptr(), 128);
            self.out.extend_from_slice(&buf);
        }
    }

    fn wait_for_lyrics(&mut self) {
        for _ in 0..400 {
            self.render(0.025);
            if cm_lyrics_ready(self.h) == 1 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("the lyrics were not ready within 10 s");
    }

    /// the vowel pad, as the plugin applies it: its posture written into the articulators
    fn pad(&mut self, front: f32, open: f32) {
        self.set(p::VOWEL_FRONT, front);
        self.set(p::VOWEL_OPEN, open);
        let mut a = [0.0f32; 9];
        cm_vowel_posture(self.h, front, open, a.as_mut_ptr());
        let keys = [p::TONGUE_FWD, p::TONGUE_UP, p::JAW, p::LIP_OPEN, p::PROTRUDE, p::ROUNDING, p::ROOT, p::LARYNX, p::TIP_CURL];
        for (k, x) in keys.iter().zip(a) {
            self.params[*k] = if *k == p::ROUNDING { 1.0 - x } else { x };
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        cm_free(self.h);
    }
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

#[test]
fn sing_mode_walks_through_the_lyrics() {
    let mut r = Rig::new();
    r.set(p::MODE, 0.0);
    r.set(p::LYRICS, 0.0);
    r.wait_for_lyrics();
    r.out.clear();
    // "Hello there, I am a voice made of air." on a little tune
    for note in [57, 59, 60, 62, 64, 62, 60, 59, 57, 55] {
        cm_note_on(r.h, note, 100);
        r.render(0.32);
        cm_note_off(r.h, note);
        r.render(0.06);
    }
    r.render(0.6);
    assert!(r.out.iter().all(|x| x.is_finite()));
    assert!(rms(&r.out) > 0.01, "too quiet: {}", rms(&r.out));
    assert_eq!(cm_failed(r.h), 0);
    write_wav("sing_slot1.wav", &r.out);
}

#[test]
fn the_vowel_pad_reaches_i_a_and_u() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    let mut postures = vec![];
    for (front, open) in [(1.0, 0.0), (0.45, 1.0), (0.0, 0.0)] {
        r.pad(front, open);
        postures.push((r.params[p::TONGUE_FWD], r.params[p::JAW], r.params[p::ROUNDING]));
        cm_note_on(r.h, 52, 100);
        r.render(0.8);
        cm_note_off(r.h, 52);
        r.render(0.25);
    }
    let (i, a, u) = (postures[0], postures[1], postures[2]);
    println!("tongue fwd / jaw / rounding: i {i:?}, a {a:?}, u {u:?}");
    // /i/ has the tongue forward of /u/, /a/ the most open jaw, /u/ the roundest lips
    assert!(i.0 > u.0, "tongue: i {} u {}", i.0, u.0);
    assert!(a.1 > i.1 && a.1 > u.1, "jaw: i {} a {} u {}", i.1, a.1, u.1);
    assert!(u.2 > i.2, "rounding: i {} u {}", i.2, u.2);
    assert!(r.out.iter().all(|x| x.is_finite()));
    write_wav("play_vowels_i_a_u.wav", &r.out);
}

#[test]
fn a_body_change_while_singing_keeps_going() {
    let mut r = Rig::new();
    r.set(p::MODE, 0.0);
    r.wait_for_lyrics();
    r.out.clear();
    for (k, note) in [60, 62, 64, 65, 67, 69].into_iter().enumerate() {
        r.set(p::BODY, (k % 3) as f32);
        cm_note_on(r.h, note, 100);
        r.render(0.3);
        cm_note_off(r.h, note);
        r.render(0.08);
    }
    assert!(r.out.iter().all(|x| x.is_finite()));
    assert_eq!(cm_failed(r.h), 0);
    write_wav("sing_bodies.wav", &r.out);
}

#[test]
fn speak_mode_says_lines_at_the_keys_pitch() {
    let mut r = Rig::new();
    r.set(p::MODE, 2.0);
    r.set(p::SPEECH, 1.0); // "I am a voice made of air." / "Every sound comes from a simulated airway."
    r.wait_for_lyrics();
    r.out.clear();
    for note in [60, 67] {
        cm_note_on(r.h, note, 100);
        r.render(0.1);
        cm_note_off(r.h, note);
        r.render(2.4);
    }
    assert!(r.out.iter().all(|x| x.is_finite()));
    let half = r.out.len() / 2;
    assert!(rms(&r.out[..half]) > 0.005 && rms(&r.out[half..]) > 0.005, "a line was silent: {} / {}", rms(&r.out[..half]), rms(&r.out[half..]));
    write_wav("speak_slot2.wav", &r.out);
}

#[test]
fn beatbox_plays_its_pattern_pads_and_a_hum() {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.wait_for_lyrics();
    r.out.clear();
    // the default pattern (Boots and cats) on its own tempo for two bars
    r.set(p::PLAY_BEAT, 1.0);
    r.render(5.0);
    let pattern = rms(&r.out);
    r.set(p::PLAY_BEAT, 0.0);
    r.render(0.5);
    // drum keys, then a hummed note
    for note in [36, 42, 38, 42, 36, 36, 38, 46] {
        cm_note_on(r.h, note, 110);
        r.render(0.25);
        cm_note_off(r.h, note);
    }
    cm_note_on(r.h, 69, 100);
    r.render(1.2);
    cm_note_off(r.h, 69);
    r.render(0.5);
    assert!(r.out.iter().all(|x| x.is_finite()));
    assert!(pattern > 0.005, "the pattern was silent: {pattern}");
    assert_eq!(cm_failed(r.h), 0);
    write_wav("beatbox.wav", &r.out);
}

#[test]
fn a_blend_plays_once_its_voice_is_built() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::BODY, 3.0);
    r.set(p::BODY_FEMALE, 0.5);
    r.set(p::BODY_CHILD, 0.3);
    let mut ready = false;
    for _ in 0..400 {
        r.render(0.025);
        if cm_body_ready(r.h) == 1 {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(ready, "the blended voice never arrived");
    r.out.clear();
    cm_note_on(r.h, 57, 100);
    r.render(1.0);
    cm_note_off(r.h, 57);
    r.render(0.3);
    // and back to a preset at once
    r.set(p::BODY, 0.0);
    r.render(0.05);
    assert_eq!(cm_body_ready(r.h), 1);
    assert!(r.out.iter().all(|x| x.is_finite()) && rms(&r.out) > 0.005);
    write_wav("play_blend.wav", &r.out);
}

#[test]
fn restart_starts_the_lyrics_over_when_the_transport_starts() {
    let mut r = Rig::new();
    r.set(p::MODE, 0.0);
    r.wait_for_lyrics();
    let sing = |r: &mut Rig, n: usize| {
        for _ in 0..n {
            cm_note_on(r.h, 60, 100);
            r.render(0.2);
            cm_note_off(r.h, 60);
            r.render(0.05);
        }
    };
    // three syllables in, then the transport starts: the next note is the first syllable again
    sing(&mut r, 3);
    let mark = r.out.len();
    cm_transport(r.h, 1, 1, 120.0, 1, 0.0, 128);
    sing(&mut r, 1);
    let restarted = r.out[mark..].to_vec();
    // a fresh engine's first note, for comparison
    let mut f = Rig::new();
    f.set(p::MODE, 0.0);
    f.wait_for_lyrics();
    let fresh_mark = f.out.len();
    // timed alike: both notes start at once, the transport running
    cm_transport(f.h, 1, 1, 120.0, 1, 0.0, 128);
    sing(&mut f, 1);
    let fresh = f.out[fresh_mark..].to_vec();
    // the same syllable: their spectra are close (both "Hel-"), measured as the level within 3 dB
    let (a, b) = (rms(&restarted), rms(&fresh));
    println!("restarted {a:.4}, fresh {b:.4}");
    assert!((20.0 * (a / b).log10()).abs() < 3.0);
}

/// The pitch (Hz) of a steady stretch: the autocorrelation's highest peak between 60 and 600 Hz,
/// looked for only after it first dips below zero (else the shortest lag always wins).
fn pitch_of(x: &[f32]) -> f64 {
    let (lo, hi) = ((FS / 600.0) as usize, (FS / 60.0) as usize);
    let n = x.len() - hi;
    let ac = |lag: usize| -> f64 { (0..n).map(|i| x[i] as f64 * x[i + lag] as f64).sum() };
    let mut lag = 1;
    while lag < hi && ac(lag) > 0.0 {
        lag += 1;
    }
    let mut best = (f64::MIN, lo);
    for l in lag.max(lo)..hi {
        let c = ac(l);
        if c > best.0 {
            best = (c, l);
        }
    }
    FS / best.1 as f64
}

#[test]
fn the_consonant_chart_says_a_consonant_between_two_vowels() {
    let mut r = Rig::new();
    r.set(p::MODE, 2.0);
    r.wait_for_lyrics();
    r.out.clear();
    for (c, v) in [(17.0, 0.0), (3.0, 1.0), (19.0, 2.0)] {
        // s between ah, t between ee, sh between oo
        r.set(p::PAD_VOWEL, v);
        r.set(p::CONSONANT, c);
        r.render(0.9);
        r.set(p::CONSONANT, 0.0);
        r.render(0.05);
    }
    assert!(r.out.iter().all(|x| x.is_finite()) && rms(&r.out) > 0.005, "silent: {}", rms(&r.out));
    write_wav("speak_consonants.wav", &r.out);
}

#[test]
fn mpe_bends_a_note_on_its_own_channel_and_pressure_breathes_harder() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::VIBRATO, 0.0);
    r.set(p::MPE, 1.0);
    r.render(0.05); // the engine takes the parameters at its next render
    // a note on channel 3, then that channel bent up 12 semitones (of 48)
    cm_midi(r.h, 0x92, 57, 100);
    r.render(0.8);
    let a = r.out.len();
    r.render(0.4);
    let plain = pitch_of(&r.out[a..]);
    let up = (8192.0 + 8191.0 * 12.0 / 48.0) as u32;
    cm_midi(r.h, 0xE2, (up & 127) as i32, (up >> 7) as i32);
    r.render(0.8);
    let b = r.out.len();
    r.render(0.4);
    let bent = pitch_of(&r.out[b..]);
    println!("MPE: {plain:.1} Hz, bent {bent:.1} Hz");
    assert!((bent / plain - 2.0).abs() < 0.08, "an octave up: {plain:.1} -> {bent:.1}");
    // channel pressure raises the breath: stronger high harmonics (the voice's own limiter keeps
    // the level, so loudness is not the measure), as the first difference's share of the signal
    let bright = |x: &[f32]| rms(&x.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>()) / rms(x);
    let c = r.out.len();
    r.render(0.5);
    let soft = bright(&r.out[c..]);
    cm_midi(r.h, 0xD2, 127, 0);
    r.render(0.5);
    let d = r.out.len();
    r.render(0.5);
    let hard = bright(&r.out[d..]);
    println!("pressure: high-harmonic share {soft:.4} -> {hard:.4}");
    assert!(hard > soft * 1.05);
    // without MPE, the same channel's bend is the wheel (2 semitones)
    r.set(p::MPE, 0.0);
    r.render(0.6);
    let e = r.out.len();
    r.render(0.4);
    let wheel = pitch_of(&r.out[e..]);
    println!("no MPE: {wheel:.1} Hz");
    // 12/48 of the way up the wheel's +-2 semitones: half a semitone
    assert!((wheel / plain - 2f64.powf(0.5 / 12.0)).abs() < 0.02);
    cm_midi(r.h, 0x82, 57, 0);
    write_wav("mpe.wav", &r.out);
}

/// The step of the Key parameter that types this character (as the plugin's keyboard numbers them).
fn key_of(c: char) -> f32 {
    match c {
        'a'..='z' => (c as u8 - b'a' + 1) as f32,
        ' ' => 27.0,
        '.' => 28.0,
        ',' => 29.0,
        '?' => 30.0,
        '!' => 31.0,
        '\'' => 32.0,
        '/' => 34.0, // Line
        _ => 0.0,
    }
}

#[test]
fn typed_words_are_shown_and_spoken() {
    let mut r = Rig::new();
    r.set(p::MODE, 2.0);
    r.wait_for_lyrics();
    // type into speech slot 4: clear it, then two lines
    r.set(p::TYPE_INTO, 0.0);
    r.set(p::TYPE_SLOT, 3.0);
    r.set(p::KEY, 35.0); // Clear
    r.render(0.01);
    r.set(p::KEY, 0.0);
    r.render(0.01);
    for c in "hi there/bye".chars() {
        r.set(p::KEY, key_of(c));
        r.render(0.006);
        r.set(p::KEY, 0.0);
        r.render(0.006);
    }
    let mut buf = [0u8; 64];
    cm_text_preview(r.h, buf.as_mut_ptr(), 64);
    let shown = std::ffi::CStr::from_bytes_until_nul(&buf).unwrap().to_str().unwrap().to_string();
    println!("typed: {shown:?}");
    assert_eq!(shown, "hi there/bye|");
    // Del takes the last letter away
    r.set(p::KEY, 33.0);
    r.render(0.01);
    r.set(p::KEY, 0.0);
    r.render(0.01);
    cm_text_preview(r.h, buf.as_mut_ptr(), 64);
    assert_eq!(std::ffi::CStr::from_bytes_until_nul(&buf).unwrap().to_str().unwrap(), "hi there/by|");
    // after the pause the slot is planned again: speak it (slot 4, from its first line)
    r.render(0.8);
    std::thread::sleep(std::time::Duration::from_millis(600));
    r.render(0.2);
    r.set(p::SPEECH, 3.0);
    r.render(0.05);
    r.out.clear();
    cm_note_on(r.h, 60, 100);
    r.render(0.1);
    cm_note_off(r.h, 60);
    r.render(1.4);
    assert!(rms(&r.out) > 0.005, "silent: {}", rms(&r.out));
    write_wav("typed_hi_there.wav", &r.out);
}

#[test]
fn typed_texts_survive_a_save_and_load() {
    let bank = cm_texts_new();
    let data = b"CMT1\x00\x02\x05\x00hello";
    assert_eq!(cm_texts_load(bank, data.as_ptr(), data.len() as i32), 1);
    let n = cm_texts_save(bank, std::ptr::null_mut(), 0);
    let mut out = vec![0u8; n as usize];
    assert_eq!(cm_texts_save(bank, out.as_mut_ptr(), n), n);
    // the same slot
    assert_eq!(&out, b"CMT1\x00\x02\x05\x00hello");
    // and it loads back the same
    assert_eq!(cm_texts_load(bank, out.as_ptr(), out.len() as i32), 1);
    let mut again = vec![0u8; n as usize];
    assert_eq!(cm_texts_save(bank, again.as_mut_ptr(), n), n);
    assert_eq!(again, out);
    assert_eq!(cm_texts_load(bank, b"nope".as_ptr(), 4), 0);
    cm_texts_free(bank);
}

/// A slot holds 4096 characters: a text that long survives a save and load whole, and one longer
/// is cut at 4096.
#[test]
fn a_slot_holds_4096_characters() {
    let bank = cm_texts_new();
    let long: String = "la ".repeat(1500); // 4500 characters
    let mut data = b"CMT1\x01\x00".to_vec();
    data.extend_from_slice(&(long.len() as u16).to_le_bytes());
    data.extend_from_slice(long.as_bytes());
    assert_eq!(cm_texts_load(bank, data.as_ptr(), data.len() as i32), 1);
    let n = cm_texts_save(bank, std::ptr::null_mut(), 0);
    let mut out = vec![0u8; n as usize];
    cm_texts_save(bank, out.as_mut_ptr(), n);
    let len = u16::from_le_bytes([out[6], out[7]]) as usize;
    assert_eq!(len, 4096);
    assert_eq!(&out[8..8 + len], &long.as_bytes()[..4096]);
    cm_texts_free(bank);
}

#[test]
fn breathe_left_on_in_play_does_not_breathe_in_another_mode() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::BREATHE, 1.0);
    r.render(1.0);
    assert!(rms(&r.out[r.out.len() / 2..]) > 0.005, "Breathe makes no sound in Play");
    // to Sing with Breathe still on, no note: silence once the breath has died away
    r.set(p::MODE, 0.0);
    r.render(1.5);
    r.out.clear();
    r.render(0.5);
    assert!(rms(&r.out) < 1e-3, "the voice kept breathing in Sing: {}", rms(&r.out));
    // Breathe off there, back to Play: still silent with no key held
    r.set(p::BREATHE, 0.0);
    r.render(0.1);
    r.set(p::MODE, 1.0);
    r.render(1.5);
    r.out.clear();
    r.render(0.5);
    assert!(rms(&r.out) < 1e-3, "the voice is stuck on in Play: {}", rms(&r.out));
}

#[test]
fn drum_hits_are_reported_for_the_screen() {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.render(0.2);
    let mut shown = [0i32; 4];
    cm_display(r.h, shown.as_mut_ptr());
    let before = shown[3];
    // a GM drum key outside the pads' notes (36-51): crash cymbal 2 -> the crash pad (9: "kch")
    cm_note_on(r.h, 57, 100);
    r.render(0.05);
    cm_note_off(r.h, 57);
    cm_display(r.h, shown.as_mut_ptr());
    assert_eq!(shown[2], 9, "the crash's pad");
    assert_ne!(shown[3], before, "the hit count moved");
    // the kit pad Kick (1), tapped on the screen
    r.set(p::PAD, 1.0);
    r.render(0.05);
    r.set(p::PAD, 0.0);
    r.render(0.05);
    cm_display(r.h, shown.as_mut_ptr());
    assert_eq!(shown[2], 1, "the kick's pad");
    // the beat's own steps light their pads as they sound
    r.set(p::FOLLOW, 0.0);
    r.set(p::PLAY_BEAT, 1.0);
    let mut seen = std::collections::HashSet::new();
    for _ in 0..80 {
        r.render(0.025);
        cm_display(r.h, shown.as_mut_ptr());
        seen.insert(shown[2]);
    }
    assert!(seen.len() >= 3, "the beat lit only {seen:?}");
}

/// Render `blocks` blocks of 128 with the host's transport playing at 120 bpm from `beats`;
/// returns the pads the screen was told about and the beat position reached.
fn follow_host(r: &mut Rig, beats: f64, blocks: usize) -> (std::collections::HashSet<i32>, f64) {
    let mut seen = std::collections::HashSet::new();
    let mut b = beats;
    let mut buf = [0.0f32; 128];
    let mut shown = [0i32; 4];
    for _ in 0..blocks {
        cm_transport(r.h, 1, 1, 120.0, 1, b, 128);
        cm_set_params(r.h, r.params.as_ptr(), p::COUNT as i32);
        cm_render(r.h, buf.as_mut_ptr(), 128);
        b += 128.0 / FS * 2.0;
        cm_display(r.h, shown.as_mut_ptr());
        seen.insert(shown[2]);
    }
    (seen, b)
}

#[test]
fn the_beat_lights_its_pads_while_following_the_host_and_after_a_body_change() {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.set(p::FOLLOW, 1.0);
    r.render(0.2);
    let (seen, beats) = follow_host(&mut r, 0.0, 700);
    assert!(seen.len() >= 3, "following the host, the beat lit only {seen:?}");
    // a body change starts the new voice's clock at zero: the lights go on
    r.set(p::BODY, 1.0);
    let (seen, _) = follow_host(&mut r, beats, 700);
    assert!(seen.len() >= 3, "after a body change, the beat lit only {seen:?}");
}

#[test]
fn gain_turns_the_voice_up_into_its_limiter_without_clipping() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::GAIN, 12.0);
    r.set(p::BREATHE, 1.0);
    r.render(1.5);
    let peak = r.out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak <= 1.0, "Gain +12 dB clipped: peak {peak}");
    let loud = rms(&r.out[r.out.len() / 2..]);
    let mut q = Rig::new();
    q.set(p::MODE, 1.0);
    q.set(p::GAIN, -12.0);
    q.set(p::BREATHE, 1.0);
    q.render(1.5);
    let soft = rms(&q.out[q.out.len() / 2..]);
    assert!(loud > soft * 2.0, "Gain does not change the level: {loud} vs {soft}");
}

#[test]
fn the_keyboard_does_not_type_while_the_sequence_plays() {
    let mut r = Rig::new();
    r.render(0.3);
    let mut buf = [0u8; 64];
    let before = cm_text_preview(r.h, buf.as_mut_ptr(), 64);
    let mut out = [0.0f32; 128];
    // a recorded tap played back by the sequence: ignored
    for k in [1.0f32, 0.0] {
        r.set(p::KEY, k);
        cm_transport(r.h, 1, 1, 120.0, 1, 0.0, 128);
        cm_set_params(r.h, r.params.as_ptr(), p::COUNT as i32);
        cm_render(r.h, out.as_mut_ptr(), 128);
    }
    let during = cm_text_preview(r.h, buf.as_mut_ptr(), 64);
    assert_eq!(before, during, "a key typed while the sequence played");
    // stopped: the same tap types
    for k in [1.0f32, 0.0] {
        r.set(p::KEY, k);
        cm_transport(r.h, 0, 1, 120.0, 1, 0.0, 128);
        cm_set_params(r.h, r.params.as_ptr(), p::COUNT as i32);
        cm_render(r.h, out.as_mut_ptr(), 128);
    }
    // (a tap that finds the text bank busy with the engine's thread is typed at a later block)
    for _ in 0..40 {
        if cm_text_preview(r.h, buf.as_mut_ptr(), 64) != during {
            break;
        }
        r.render(0.025);
    }
    assert_ne!(cm_text_preview(r.h, buf.as_mut_ptr(), 64), during, "a tap did not type while stopped");
}

/// Breathe's drone sounds at the Pitch control's pitch with no key down: a key sets the pitch only
/// while it is held, and Breathe switched off and on again after one still drones at Pitch.
#[test]
fn breathe_drones_at_the_pitch_control_after_a_key() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::VIBRATO, 0.0);
    r.set(p::PITCH, 110.0);
    r.render(0.3);
    r.set(p::BREATHE, 1.0);
    r.render(1.0);
    let a = r.out.len();
    r.render(0.4);
    let drone = pitch_of(&r.out[a..]);
    cm_midi(r.h, 0x90, 69, 100); // A4, 440 Hz
    r.render(0.8);
    let b = r.out.len();
    r.render(0.4);
    let key = pitch_of(&r.out[b..]);
    cm_midi(r.h, 0x80, 69, 0);
    r.render(1.0);
    let c = r.out.len();
    r.render(0.4);
    let after = pitch_of(&r.out[c..]);
    r.set(p::BREATHE, 0.0);
    r.render(0.6);
    r.set(p::BREATHE, 1.0);
    r.render(1.0);
    let d = r.out.len();
    r.render(0.4);
    let again = pitch_of(&r.out[d..]);
    println!("Breathe: drone {drone:.1} Hz, key {key:.1} Hz, after the key {after:.1} Hz, off and on {again:.1} Hz");
    assert!((drone - 110.0).abs() < 4.0, "the drone is not at Pitch: {drone:.1} Hz");
    assert!((key - 440.0).abs() < 12.0, "the key does not set the pitch: {key:.1} Hz");
    assert!((after - 110.0).abs() < 4.0, "the drone stays at the key's pitch after it is released: {after:.1} Hz");
    assert!((again - 110.0).abs() < 4.0, "Breathe on again drones at the last key's pitch: {again:.1} Hz");
}

/// The same when a held key ends without its note-off: all notes off (the host's reset, a state or
/// program load), MIDI CC 123, or the sequence stopping.
#[test]
fn breathe_drones_at_the_pitch_control_after_notes_are_stopped() {
    let ends: [(&str, fn(&mut Rig)); 3] = [
        ("all notes off", |r| cm_all_notes_off(r.h)),
        ("CC 123", |r| cm_midi(r.h, 0xB0, 123, 0)),
        ("transport stop", |r| {
            cm_transport(r.h, 1, 1, 120.0, 1, 0.0, 128);
            r.render(0.2);
            cm_transport(r.h, 0, 1, 120.0, 1, 0.0, 128);
        }),
    ];
    for (what, end) in ends {
        let mut r = Rig::new();
        r.set(p::MODE, 1.0);
        r.set(p::VIBRATO, 0.0);
        r.set(p::PITCH, 110.0);
        r.set(p::BREATHE, 1.0);
        r.render(0.5);
        cm_midi(r.h, 0x90, 69, 100); // A4 held
        r.render(0.6);
        end(&mut r);
        r.render(1.0);
        let a = r.out.len();
        r.render(0.4);
        let after = pitch_of(&r.out[a..]);
        println!("Breathe after {what}: {after:.1} Hz");
        assert!((after - 110.0).abs() < 4.0, "after {what} the drone stays at the key's pitch: {after:.1} Hz");
    }
}

#[test]
fn breathe_off_in_play_stops_the_voice() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.render(0.3);
    r.set(p::BREATHE, 1.0);
    r.render(1.0);
    assert!(rms(&r.out[r.out.len() - 4410..]) > 0.005, "Breathe makes no sound");
    r.set(p::BREATHE, 0.0);
    r.render(0.6);
    r.out.clear();
    r.render(0.3);
    assert!(rms(&r.out) < 1e-3, "the voice goes on after Breathe is off: {}", rms(&r.out));
}

#[test]
fn a_tap_types_even_when_the_key_never_reaches_a_block() {
    let mut r = Rig::new();
    r.wait_for_lyrics(); // the worker has filled the bank
    r.render(0.3);
    let mut buf = [0u8; 64];
    let before = cm_text_preview(r.h, buf.as_mut_ptr(), 64);
    // the plugin hands the tap over directly; the Key parameter itself stays 0
    cm_tap(r.h, p::KEY as i32, key_of('h') as i32);
    r.render(0.2);
    let after = cm_text_preview(r.h, buf.as_mut_ptr(), 64);
    assert_ne!(before, after, "the tap did not type");
    let n = buf.iter().position(|&b| b == 0).unwrap_or(64);
    let text = std::str::from_utf8(&buf[..n]).unwrap();
    assert!(text.ends_with("h|"), "typed text: {text}");
}

/// The face's frames now, as the plugin reads them once a block: jaw, tongue, upper lip, lower lip,
/// larynx, sound (cm_face), then the soft palate (cm_display).
fn face_now(r: &mut Rig) -> [i32; 7] {
    let (mut f, mut d) = ([0i32; 6], [0i32; 4]);
    cm_face(r.h, f.as_mut_ptr());
    cm_display(r.h, d.as_mut_ptr());
    [f[0], f[1], f[2], f[3], f[4], f[5], d[1]]
}

/// Render `seconds` in blocks of 128, reading the face after each block as the plugin does;
/// returns the last reading.
fn render_face(r: &mut Rig, seconds: f64) -> [i32; 7] {
    let mut shown = face_now(r);
    for _ in 0..(seconds * 20.0).ceil() as usize {
        r.render(0.05);
        shown = face_now(r);
    }
    shown
}

#[test]
fn each_face_layer_follows_its_knob_in_play() {
    let mut frames = [0i32; 6];
    cm_face_frames(frames.as_mut_ptr());
    let mut rest = [0i32; 6];
    cm_face_rest(rest.as_mut_ptr());
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    let at_rest = render_face(&mut r, 0.6);
    for (k, (&s, &n)) in at_rest.iter().zip(frames.iter()).enumerate() {
        assert!(s >= 0 && s < n, "layer {k}: frame {s} of {n}");
    }
    assert_eq!(&at_rest[..5], &rest[..5], "the rest frames the plugin starts its parameters at: live {at_rest:?}, rest {rest:?}");
    assert_eq!(at_rest[6], 0, "the soft palate is shut at rest");
    let defaults = r.params.clone();
    // (knob, value, the layers that must move: indices into face_now)
    let moves: [(usize, f32, &[usize]); 8] = [
        (p::JAW, 2.0, &[0]),
        (p::TONGUE_UP, 7.8, &[1]),
        (p::TONGUE_FWD, 1.4, &[1]),
        (p::LIP_OPEN, 1.9, &[2, 3]),
        (p::PROTRUDE, 1.3, &[2, 3]),
        (p::LARYNX, -1.4, &[4]),
        (p::VELUM, 1.0, &[6]),
        (p::TIP_UP, 9.0, &[1]),
    ];
    for (knob, value, layers) in moves {
        r.params = defaults.clone();
        r.params[p::MODE] = 1.0;
        render_face(&mut r, 0.6);
        let before = face_now(&mut r);
        r.set(knob, value);
        let after = render_face(&mut r, 0.6);
        for &l in layers {
            assert_ne!(before[l], after[l], "knob {knob} to {value}: layer {l} stayed at frame {}", before[l]);
        }
    }
    // the vowel pad moves the tongue, jaw and lips together
    r.params = defaults.clone();
    r.params[p::MODE] = 1.0;
    r.pad(1.0, 0.0);
    let i = render_face(&mut r, 0.6);
    r.pad(0.5, 1.0);
    let a = render_face(&mut r, 0.6);
    assert_ne!(i[1], a[1], "the tongue from i to a");
    assert_ne!(i[0], a[0], "the jaw from i to a");
}

#[test]
fn the_sound_layer_lights_while_the_voice_sounds() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    assert_eq!(render_face(&mut r, 0.5)[5], 0, "silent: the sound layer is dark");
    // a held note
    cm_note_on(r.h, 48, 100);
    let mut lit = 0;
    for _ in 0..20 {
        lit = lit.max(render_face(&mut r, 0.05)[5]);
    }
    assert!(lit > 0, "a held note leaves the sound layer dark");
    cm_note_off(r.h, 48);
    assert_eq!(render_face(&mut r, 1.5)[5], 0, "the sound layer goes dark after the note");
    // Breathe, no key
    r.set(p::BREATHE, 1.0);
    let breathing = render_face(&mut r, 1.0)[5];
    assert!(breathing > 0, "Breathe leaves the sound layer dark");
    // louder breath, a brighter fan
    r.set(p::BREATH, 20.0);
    r.set(p::GAIN, 6.0);
    let loud = render_face(&mut r, 1.0)[5];
    assert!(loud >= breathing, "more breath dimmed the fan: {breathing} -> {loud}");
    r.set(p::BREATHE, 0.0);
    assert_eq!(render_face(&mut r, 1.5)[5], 0, "silent again after Breathe");
}

#[test]
fn the_face_follows_speech() {
    let mut r = Rig::new();
    r.wait_for_lyrics();
    r.set(p::MODE, 2.0);
    r.render(0.1);
    cm_note_on(r.h, 60, 100);
    let mut seen = [std::collections::HashSet::new(), std::collections::HashSet::new(), std::collections::HashSet::new(), std::collections::HashSet::new()];
    for _ in 0..60 {
        let f = render_face(&mut r, 0.03);
        for (s, v) in seen.iter_mut().zip([f[0], f[1], f[3], f[5]]) {
            s.insert(v);
        }
    }
    cm_note_off(r.h, 60);
    assert!(seen[0].len() >= 2, "the jaw stood still while speaking: {:?}", seen[0]);
    assert!(seen[1].len() >= 4, "the tongue barely moved while speaking: {:?}", seen[1]);
    assert!(seen[2].len() >= 2, "the lower lip stood still while speaking: {:?}", seen[2]);
    assert!(seen[3].len() >= 2, "the sound layer did not follow the speech: {:?}", seen[3]);
}

#[test]
fn the_pads_play_the_beatbox_squares_and_light_them() {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.set(p::FOLLOW, 0.0);
    for i in 0..16 {
        r.set(p::STEP_1 + i, 0.0); // all rests
    }
    r.set(p::STEP_1, 1.0); // square 1: kick
    r.render(0.3);
    let mut lit = [0i32; 2];
    // pad 1 (note 36): square 1 lights and its kick sounds
    cm_note_on(r.h, PAD_NOTE_FIRST as i32, 110);
    r.out.clear();
    r.render(0.4);
    cm_note_off(r.h, PAD_NOTE_FIRST as i32);
    cm_step_lit(r.h, lit.as_mut_ptr());
    assert_eq!(lit[0], 1, "square 1 lit");
    assert!(rms(&r.out) > 0.003, "pad 1 played nothing: {}", rms(&r.out));
    let count = lit[1];
    // pad 6 (note 41) on a rest: square 6 lights, nothing sounds
    r.render(0.6);
    cm_note_on(r.h, PAD_NOTE_FIRST as i32 + 5, 110);
    r.out.clear();
    r.render(0.3);
    cm_note_off(r.h, PAD_NOTE_FIRST as i32 + 5);
    cm_step_lit(r.h, lit.as_mut_ptr());
    assert_eq!(lit[0], 6, "square 6 lit");
    assert_ne!(lit[1], count, "the count moved");
    assert!(rms(&r.out) < 1e-3, "a rest square sounded: {}", rms(&r.out));
    // the beat lights the steps it reaches, rests too
    r.set(p::PLAY_BEAT, 1.0);
    let mut seen = std::collections::HashSet::new();
    for _ in 0..120 {
        r.render(0.025);
        cm_step_lit(r.h, lit.as_mut_ptr());
        seen.insert(lit[0]);
    }
    assert!(seen.len() >= 8, "the beat lit only {seen:?}");
}

/// Power at `hz` (Goertzel over the whole signal, Hann window).
fn tone_power(x: &[f32], hz: f64) -> f64 {
    let n = x.len();
    let w = 2.0 * std::f64::consts::PI * hz / FS;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for (i, &v) in x.iter().enumerate() {
        let win = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos();
        let s = v as f64 * win + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - c * s1 * s2
}

#[test]
fn consonants_have_no_tone_at_a_quarter_of_the_rate() {
    // geometry every 4 samples at 1x made an 11 kHz line at consonants; the voice notches it
    let mut r = Rig::new();
    r.set(p::MODE, 2.0);
    r.wait_for_lyrics();
    r.render(0.5);
    r.out.clear();
    for _ in 0..3 {
        cm_note_on(r.h, 60, 100);
        r.render(0.05);
        cm_note_off(r.h, 60);
        r.render(1.4);
    }
    let line = tone_power(&r.out, FS / 4.0);
    // the neighbourhood: a few frequencies around 9.5 kHz, where the voice has its own noise
    let around = [9300.0, 9500.0, 9700.0].iter().map(|&f| tone_power(&r.out, f)).sum::<f64>() / 3.0;
    let db = 10.0 * (line / around.max(1e-30)).log10();
    eprintln!("11025 Hz vs 9.5 kHz: {db:.1} dB");
    assert!(db < -20.0, "a tone at fs/4: {db:.1} dB against its neighbourhood");
}

#[test]
fn play_breathes_harder_for_a_harder_key() {
    let level = |vel: i32| {
        let mut r = Rig::new();
        r.set(p::MODE, 1.0);
        r.render(0.3);
        cm_note_on(r.h, 48, vel);
        r.out.clear();
        r.render(1.0);
        rms(&r.out[r.out.len() / 2..])
    };
    let (soft, hard) = (level(25), level(127));
    assert!(hard > soft * 1.2, "velocity does not change Play's breath: soft {soft}, hard {hard}");
}

/// When the hit of a beatbox pad lands after its note (its loudest moment), in ms.
fn pad_hit_ms(playing: bool, square_sound: f32) -> f64 {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.set(p::FOLLOW, 0.0);
    for i in 0..16 {
        r.set(p::STEP_1 + i, 0.0);
    }
    r.set(p::STEP_1, square_sound);
    let mut buf = [0.0f32; 128];
    let mut block = |r: &mut Rig| {
        cm_transport(r.h, playing as i32, 1, 120.0, 1, 0.0, 128);
        cm_set_params(r.h, r.params.as_ptr(), p::COUNT as i32);
        cm_render(r.h, buf.as_mut_ptr(), 128);
        r.out.extend_from_slice(&buf);
    };
    for _ in 0..100 {
        block(&mut r);
    }
    r.out.clear();
    cm_note_on(r.h, PAD_NOTE_FIRST as i32, 110);
    for _ in 0..140 {
        block(&mut r);
    }
    // the hit is the burst: the loudest 2 ms window
    let w = (0.002 * FS) as usize;
    let e: Vec<f32> = r.out.windows(w).step_by(16).map(|x| x.iter().map(|v| v * v).sum::<f32>()).collect();
    let i = e.iter().enumerate().fold((0, 0.0f32), |b, (i, &v)| if v > b.1 { (i, v) } else { b }).0;
    (i * 16 + w / 2) as f64 / FS * 1000.0
}

#[test]
fn beatbox_pads_hit_as_soon_as_the_mouth_can_with_the_sequence_running_or_not() {
    // square 1 as a kick (1) or a hat (2): different set-up times. The MPC does not compensate a
    // plugin's latency, so nothing is held back while the sequence runs (lib.rs BEAT_LOOKAHEAD)
    let (kick, hat) = (pad_hit_ms(true, 1.0), pad_hit_ms(true, 2.0));
    let (kick0, hat0) = (pad_hit_ms(false, 1.0), pad_hit_ms(false, 2.0));
    eprintln!("sequence running: kick {kick:.1} ms, hat {hat:.1} ms; stopped: kick {kick0:.1} ms, hat {hat0:.1} ms");
    assert!((kick - kick0).abs() < 3.0, "the kick waits while the sequence runs: {kick:.1} vs {kick0:.1} ms");
    assert!((hat - hat0).abs() < 3.0, "the hat waits while the sequence runs: {hat:.1} vs {hat0:.1} ms");
    assert!(kick < 178.0 && hat < 178.0, "later than the mouth needs: kick {kick:.1}, hat {hat:.1} ms");
}

/// Sing "ah", then "stra" (lyrics typed into slot 1); returns when each vowel arrives after its
/// note (ms): the first 5 ms window at half the note's loudest.
fn sung_vowels_ms(playing: bool) -> (f64, f64) {
    let mut r = Rig::new();
    r.set(p::MODE, 0.0);
    r.wait_for_lyrics();
    r.set(p::TYPE_INTO, 1.0);
    r.set(p::TYPE_SLOT, 0.0);
    r.set(p::LYRICS, 0.0);
    r.set(p::KEY, 35.0); // Clear
    r.render(0.01);
    r.set(p::KEY, 0.0);
    r.render(0.01);
    for c in "ah stra".chars() {
        r.set(p::KEY, key_of(c));
        r.render(0.006);
        r.set(p::KEY, 0.0);
        r.render(0.006);
    }
    // the pause, then the lyrics are planned again
    for _ in 0..60 {
        r.render(0.02);
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let mut buf = [0.0f32; 128];
    // the transport running (or not) before the notes; Restart off, so starting it keeps the cursor
    r.set(p::RESTART, 0.0);
    for _ in 0..20 {
        cm_transport(r.h, playing as i32, 1, 120.0, 1, 0.0, 128);
        cm_set_params(r.h, r.params.as_ptr(), p::COUNT as i32);
        cm_render(r.h, buf.as_mut_ptr(), 128);
    }
    let mut note = |r: &mut Rig, n: i32| -> f64 {
        r.out.clear();
        cm_note_on(r.h, n, 100);
        for _ in 0..(0.7 * FS / 128.0) as usize {
            cm_transport(r.h, playing as i32, 1, 120.0, 1, 0.0, 128);
            cm_set_params(r.h, r.params.as_ptr(), p::COUNT as i32);
            cm_render(r.h, buf.as_mut_ptr(), 128);
            r.out.extend_from_slice(&buf);
        }
        cm_note_off(r.h, n);
        for _ in 0..(0.5 * FS / 128.0) as usize {
            cm_transport(r.h, playing as i32, 1, 120.0, 1, 0.0, 128);
            cm_set_params(r.h, r.params.as_ptr(), p::COUNT as i32);
            cm_render(r.h, buf.as_mut_ptr(), 128);
        }
        let w = (0.005 * FS) as usize;
        let e: Vec<f32> = r.out.chunks(w).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect();
        let top = e.iter().cloned().fold(0.0f32, f32::max);
        e.iter().position(|&v| v >= 0.5 * top).unwrap() as f64 * 5.0
    };
    (note(&mut r, 57), note(&mut r, 59))
}

#[test]
fn sung_notes_start_at_once_with_the_sequence_running_or_not() {
    let (ah, stra) = sung_vowels_ms(true);
    let (ah0, stra0) = sung_vowels_ms(false);
    eprintln!("sequence running: ah {ah:.0} ms, stra {stra:.0} ms; stopped: ah {ah0:.0} ms, stra {stra0:.0} ms");
    assert!((ah - ah0).abs() < 10.0 && (stra - stra0).abs() < 10.0, "a note waits while the sequence runs: ah {ah:.0}/{ah0:.0}, stra {stra:.0}/{stra0:.0} ms");
    assert!(stra0 > ah0 + 40.0, "'stra' should reach its vowel later (its consonants first): ah {ah0:.0}, stra {stra0:.0} ms");
    assert!(ah0 < 120.0, "'ah' is not immediate: {ah0:.0} ms");
}

impl Rig {
    fn wait_for_body(&mut self, secs: usize) -> bool {
        for _ in 0..secs * 40 {
            self.render(0.025);
            if cm_body_ready(self.h) == 1 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        false
    }
}

#[test]
fn the_same_blend_after_a_preset_is_built_again() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::BODY, 3.0);
    r.set(p::BODY_FEMALE, 0.5);
    r.set(p::BODY_CHILD, 0.3);
    assert!(r.wait_for_body(10), "the first blend never arrived");
    r.set(p::BODY, 0.0);
    r.render(0.2);
    assert_eq!(cm_body_ready(r.h), 1);
    std::thread::sleep(std::time::Duration::from_millis(200));
    r.render(0.2);
    r.set(p::BODY, 3.0);
    assert!(r.wait_for_body(10), "back to the same Blend mix, the blended voice never arrives");
}

#[test]
fn a_parked_voice_brings_back_no_stale_beat_hits() {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.set(p::MIC, 0.0);
    r.set(p::PLAY_BEAT, 1.0);
    r.render(1.03);
    // switch body and stop the beat in the same block, then back to the first body
    r.set(p::BODY, 1.0);
    r.set(p::PLAY_BEAT, 0.0);
    r.render(1.5);
    r.set(p::BODY, 0.0);
    r.out.clear();
    r.render(0.6);
    assert!(rms(&r.out) < 0.002, "stale hits from the parked voice: rms {}", rms(&r.out));
}

/// How long Speak's first and second lines sound (s), with or without a body change between.
fn speak_two_lines(change_body: bool) -> (f64, f64) {
    let mut r = Rig::new();
    r.set(p::MODE, 2.0);
    r.set(p::SPEECH, 1.0);
    r.wait_for_lyrics();
    let mut voiced = |r: &mut Rig, s: f64| {
        r.out.clear();
        r.render(s);
        r.out.chunks(128).filter(|c| (c.iter().map(|x| x * x).sum::<f32>() / 128.0).sqrt() > 0.003).count() as f64 * 128.0 / FS
    };
    cm_note_on(r.h, 60, 100);
    let a = voiced(&mut r, 3.0);
    cm_note_off(r.h, 60);
    if change_body {
        r.set(p::BODY, 1.0);
        r.render(0.1);
        r.set(p::BODY, 0.0);
        r.render(0.1);
    }
    cm_note_on(r.h, 60, 100);
    let b = voiced(&mut r, 4.0);
    (a, b)
}

#[test]
fn a_body_change_keeps_the_next_line() {
    let plain = speak_two_lines(false);
    let changed = speak_two_lines(true);
    eprintln!("plain {plain:?}, with a body change {changed:?}");
    assert!((changed.1 - plain.1).abs() < 0.3, "after a body change the second note said another line: {changed:?} vs {plain:?}");
}

#[test]
fn the_cursor_moves_where_keys_type_and_delete() {
    let mut r = Rig::new();
    r.set(p::MODE, 2.0);
    r.wait_for_lyrics();
    r.set(p::TYPE_INTO, 0.0);
    r.set(p::TYPE_SLOT, 2.0);
    let preview = |r: &mut Rig| {
        r.render(0.01);
        let mut buf = [0u8; 64];
        cm_text_preview(r.h, buf.as_mut_ptr(), 64);
        std::ffi::CStr::from_bytes_until_nul(&buf).unwrap().to_str().unwrap().to_string()
    };
    r.render(0.05); // the slot settings reach the engine before the taps
    cm_tap(r.h, p::KEY as i32, 35); // Clear
    for c in "helo".chars() {
        cm_tap(r.h, p::KEY as i32, key_of(c) as i32);
    }
    assert_eq!(preview(&mut r), "helo|");
    // one character back: between "hel" and "o"; type "l"
    cm_text_cursor(r.h, 1);
    assert_eq!(preview(&mut r), "hel|o");
    cm_tap(r.h, p::KEY as i32, key_of('l') as i32);
    assert_eq!(preview(&mut r), "hell|o", "typed at the cursor");
    // Del takes the character before the cursor
    cm_tap(r.h, p::KEY as i32, 33);
    cm_tap(r.h, p::KEY as i32, 33);
    assert_eq!(preview(&mut r), "he|o", "deleted before the cursor");
    // past the start: at the start
    cm_text_cursor(r.h, 50);
    assert_eq!(preview(&mut r), "|heo");
    cm_text_cursor(r.h, 0);
    assert_eq!(preview(&mut r), "heo|");
}

#[test]
fn the_preview_wraps_into_two_rows_around_the_cursor() {
    let bank = texts::new_bank();
    let mut b = bank.lock().unwrap();
    let text = "the quick brown fox jumps over the lazy dog and keeps on running far away";
    b.slots[0][0].set(text);
    let mut out = [0u8; texts::PREVIEW_BYTES];
    let show = |b: &texts::TextBank, from_end: usize, out: &mut [u8; texts::PREVIEW_BYTES]| {
        let n = b.preview(0, 0, from_end, out);
        std::str::from_utf8(&out[..n]).unwrap().to_string()
    };
    // at the end: the last row and the one before it, broken at spaces, each within 30 characters
    let end = show(&b, 0, &mut out);
    let rows: Vec<&str> = end.split('\n').collect();
    assert_eq!(rows.len(), 2, "{end:?}");
    assert!(rows.iter().all(|r| r.len() <= 31), "{rows:?}");
    assert!(rows[1].ends_with("away|"), "{rows:?}");
    // near the start: the first two rows, the cursor in the first
    let start = show(&b, text.len() - 4, &mut out);
    assert!(start.starts_with("the |quick"), "{start:?}");
    // every word of the text is whole in some row (breaks only at spaces)
    assert!(!end.contains("unn\n") && !start.contains("ow\nn"), "{end:?} {start:?}");
}

#[test]
fn pad_1_note_maps_the_pads_chromatic_and_classic() {
    // Chromatic C1 (the default), Chromatic C-2, a Pad Perform run from C0, and the top of the range
    for base in [36u8, 0, 24, PAD_BASE_MAX] {
        for i in 0..16u8 {
            assert_eq!(pad_square(base + i, base), Some(i as usize), "base {base}, pad {}", i + 1);
        }
        if base > 0 {
            assert_eq!(pad_square(base - 1, base), None);
        }
        if base + 16 < 128 {
            assert_eq!(pad_square(base + 16, base), None);
        }
    }
    // the classic MPC map: A01 37, A02 36, A03 42, A04 82 ... A16 53
    assert_eq!(pad_square(37, PAD_NOTES_CLASSIC), Some(0));
    assert_eq!(pad_square(36, PAD_NOTES_CLASSIC), Some(1));
    assert_eq!(pad_square(42, PAD_NOTES_CLASSIC), Some(2));
    assert_eq!(pad_square(82, PAD_NOTES_CLASSIC), Some(3));
    assert_eq!(pad_square(53, PAD_NOTES_CLASSIC), Some(15));
    assert_eq!(pad_square(39, PAD_NOTES_CLASSIC), None, "not a pad: a GM drum key");
    let mut sorted = CLASSIC_PADS;
    sorted.sort();
    assert!(sorted.windows(2).all(|w| w[0] != w[1]), "each pad its own note");
    // Learn: pad 1's note starts a chromatic run, except 37 (classic A01)
    assert_eq!(learned_pad_notes(36), 36);
    assert_eq!(learned_pad_notes(0), 0);
    assert_eq!(learned_pad_notes(24), 24);
    assert_eq!(learned_pad_notes(37), PAD_NOTES_CLASSIC);
    assert_eq!(learned_pad_notes(120), PAD_BASE_MAX);
    // the default stays Chromatic C1
    let mut d = vec![0.0f32; p::COUNT];
    cm_param_defaults(d.as_mut_ptr(), p::COUNT as i32);
    assert_eq!(d[p::PAD_NOTES], PAD_NOTE_FIRST as f32);
    assert_eq!(PAD_NOTE_FIRST, 36);
}

/// Beatbox with every square a rest except `sounds` (square, step value).
fn beatbox_rig(sounds: &[(usize, f32)]) -> Rig {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.set(p::FOLLOW, 0.0);
    for i in 0..16 {
        r.set(p::STEP_1 + i, 0.0);
    }
    for &(i, v) in sounds {
        r.set(p::STEP_1 + i, v);
    }
    r.render(0.3);
    r
}

/// Tap `note`: (square lit, the count moved, rms of the next `secs`, cm_pad_notes).
fn tap(r: &mut Rig, note: i32, secs: f64) -> (i32, bool, f64, [i32; 3]) {
    let mut lit = [0i32; 2];
    cm_step_lit(r.h, lit.as_mut_ptr());
    let before = lit[1];
    cm_note_on(r.h, note, 110);
    r.out.clear();
    r.render(secs);
    cm_note_off(r.h, note);
    cm_step_lit(r.h, lit.as_mut_ptr());
    let mut notes = [0i32; 3];
    cm_pad_notes(r.h, notes.as_mut_ptr());
    let level = rms(&r.out);
    r.render(0.4);
    (lit[0], lit[1] != before, level, notes)
}

#[test]
fn pads_from_c_minus_2_play_the_squares_and_gm_keys_still_drum() {
    let mut r = beatbox_rig(&[(0, 1.0)]);
    r.set(p::PAD_NOTES, 0.0);
    r.render(0.05);
    let (lit, moved, level, notes) = tap(&mut r, 0, 0.4);
    assert_eq!((lit, moved), (1, true), "pad 1 (note 0) lights square 1");
    assert!(level > 0.003, "square 1's kick: {level}");
    assert_eq!(notes[0], 0, "the last note is shown");
    assert_eq!(notes[2], -1, "nothing learned");
    // note 36 is no pad now: General MIDI's kick, no square lit
    let (_, moved, level, notes) = tap(&mut r, 36, 0.4);
    assert!(!moved, "a GM key lit a square");
    assert!(level > 0.003, "the GM kick: {level}");
    assert_eq!(notes[0], 36);
}

#[test]
fn learn_takes_the_next_note_as_pad_1() {
    let mut r = beatbox_rig(&[(0, 1.0), (3, 3.0), (15, 2.0)]);
    r.set(p::PAD_NOTES, PAD_NOTES_LEARN as f32);
    r.render(0.05);
    // pad 1 sends 24 (Pad Perform from C0): it is learned and plays square 1 at once
    let (lit, _, level, notes) = tap(&mut r, 24, 0.4);
    assert_eq!(lit, 1);
    assert!(level > 0.003, "the learning tap played nothing: {level}");
    assert_eq!(notes, [24, notes[1], 24], "learned 24 for the plugin to write back");
    // still Learn in the parameters (the plugin has not written it yet): the run from 24 holds
    let (lit, _, _, _) = tap(&mut r, 27, 0.3);
    assert_eq!(lit, 4);
    // the plugin writes 24 into Pad 1 Note: nothing more to report, pad 16 is note 39
    r.set(p::PAD_NOTES, 24.0);
    r.render(0.05);
    let (lit, _, level, notes) = tap(&mut r, 39, 0.4);
    assert_eq!((lit, notes[2]), (16, -1));
    assert!(level > 0.003, "square 16 sounded nothing: {level}");
    // Learn again, and pad 1 sends 37: the classic MPC map, where note 82 is pad 4 (not a hum)
    r.set(p::PAD_NOTES, PAD_NOTES_LEARN as f32);
    r.render(0.05);
    let (lit, _, _, notes) = tap(&mut r, 37, 0.3);
    assert_eq!((lit, notes[2]), (1, PAD_NOTES_CLASSIC as i32));
    let (lit, _, _, notes) = tap(&mut r, 82, 0.3);
    assert_eq!((lit, notes[0]), (4, 82));
}

#[test]
fn learn_waits_for_beatbox_and_shows_every_note() {
    let mut r = Rig::new();
    r.set(p::PAD_NOTES, PAD_NOTES_LEARN as f32);
    r.set(p::MODE, 1.0); // Play
    r.render(0.1);
    cm_note_on(r.h, 64, 100);
    r.render(0.1);
    cm_note_off(r.h, 64);
    let mut notes = [0i32; 3];
    cm_pad_notes(r.h, notes.as_mut_ptr());
    assert_eq!(notes[0], 64, "the last note shows in any mode");
    assert_eq!(notes[2], -1, "Learn listens only in Beatbox");
}

#[test]
fn pads_from_c3_up_play_squares_not_hums() {
    // bank C of a run from C0 (or any run reaching C3): pad 5 is note 60; its square is a rest
    let mut r = beatbox_rig(&[]);
    r.set(p::PAD_NOTES, 56.0);
    r.render(0.05);
    let (lit, moved, level, _) = tap(&mut r, 60, 0.5);
    assert_eq!((lit, moved), (5, true));
    assert!(level < 1e-3, "a pad from C3 up hummed: {level}");
    // a key past the pads still hums
    let (_, moved, level, _) = tap(&mut r, 72, 0.6);
    assert!(!moved);
    assert!(level > 0.003, "C4 did not hum: {level}");
}

// ---------------------------------------------------------------- what comes next (NOW / NEXT)

/// The screen's NOW and NEXT, and cm_now_next's serial.
fn now_next(r: &Rig) -> (String, String, u32) {
    let mut buf = [0u8; 64];
    let serial = cm_now_next(r.h, buf.as_mut_ptr(), 64);
    let text = std::ffi::CStr::from_bytes_until_nul(&buf).unwrap().to_str().expect("UTF-8").to_string();
    let (now, next) = text.split_once('\n').expect("NOW, a line break, NEXT");
    assert!(now.len() <= NOW_NEXT_TEXT && next.len() <= NOW_NEXT_TEXT, "over 31 bytes: {now:?} / {next:?}");
    (now.to_string(), next.to_string(), serial)
}

/// A note in Sing: sung, then let go.
fn sing_note(r: &mut Rig, note: i32) {
    cm_note_on(r.h, note, 100);
    r.render(0.2);
    cm_note_off(r.h, note);
    r.render(0.05);
}

/// A text bank with one slot (target 0 Speak, 1 Sing) typed in.
fn bank(target: u8, slot: u8, text: &str) -> Vec<u8> {
    let mut b = b"CMT1".to_vec();
    b.extend_from_slice(&[target, slot]);
    b.extend_from_slice(&(text.len() as u16).to_le_bytes());
    b.extend_from_slice(text.as_bytes());
    b
}

/// The plugin moves Start Syl by one float step to make the MPC redraw its label (a new Lyrics
/// slot): that keeps the song where it is. Start Syl moved onto another syllable still sets where
/// the song goes on.
#[test]
fn a_start_syl_step_too_small_to_change_the_syllable_keeps_the_song_going() {
    let mut r = Rig::new();
    r.set(p::MODE, 0.0);
    r.wait_for_lyrics();
    // "Hello there, I am a voice made of air.": three syllables in, NEXT is "I"
    for note in [57, 59, 60] {
        sing_note(&mut r, note);
    }
    let before = now_next(&r).1;
    r.set(p::START_SYL, f32::from_bits(1)); // the smallest step up from 0: still the first syllable
    r.render(0.1);
    let after = now_next(&r).1;
    println!("NEXT before {before:?}, after a one-step Start Syl {after:?}");
    assert_eq!(after, before, "a Start Syl step that names the same syllable sent the song back");
    // a real move, to the last syllable: the song goes on from there
    r.set(p::START_SYL, 1.0);
    r.render(0.1);
    let moved = now_next(&r).1;
    println!("NEXT after Start Syl at the end {moved:?}");
    assert_ne!(moved, before, "Start Syl moved to another syllable left the song where it was");
}

#[test]
fn singing_moves_now_and_next_through_the_lyrics() {
    let mut r = Rig::new();
    r.set(p::MODE, 0.0);
    r.wait_for_lyrics();
    // "Hello there, I am a voice made of air."
    let (now, next, mut serial) = now_next(&r);
    println!("before: {now:?} / {next:?}");
    assert_eq!((now.as_str(), next.as_str()), ("", "Hel"));
    let mut sung = vec![];
    for note in [57, 59, 60, 62, 64, 62] {
        let was_next = now_next(&r).1;
        sing_note(&mut r, note);
        let (now, next, s) = now_next(&r);
        println!("{now:?} / {next:?}");
        assert_eq!(now, was_next, "the note sang what NEXT said");
        assert_ne!(s, serial, "the serial moved");
        serial = s;
        sung.push(now);
    }
    assert_eq!(sung, ["Hel", "lo", "there", "I", "am", "a"]);
    // the serial stands still while nothing changes
    r.render(0.2);
    assert_eq!(now_next(&r).2, serial);
    // Start Syl moves NEXT; NOW stays the syllable last sung (a position across the slot's ten
    // syllables: 2/9 is the third)
    r.set(p::START_SYL, 2.0 / 9.0);
    r.render(0.02);
    let (now, next, _) = now_next(&r);
    assert_eq!((now.as_str(), next.as_str()), ("a", "there"));
    // another slot starts over: nothing sung yet, NEXT its first syllable
    r.set(p::LYRICS, 2.0); // "She sells sea shells by the sea shore."
    r.set(p::START_SYL, 0.0);
    r.render(0.02);
    let (now, next, _) = now_next(&r);
    assert_eq!((now.as_str(), next.as_str()), ("", "She"));
    // Play shows nothing
    r.set(p::MODE, 1.0);
    r.render(0.02);
    let (now, next, _) = now_next(&r);
    assert_eq!((now.as_str(), next.as_str()), ("", ""));
}

#[test]
fn a_melisma_reads_as_the_vowel_it_carries_on() {
    let mut r = Rig::with_texts(&bank(1, 0, "Oh - - my love"));
    r.set(p::MODE, 0.0);
    r.wait_for_lyrics();
    let mut shown = vec![now_next(&r).1];
    for note in [60, 62, 64, 65, 67] {
        cm_note_on(r.h, note, 100);
        r.render(0.2);
        shown.push(now_next(&r).0);
        cm_note_off(r.h, note);
    }
    r.render(0.3);
    println!("{shown:?}");
    assert_eq!(shown, ["Oh", "Oh", "Oh~", "Oh~", "my", "love"]);
}

#[test]
fn speak_shows_the_line_said_and_the_next_one() {
    let mut r = Rig::new();
    r.set(p::MODE, 2.0);
    r.set(p::SPEECH, 1.0); // "I am a voice made of air." / "Every sound comes from a simulated airway."
    r.wait_for_lyrics();
    let (a, b) = ("I am a voice made of air.", "Every sound comes from a sim\u{2026}");
    let (now, next, _) = now_next(&r);
    assert_eq!((now.as_str(), next.as_str()), ("", a));
    cm_note_on(r.h, 60, 100);
    r.render(0.1);
    cm_note_off(r.h, 60);
    let (now, next, _) = now_next(&r);
    assert_eq!((now.as_str(), next.as_str()), (a, b), "the long line is cut to 31 bytes with an ellipsis");
    cm_note_on(r.h, 62, 100);
    r.render(0.1);
    cm_note_off(r.h, 62);
    let (now, next, _) = now_next(&r);
    assert_eq!((now.as_str(), next.as_str()), (b, a), "back to the first line");
    // Speak (the button) says the next line too
    r.set(p::SPEAK, 1.0);
    r.render(0.05);
    r.set(p::SPEAK, 0.0);
    r.render(0.05);
    assert_eq!(now_next(&r).0, a);
    // another slot: nothing said there yet
    r.set(p::SPEECH, 2.0); // "One, two, three, four."
    r.render(0.05);
    let (now, next, _) = now_next(&r);
    assert_eq!((now.as_str(), next.as_str()), ("", "One, two, three, four."));
}

#[test]
fn now_and_next_stay_within_31_bytes_at_a_character_boundary() {
    // a typed line of two-byte characters, longer than 31 bytes (each line of a slot is one line)
    let line = "na\u{ef}ve caf\u{e9}, d\u{e9}j\u{e0} vu, na\u{ef}ve caf\u{e9}, d\u{e9}j\u{e0} vu";
    let mut r = Rig::with_texts(&bank(0, 0, &format!("{line}\nGood night.")));
    r.set(p::MODE, 2.0);
    r.wait_for_lyrics();
    let (_, next, _) = now_next(&r);
    println!("{next:?} ({} bytes)", next.len());
    assert!(next.ends_with('\u{2026}') && line.starts_with(next.trim_end_matches('\u{2026}')), "{next:?}");
    // and every lyrics slot's syllables
    let mut s = Rig::new();
    s.set(p::MODE, 0.0);
    s.wait_for_lyrics();
    for slot in 0..8 {
        s.set(p::LYRICS, slot as f32);
        s.render(0.02);
        for _ in 0..12 {
            sing_note(&mut s, 60);
            now_next(&s); // asserts the lengths
        }
    }
}

// ---------------------------------------------------------------- the steps' hum notes and accents

fn midi_hz(n: f64) -> f64 {
    440.0 * 2f64.powf((n - 69.0) / 12.0)
}

/// Beatbox with every square a hum on `note`, the beat running on its own tempo: the pitch it hums.
fn hum_pitch(note: f32) -> f64 {
    let mut r = beatbox_rig(&(0..16).map(|i| (i, 10.0)).collect::<Vec<_>>());
    r.notes = [note; 16];
    r.set(p::PLAY_BEAT, 1.0);
    r.render(1.0);
    r.out.clear();
    r.render(1.0);
    write_wav(&format!("hum_note_{note}.wav"), &r.out);
    pitch_of(&r.out[4410..4410 + 8192])
}

/// Pad `square + 1` hit once (velocity 100): the pitch of its hum.
fn pad_hum_pitch(r: &mut Rig, square: usize) -> f64 {
    cm_note_on(r.h, PAD_NOTE_FIRST as i32 + square as i32, 100);
    r.out.clear();
    r.render(0.2);
    cm_note_off(r.h, PAD_NOTE_FIRST as i32 + square as i32);
    // the hum glides into its note (the voice's Glide): measured from 80 ms in
    let start = r.out.iter().position(|x| x.abs() > 0.01).unwrap_or(0) + (0.08 * FS) as usize;
    pitch_of(&r.out[start..start + 3600])
}

#[test]
fn a_steps_note_sets_the_hums_pitch() {
    let own = hum_pitch(0.0);
    let low = hum_pitch(43.0);
    let high = hum_pitch(52.0);
    println!("hum pitch: own {own:.1} Hz, note 43 {low:.1} Hz, note 52 {high:.1} Hz");
    // the hum's own note is E1 (MIDI 40) as the MPC names it
    assert!((own / midi_hz(40.0) - 1.0).abs() < 0.04, "own note {own}");
    assert!((low / midi_hz(43.0) - 1.0).abs() < 0.04, "note 43 {low}");
    assert!((high / midi_hz(52.0) - 1.0).abs() < 0.04, "note 52 {high}");
    // a pad plays its square's note too
    let mut r = beatbox_rig(&[(0, 10.0)]);
    r.notes[0] = 52.0;
    r.render(0.05);
    let pad = pad_hum_pitch(&mut r, 0);
    println!("pad hum {pad:.1} Hz");
    assert!((pad / midi_hz(52.0) - 1.0).abs() < 0.04, "pad note 52 {pad}");
}

#[test]
fn an_accented_step_is_louder() {
    let level = |accent: f32, square: f32| {
        let mut r = beatbox_rig(&[(0, square)]);
        r.accents[0] = accent;
        r.set(p::MIC, 0.0);
        r.render(0.3);
        let (_, _, level, _) = tap(&mut r, PAD_NOTE_FIRST as i32, 0.4);
        level
    };
    // (Mic FX off: the close mic's compressor evens the hits out)
    for (square, name) in [(1.0, "kick"), (2.0, "hat"), (3.0, "snare"), (8.0, "open hat"), (9.0, "crash"), (10.0, "hum")] {
        let (plain, accented) = (level(0.0, square), level(1.0, square));
        println!("pad {name}: plain {plain:.4}, accented {accented:.4} ({:+.1} dB)", 20.0 * (accented / plain).log10());
        // (CHIMERA's kick is an ejective whose larynx push is already at its cap: no louder)
        if name != "kick" {
            assert!(accented > plain * 1.1, "{name}: accented {accented} plain {plain}");
        }
    }
    // and in the beat: a snare every beat, all accented or none
    let beat = |accent: f32| {
        let mut r = beatbox_rig(&[(0, 3.0), (4, 3.0), (8, 3.0), (12, 3.0)]);
        r.accents = [accent; 16];
        r.set(p::MIC, 0.0);
        r.set(p::PLAY_BEAT, 1.0);
        r.render(0.5);
        r.out.clear();
        r.render(3.0);
        write_wav(&format!("beat_accent_{accent}.wav"), &r.out);
        rms(&r.out)
    };
    let (plain, accented) = (beat(0.0), beat(1.0));
    println!("beat of snares: plain {plain:.4}, accented {accented:.4} ({:+.1} dB)", 20.0 * (accented / plain).log10());
    assert!(accented > plain * 1.1, "the beat's accents: {accented} / {plain}");
}

#[test]
fn picking_hum_bass_fills_the_notes() {
    let (mut notes, mut accents) = ([0.0f32; 16], [0.0f32; 16]);
    // "B m . m:43 | Pf . m:45 . | B m:40 . m | Pf . t kch"
    assert_eq!(cm_beat_preset_notes(6, notes.as_mut_ptr(), accents.as_mut_ptr()), 1);
    assert_eq!(notes, [0.0, 0.0, 0.0, 43.0, 0.0, 0.0, 45.0, 0.0, 0.0, 40.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(accents, [0.0; 16]);
    // Your Beat is no preset: nothing to fill
    assert_eq!(cm_beat_preset_notes(7, notes.as_mut_ptr(), accents.as_mut_ptr()), 0);
    // Hum bass plays its melody: square 4 hums G1 (43), square 7 A1 (45)
    let (mut steps, mut bpm, mut swing) = ([0.0f32; 16], 0.0, 0.0);
    assert_eq!(cm_beat_preset(6, steps.as_mut_ptr(), &mut bpm, &mut swing), 1);
    for (square, want) in [(3usize, 43.0), (6, 45.0)] {
        let mut r = beatbox_rig(&[(square, steps[square])]);
        r.notes = notes;
        r.render(0.05);
        let hz = pad_hum_pitch(&mut r, square);
        println!("square {} hums {hz:.1} Hz", square + 1);
        assert!((hz / midi_hz(want) - 1.0).abs() < 0.04, "square {}: {hz}", square + 1);
    }
    // a preset without notes puts them back to the hum's own note
    assert_eq!(cm_beat_preset_notes(0, notes.as_mut_ptr(), accents.as_mut_ptr()), 1);
    assert_eq!(notes, [0.0; 16]);
}

#[test]
fn learn_all_maps_any_pad_layout_and_custom_plays_it() {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.set(p::FOLLOW, 0.0);
    r.set(p::PAD_NOTES, PAD_NOTES_LEARN_ALL as f32);
    r.render(0.2);
    // pads in a key (C major from C1): not a semitone apart
    let scale = [36, 38, 40, 41, 43, 45, 47, 48, 50, 52, 53, 55, 57, 59, 60, 62];
    let mut out = [0i32; 18];
    let mut lit = [0i32; 2];
    for (i, &n) in scale.iter().enumerate() {
        cm_pad_learn(r.h, out.as_mut_ptr());
        assert_eq!(out[0], i as i32, "next pad to hit");
        cm_note_on(r.h, n, 100);
        r.render(0.02);
        cm_note_off(r.h, n);
        cm_step_lit(r.h, lit.as_mut_ptr());
        assert_eq!(lit[0], i as i32 + 1, "pad {} lit its square", i + 1);
        if i == 3 {
            // the same pad again by mistake: no square is skipped
            cm_note_on(r.h, n, 100);
            r.render(0.02);
            cm_note_off(r.h, n);
            cm_pad_learn(r.h, out.as_mut_ptr());
            assert_eq!(out[0], 4, "a repeated pad must not skip a square");
        }
    }
    cm_pad_learn(r.h, out.as_mut_ptr());
    assert_eq!(out[0], 16, "all 16 learned");
    assert_eq!(&out[2..18], &scale, "the notes learned");
    // what the plugin then does: the table into Custom
    r.set(p::PAD_NOTES, PAD_NOTES_CUSTOM as f32);
    cm_pad_map(r.h, scale.as_ptr());
    r.render(0.05);
    cm_pad_learn(r.h, out.as_mut_ptr());
    assert_eq!(out[0], -1, "not learning any more");
    for (i, &n) in scale.iter().enumerate().rev() {
        cm_note_on(r.h, n, 100);
        r.render(0.02);
        cm_note_off(r.h, n);
        cm_step_lit(r.h, lit.as_mut_ptr());
        assert_eq!(lit[0], i as i32 + 1, "note {n} plays square {}", i + 1);
    }
}

/// Audit 2026-11-27: with Body = Blend, a Female or Child change builds a voice that arrives
/// mid-note; it cut a held Play key and a held Sing note (silent until the next key). The note
/// now carries on in the new voice.
#[test]
fn a_blend_arriving_mid_note_keeps_the_note_sounding() {
    for mode in [1.0f32, 0.0] {
        let mut r = Rig::new();
        r.set(p::MODE, mode);
        r.set(p::BODY, 3.0);
        r.set(p::BODY_FEMALE, 0.5);
        r.wait_for_lyrics();
        assert!(r.wait_for_body(10), "the first blend never arrived");
        cm_note_on(r.h, 60, 100);
        r.render(0.5);
        // a small turn of Female, the key still held: keep rendering until the new voice is in
        r.set(p::BODY_FEMALE, 0.6);
        assert!(r.wait_for_body(10), "the second blend never arrived");
        r.out.clear();
        r.render(0.3);
        let held = rms(&r.out);
        cm_note_off(r.h, 60);
        r.render(0.6);
        r.out.clear();
        r.render(0.3);
        let after = rms(&r.out);
        eprintln!("mode {mode}: held after the blend {held:.4}, after release {after:.4}");
        assert!(held > 0.02, "mode {mode}: the held note went quiet when the blend arrived ({held:.4})");
        assert!(after < held * 0.2, "mode {mode}: the note did not end at its release ({after:.4} vs {held:.4})");
        assert_eq!(cm_failed(r.h), 0);
    }
}

/// Audit 2026-11-27: the plugin asks for a beat preset's steps and notes on the audio thread;
/// they come from tables made in cm_new (parse_beat allocated there before).
#[test]
fn beat_presets_come_from_tables() {
    let r = Rig::new();
    let (mut steps, mut bpm, mut swing) = ([0.0f32; 16], 0.0f32, 0.0f32);
    let (mut notes, mut accents) = ([0.0f32; 16], [0.0f32; 16]);
    for i in 0..7 {
        assert_eq!(cm_beat_preset(i, steps.as_mut_ptr(), &mut bpm, &mut swing), 1);
        assert_eq!(cm_beat_preset_notes(i, notes.as_mut_ptr(), accents.as_mut_ptr()), 1);
        let (s, b, w) = preset_steps(i as usize).unwrap();
        let (n, a) = preset_notes(i as usize).unwrap();
        assert_eq!((steps, bpm, swing, notes, accents), (s, b, w, n, a));
    }
    assert_eq!(cm_beat_preset(99, steps.as_mut_ptr(), &mut bpm, &mut swing), 0);
    drop(r);
}

/// Audit 2026-11-27: cm_free returned while the worker thread still ran code in the library (for
/// seconds just after cm_new, while it plans); a host that unloads the library right after closing
/// crashed. cm_free now waits for it, and it stops between its steps.
#[test]
fn freeing_the_engine_waits_for_its_worker() {
    for wait_ms in [0u64, 5, 50, 300] {
        let dir = CString::new(content_dir()).unwrap();
        let h = cm_new(FS, dir.as_ptr(), std::ptr::null());
        assert!(!h.is_null());
        std::thread::sleep(std::time::Duration::from_millis(wait_ms));
        let t = std::time::Instant::now();
        cm_free(h);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        eprintln!("freed {wait_ms} ms after cm_new: cm_free took {ms:.0} ms");
        assert!(ms < 3000.0, "cm_free waited {ms:.0} ms for the worker");
    }
}

impl Rig {
    fn wait_for_hq(&mut self, secs: usize) -> bool {
        for _ in 0..secs * 40 {
            self.render(0.025);
            if cm_hq_ready(self.h) == 1 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        false
    }
}

/// HQ: the worker builds every voice again at plain 2x and they take over together. A held note
/// keeps sounding across the switch (on and back off), with a preset body and with a Blend, and
/// the HQ voice is a different sound (no 1x tone filters).
#[test]
fn hq_switches_every_voice_and_keeps_the_note_sounding() {
    for body in [0.0f32, 3.0] {
        let mut r = Rig::new();
        r.set(p::MODE, 1.0);
        r.set(p::BODY, body);
        r.set(p::BODY_FEMALE, 0.5);
        if body == 3.0 {
            assert!(r.wait_for_body(10), "the blend never arrived");
        }
        r.wait_for_lyrics();
        assert_eq!(cm_hq_ready(r.h), 1, "HQ off: ready from the start");
        cm_note_on(r.h, 57, 100);
        r.render(0.6);
        r.out.clear();
        r.render(0.3);
        let std_out = r.out.clone();
        cm_set_hq(r.h, 1);
        assert!(r.wait_for_hq(10), "body {body}: the HQ voices never arrived");
        r.out.clear();
        r.render(0.3);
        let hq_out = r.out.clone();
        let (a, b) = (rms(&std_out), rms(&hq_out));
        let diff = rms(&std_out.iter().zip(&hq_out).map(|(x, y)| x - y).collect::<Vec<_>>());
        eprintln!("body {body}: held note standard {a:.4}, HQ {b:.4}, difference {diff:.4}");
        assert!(b > 0.02, "body {body}: the held note went quiet when HQ took over ({b:.4})");
        assert!(diff > 0.001, "body {body}: HQ sounds the same as standard");
        // a body change while HQ: the parked presets are HQ too
        if body == 0.0 {
            r.set(p::BODY, 1.0);
            r.render(0.2);
            assert_eq!(cm_body_ready(r.h), 1);
            r.set(p::BODY, 0.0);
            r.render(0.2);
        }
        cm_set_hq(r.h, 0);
        assert!(r.wait_for_hq(10), "body {body}: the standard voices never came back");
        r.out.clear();
        r.render(0.3);
        assert!(rms(&r.out) > 0.02, "body {body}: the held note went quiet when HQ went off");
        cm_note_off(r.h, 57);
        r.render(0.6);
        r.out.clear();
        r.render(0.3);
        assert!(rms(&r.out) < b * 0.2, "body {body}: the note did not end at its release");
        assert_eq!(cm_failed(r.h), 0);
    }
}

/// Start Syl and Start Line are positions across the slot (0 the first syllable or line, 1 the
/// last), and the knobs' labels show where they land: the number and the text.
#[test]
fn start_knobs_are_positions_with_labels() {
    let t = cm_texts_new();
    let dir = CString::new(content_dir()).unwrap();
    let h = cm_new(FS, dir.as_ptr(), t);
    let mut params = vec![0.0f32; p::COUNT];
    cm_param_defaults(params.as_mut_ptr(), p::COUNT as i32);
    let mut r = Rig { h, params, notes: [0.0; 16], accents: [0.0; 16], out: Vec::new() };
    r.set(p::MODE, 0.0);
    r.wait_for_lyrics();
    let label = |lines: i32, slot: i32, pos: f32| {
        let mut b = [0u8; 64];
        let n = cm_texts_label(t, lines, slot, pos, b.as_mut_ptr(), 64);
        String::from_utf8_lossy(&b[..n as usize]).to_string()
    };
    // "Hello there, I am a voice made of air.": ten syllables
    assert_eq!(label(0, 0, 0.0), "1 Hel");
    assert_eq!(label(0, 0, 2.0 / 9.0), "3 there");
    assert_eq!(label(0, 0, 1.0), "10 air");
    // the lines: the first and the last of speech slot 1, a long one cut with "..."
    let first = label(1, 0, 0.0);
    let last = label(1, 0, 1.0);
    println!("lines: {first:?} .. {last:?}");
    assert!(first.starts_with("1 "), "{first}");
    assert!(last.chars().count() <= 14, "{last}");
    // the knob at the end sings the last syllable next
    r.set(p::START_SYL, 1.0);
    r.render(0.05);
    assert_eq!(now_next(&r).1, "air");
    let (gs, gl) = (cm_texts_label_generation(t, 0), cm_texts_label_generation(t, 1));
    assert!(gs > 0 && gl > 0, "syllables {gs}, lines {gl}");
    // a speech plan that names the same lines (another Speech Rate) does not move either: the
    // plugin would have the host redraw both knobs for nothing
    r.set(p::SPEECH_RATE, 1.5);
    r.render(1.5);
    assert_eq!((cm_texts_label_generation(t, 0), cm_texts_label_generation(t, 1)), (gs, gl));
    cm_free(r.h);
    std::mem::forget(r);
    cm_texts_free(t);
}

/// Audit 2026-11-28: a value that is not a number (a corrupt project) is ignored, so the voice
/// keeps sounding (a NaN Gain or Bright stayed in the smoothed level for good: silence).
#[test]
fn a_nan_parameter_does_not_silence_the_voice() {
    for i in [p::GAIN, p::BRIGHT, p::PRESSED, p::PITCH] {
        let mut r = Rig::new();
        r.set(p::MODE, 1.0);
        r.set(p::BREATHE, 1.0);
        r.render(0.5);
        r.set(i, f32::NAN);
        r.render(0.3);
        r.out.clear();
        r.render(0.3);
        let level = rms(&r.out);
        assert!(r.out.iter().all(|x| x.is_finite()), "parameter {i}: output not finite");
        assert!(level > 0.01, "parameter {i}: NaN silenced the voice ({level:.4})");
    }
}

/// Audit 2026-11-28: Play's Breathe drone (no key) keeps its pitch when the voice is swapped (a
/// body change, HQ), instead of jumping to the new body's own pitch.
#[test]
fn the_breathe_drone_keeps_its_pitch_across_a_voice_swap() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::BREATHE, 1.0);
    r.set(p::PITCH, 220.0);
    r.render(1.0);
    r.out.clear();
    r.render(0.4);
    let before = pitch_of(&r.out);
    r.set(p::BODY, 1.0);
    r.render(0.8);
    r.out.clear();
    r.render(0.4);
    let after = pitch_of(&r.out);
    cm_set_hq(r.h, 1);
    assert!(r.wait_for_hq(10));
    r.render(0.8);
    r.out.clear();
    r.render(0.4);
    let hq = pitch_of(&r.out);
    eprintln!("drone: {before:.0} Hz, after a body change {after:.0} Hz, after HQ {hq:.0} Hz");
    for (what, f) in [("body change", after), ("HQ", hq)] {
        assert!((f / before - 1.0).abs() < 0.03, "{what}: the drone moved from {before:.0} to {f:.0} Hz");
    }
}

/// Audit 2026-11-28: Learn All carries on across a voice swap (a body change sent it back to
/// pad 1).
#[test]
fn learn_all_carries_on_across_a_body_change() {
    let mut r = Rig::new();
    r.set(p::MODE, 3.0);
    r.set(p::FOLLOW, 0.0);
    r.set(p::PAD_NOTES, PAD_NOTES_LEARN_ALL as f32);
    r.render(0.2);
    let mut out = [0i32; 18];
    for n in [36, 38, 40, 41, 43] {
        cm_note_on(r.h, n, 100);
        r.render(0.02);
        cm_note_off(r.h, n);
    }
    cm_pad_learn(r.h, out.as_mut_ptr());
    assert_eq!(out[0], 5);
    r.set(p::BODY, 2.0);
    r.render(0.2);
    cm_pad_learn(r.h, out.as_mut_ptr());
    assert_eq!(out[0], 5, "a body change sent Learn All back");
}

/// The pitch every 10 ms from sample `from` on (1536-sample frames; 0 where unvoiced).
fn pitch_track(x: &[f32], from: usize, seconds: f64) -> Vec<f64> {
    (0..(seconds * 100.0) as usize)
        .map(|k| {
            let a = from + (k as f64 * 0.01 * FS) as usize;
            let frame: Vec<f64> = x[a..a + 1536].iter().map(|&v| v as f64).collect();
            chimera::analysis::pitch::yin_pitch(&frame, FS, Default::default()).f0
        })
        .collect()
}

/// How long (ms) until the pitch has gone 90 % of the way from `lo` up to `hi`.
fn ms_to_reach(t: &[f64], lo: f64, hi: f64) -> usize {
    let goal = lo * (hi / lo).powf(0.9);
    10 * t.iter().position(|&f| f > goal && f < hi * 1.1).unwrap_or(t.len())
}

#[test]
fn glide_slides_sings_overlapping_notes_and_only_those() {
    // ms from A3 to E4 at this Glide: the second key pressed with the first still down, or after it
    let slide = |glide: f32, legato: bool| {
        let mut r = Rig::new();
        r.set(p::VIBRATO, 0.0);
        r.set(p::GLIDE, glide);
        r.wait_for_lyrics();
        cm_note_on(r.h, 57, 100);
        r.render(0.8);
        if !legato {
            cm_note_off(r.h, 57);
        }
        let a = r.out.len();
        cm_note_on(r.h, 64, 100);
        r.render(1.8);
        ms_to_reach(&pitch_track(&r.out, a, 1.6), 220.0, 329.6)
    };
    let (short, long, apart) = (slide(0.03, true), slide(0.4, true), slide(0.4, false));
    println!("Glide 30 ms: {short} ms, 400 ms: {long} ms, 400 ms with a gap: {apart} ms");
    assert!(short <= 140 && long > 700, "{short} {long}");
    assert!(apart <= 200, "a note after a gap takes its pitch at once: {apart} ms");
}

#[test]
fn sing_slides_back_to_a_key_still_down() {
    let mut r = Rig::new();
    r.set(p::VIBRATO, 0.0);
    r.set(p::GLIDE, 0.3);
    r.wait_for_lyrics();
    cm_note_on(r.h, 64, 100);
    r.render(0.5);
    cm_note_on(r.h, 57, 100);
    r.render(2.0);
    let a = r.out.len();
    cm_note_off(r.h, 57);
    r.render(1.8);
    let ms = ms_to_reach(&pitch_track(&r.out, a, 1.6), 220.0, 329.6);
    assert!((400..1200).contains(&ms), "{ms} ms");
}

#[test]
fn vibrato_reaches_the_note_being_sung() {
    let mut r = Rig::new();
    r.set(p::VIBRATO, 0.0);
    r.wait_for_lyrics();
    cm_note_on(r.h, 57, 100);
    r.render(1.5);
    let spread = |r: &mut Rig| {
        let a = r.out.len();
        r.render(1.0);
        let t: Vec<f64> = pitch_track(&r.out, a, 0.8).into_iter().filter(|&f| f > 50.0).collect();
        let (lo, hi) = t.iter().fold((f64::MAX, 0f64), |(l, h), &f| (l.min(f), h.max(f)));
        1200.0 * (hi / lo).log2()
    };
    let straight = spread(&mut r);
    r.set(p::VIBRATO, 100.0);
    r.render(1.0);
    let wavering = spread(&mut r);
    assert!(wavering > straight + 80.0, "{straight:.0} cents, then {wavering:.0}");
}

#[test]
fn the_wheel_follows_bend_range_and_not_glide() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::VIBRATO, 0.0);
    r.set(p::GLIDE, 0.6);
    r.render(0.05);
    cm_note_on(r.h, 45, 100);
    r.render(4.0);
    let at = |r: &mut Rig, range: f32| {
        cm_bend_range(r.h, range);
        r.render(0.5);
        let a = r.out.len();
        r.render(0.4);
        12.0 * (pitch_of(&r.out[a..]) / 110.0).log2()
    };
    // 2 semitones until it is set, at the wheel's own 30 ms however long Glide is
    let a = r.out.len();
    cm_pitch_bend(r.h, 1.0);
    r.render(0.6);
    let ms = ms_to_reach(&pitch_track(&r.out, a, 0.5), 110.0, 123.5);
    assert!(ms <= 120, "{ms} ms");
    for (range, want) in [(2.0, 2.0), (12.0, 12.0), (24.0, 24.0), (0.0, 0.0), (99.0, 24.0), (f32::NAN, 2.0)] {
        let got = at(&mut r, range);
        assert!((got - want).abs() < 0.3, "Bend Range {range}: {got:.2} semitones");
    }
}

/// MPE as the MPC sets it up: the zone, the number of note channels, the bend range, Press and Slide.
#[test]
fn mpe_follows_its_zone_channels_and_bend_range() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::VIBRATO, 0.0);
    r.set(p::MPE, 1.0);
    cm_mpe(r.h, 1, 5, 24.0, 1, 1); // the upper zone: main channel 16, note channels 11 to 15
    r.render(0.05);
    let heard = |r: &mut Rig| {
        r.render(0.8);
        let a = r.out.len();
        r.render(0.4);
        pitch_of(&r.out[a..])
    };
    let bend = |r: &Rig, ch: i32, of: f64| {
        let v = (8192.0 + 8191.0 * of) as i32;
        cm_midi(r.h, 0xE0 | ch, v & 127, v >> 7);
    };
    let semis = |a: f64, b: f64| 12.0 * (b / a).log2();
    cm_midi(r.h, 0x9A, 57, 100); // channel 11, a note channel
    let plain = heard(&mut r);
    bend(&r, 10, 0.5); // half of 24
    let note = heard(&mut r);
    assert!((semis(plain, note) - 12.0).abs() < 0.3, "its channel's bend: {:.2}", semis(plain, note));
    cm_mpe(r.h, 1, 5, 12.0, 1, 1); // another range is heard on the held note
    let narrower = heard(&mut r);
    assert!((semis(plain, narrower) - 6.0).abs() < 0.3, "a 12 semitone range: {:.2}", semis(plain, narrower));
    bend(&r, 10, 0.0);
    bend(&r, 0, 1.0); // channel 1 is outside this zone
    let outside = heard(&mut r);
    assert!(semis(plain, outside).abs() < 0.1, "channel 1 bent it: {:.2}", semis(plain, outside));
    bend(&r, 15, 1.0); // the main channel is the wheel: Bend Range, 2 semitones
    let main = heard(&mut r);
    assert!((semis(plain, main) - 2.0).abs() < 0.1, "the main channel: {:.2}", semis(plain, main));
    bend(&r, 15, 0.0);
    cm_midi(r.h, 0x8A, 57, 0);
    // a note on a channel past the zone's five has no bend of its own
    cm_midi(r.h, 0x99, 57, 100);
    bend(&r, 9, 1.0);
    let past = heard(&mut r);
    assert!(semis(plain, past).abs() < 0.1, "channel 10 bent it: {:.2}", semis(plain, past));
    cm_midi(r.h, 0x89, 57, 0);
}

#[test]
fn mpe_press_and_slide_can_be_switched_off() {
    // a held note with its pressure and slide moved: the same samples as one left alone, or not
    let run = |press: i32, slide: i32, messages: &[(i32, i32, i32)]| {
        let mut r = Rig::new();
        r.set(p::MODE, 1.0);
        r.set(p::MPE, 1.0);
        cm_mpe(r.h, 0, 15, 48.0, press, slide);
        r.render(0.05);
        cm_midi(r.h, 0x91, 57, 100);
        r.render(0.3);
        for &(s, a, b) in messages {
            cm_midi(r.h, s, a, b);
        }
        r.render(0.5);
        r.out.clone()
    };
    let (press, main_press, slide) = ((0xD1, 127, 0), (0xD0, 127, 0), (0xB1, 74, 127));
    let still = run(1, 1, &[]);
    for (name, m) in [("pressure", press), ("the main channel's pressure", main_press), ("slide", slide)] {
        assert!(run(1, 1, &[m]) != still, "{name} does nothing");
    }
    assert!(run(0, 1, &[press, main_press]) == still, "pressure moves the voice with Press off");
    assert!(run(1, 0, &[slide]) == still, "slide moves the voice with Slide off");
}

#[test]
fn an_extreme_bend_leaves_no_silence() {
    let mut r = Rig::new();
    r.set(p::MODE, 1.0);
    r.set(p::MPE, 1.0);
    r.render(0.05);
    cm_midi(r.h, 0x92, 120, 100);
    r.render(0.5);
    cm_midi(r.h, 0xE2, 127, 127);
    r.render(2.0);
    cm_midi(r.h, 0xE2, 0, 64);
    r.render(0.2);
    cm_midi(r.h, 0x92, 57, 100);
    r.render(0.3);
    let a = r.out.len();
    r.render(0.3);
    assert!(rms(&r.out[a..]) > 0.02, "silent after the bend");
}

#[test]
fn a_body_change_keeps_a_held_notes_pitch() {
    for mode in [0.0, 1.0] {
        let mut r = Rig::new();
        r.set(p::MODE, mode);
        r.set(p::VIBRATO, 0.0);
        r.set(p::GLIDE, 0.6);
        r.wait_for_lyrics();
        // two keys, so Sing is sliding at Glide
        cm_note_on(r.h, 64, 100);
        r.render(0.3);
        cm_note_on(r.h, 57, 100);
        r.render(4.0);
        let a = r.out.len();
        r.set(p::BODY, 1.0);
        r.render(1.0);
        // (the voices' change-over itself takes a moment)
        let off: Vec<f64> = pitch_track(&r.out, a, 0.9)[15..].iter().filter(|&&f| f > 0.0).map(|f| (12.0 * (f / 220.0).log2()).abs()).collect();
        let worst = off.iter().fold(0f64, |m, &x| m.max(x));
        assert!(off.len() > 60 && worst < 0.6, "mode {mode}: {worst:.2} semitones off, {} frames", off.len());
    }
}

#[test]
fn a_wheel_moved_in_silence_is_there_when_the_note_starts() {
    for mode in [0.0, 1.0] {
        let mut r = Rig::new();
        r.set(p::MODE, mode);
        r.set(p::VIBRATO, 0.0);
        r.wait_for_lyrics();
        cm_bend_range(r.h, 24.0);
        cm_pitch_bend(r.h, 1.0);
        cm_note_on(r.h, 45, 100);
        r.render(0.6);
        cm_note_off(r.h, 45);
        // long enough for the voice to stop computing
        r.render(4.0);
        cm_pitch_bend(r.h, 0.0);
        r.render(0.5);
        let a = r.out.len();
        cm_note_on(r.h, 57, 100);
        r.render(0.8);
        let t = pitch_track(&r.out, a, 0.5);
        let sharpest = t.iter().filter(|&&f| f > 0.0).fold(0f64, |m, &f| m.max(12.0 * (f / 220.0).log2()));
        assert!(sharpest < 0.6, "mode {mode}: starts {sharpest:.2} semitones sharp");
    }
}

#[test]
fn a_slide_let_go_carries_on_in_the_tail_until_the_notes_are_stopped() {
    // the most semitones above A3 in the first 80 ms of the tail, the last key of a slide to E4 gone
    let tail = |stop: bool| {
        let mut r = Rig::new();
        r.set(p::VIBRATO, 0.0);
        r.set(p::GLIDE, 0.6);
        r.wait_for_lyrics();
        cm_note_on(r.h, 57, 100);
        r.render(0.8);
        cm_note_on(r.h, 64, 100);
        r.render(0.15);
        let a = r.out.len();
        if stop {
            cm_all_notes_off(r.h);
        } else {
            // (the lower key first: the other way round would slide back to it)
            cm_note_off(r.h, 57);
            cm_note_off(r.h, 64);
        }
        r.render(0.4);
        let t = pitch_track(&r.out, a, 0.3);
        t[..8].iter().filter(|&&f| f > 0.0).fold(0f64, |m, &f| m.max(12.0 * (f / 220.0).log2()))
    };
    let (let_go, stopped) = (tail(false), tail(true));
    assert!(let_go > 0.2 && let_go < 2.5, "a key let go: the slide ends at its own Glide: {let_go:.2} semitones");
    assert!(stopped > 4.0, "the notes stopped: Glide is over: {stopped:.2} semitones");
}

/// Hit a pad for a moment: the square it lit.
fn hit(r: &mut Rig, note: i32) -> i32 {
    cm_note_on(r.h, note, 100);
    r.render(0.02);
    cm_note_off(r.h, note);
    let mut lit = [0i32; 2];
    cm_step_lit(r.h, lit.as_mut_ptr());
    lit[0]
}

fn pad_state(r: &Rig) -> [i32; 3] {
    let mut s = [0i32; 3];
    cm_pad_state(r.h, s.as_mut_ptr());
    s
}

#[test]
fn auto_plays_a_new_tracks_pads_as_they_are() {
    // NOTES, C Major, pad bank C: what the MPC gives a new plugin track
    let notes = [72, 74, 76, 77, 79, 81, 83, 84, 86, 88, 89, 91, 93, 95, 96, 98];
    let mut r = beatbox_rig(&[(0, 1.0)]);
    let first = pad_state(&r)[1];
    cm_pad_layout(r.h, PADS_AUTO, first);
    let (lit, _, level, _) = tap(&mut r, 72, 0.4);
    assert_eq!(lit, 1);
    assert!(level > 0.003, "square 1's kick: {level}");
    for (i, &n) in notes.iter().enumerate().rev() {
        assert_eq!(hit(&mut r, n), i as i32 + 1, "note {n}");
    }
    // CHROMATIC instead: its first black key settles it, and the window found goes with the project
    cm_pad_layout(r.h, PADS_AUTO, first);
    for i in 0..16 {
        assert_eq!(hit(&mut r, 48 + i), i + 1);
    }
    let found = pad_state(&r);
    assert_ne!(found[1], first);
    let again = beatbox_rig(&[(0, 1.0)]);
    cm_pad_layout(again.h, PADS_AUTO, found[1]);
    assert_eq!(pad_state(&again)[1], found[1]);
    // what the engine found comes back from the plugin: nothing starts over
    cm_pad_layout(r.h, PADS_AUTO, found[1]);
    assert_eq!(pad_state(&r), found);
}

#[test]
fn learn_4_finds_the_rest_and_learn_all_takes_over_when_it_cannot() {
    let mut r = beatbox_rig(&[(0, 1.0)]);
    let mut map = [0i32; 16];
    let mut out = [0i32; 18];
    // A Natural Minor from 45
    let minor = [45, 47, 48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71];
    cm_pad_layout(r.h, PADS_LEARN_4, 72);
    for i in 0..4 {
        cm_pad_learn(r.h, out.as_mut_ptr());
        assert_eq!(out[0], i, "the next pad to hit");
        assert_eq!(hit(&mut r, minor[i as usize]), i + 1);
    }
    cm_pad_learn(r.h, out.as_mut_ptr());
    assert_eq!(out[0], -1, "learned");
    let s = pad_state(&r);
    assert_eq!((s[0], s[2]), (PADS_FROM_4, 1));
    cm_pad_fit(r.h, map.as_mut_ptr());
    assert_eq!(map, minor);
    // the plugin passes it back, and every pad plays its square
    cm_pad_map(r.h, map.as_ptr());
    cm_pad_layout(r.h, PADS_FROM_4, 72);
    for (i, &n) in minor.iter().enumerate() {
        assert_eq!(hit(&mut r, n), i as i32 + 1);
    }
    assert_eq!(pad_state(&r)[2], 1, "nothing to correct");
    // a Dorian track begins like Natural Minor: pad 6 (its raised sixth) corrects the rest
    assert_eq!(hit(&mut r, 54), 6);
    assert_eq!(pad_state(&r)[2], 2);
    // a hand-made map: no layout, so all 16 are learned in the same go
    let odd = [36, 50, 41, 60, 37, 39, 70, 71, 72, 80, 81, 90, 20, 21, 22, 23];
    cm_pad_layout(r.h, PADS_LEARN_4, 72);
    for (i, &n) in odd.iter().enumerate() {
        assert_eq!(hit(&mut r, n), i as i32 + 1);
    }
    cm_pad_learn(r.h, out.as_mut_ptr());
    assert_eq!(out[0], 16);
    assert_eq!(&out[2..18], &odd);
    assert_eq!(pad_state(&r)[0], PADS_LEARN_4, "the plugin makes it Custom");
}
