//! The engine's own thread: everything that allocates, off the audio thread.
//!
//! It loads the pronunciation dictionary once, turns the lyrics lines into syllables, plans the
//! spoken lines (again when the speech rate or the IPA switch changes), builds a voice for a
//! blended body (when the Blend mix changes), and frees whatever the audio thread hands back.
//! The audio thread only ever `try_lock`s the hub, so it never waits for this thread.
//!
//! The texts come from the text bank (`texts`): filled from Content/lyrics.txt and speech.txt at
//! the start (slots a project has typed into keep theirs), and planned again whenever the typing
//! in a target has paused for TYPING_PAUSE.

use crate::texts::{TARGET_LYRICS, TARGET_SPEECH, Texts};
use crate::{BODIES, DEFAULT_LYRICS, SLOTS, mpc_voice};
use chimera::anatomy::human::BodyMix;
use chimera::control::score::Gesture;
use chimera::control::singer::syllables_from;
use chimera::engine::default_f0;
use chimera::phonetics::english::{EnglishG2P, Phrase};
use chimera::phonetics::ipa::tokenize_ipa;
use chimera::phonetics::planner::{PhraseInput, PlanOptions, plan_phrases};
use chimera::phonetics::sing::LiveSyllable;
use chimera::phonetics::syllables::lyrics_to_syllables;
use chimera::phonetics::{Intonation, Syllable};
use chimera::voice::human_voice::HumanVoice;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the typing in a target must pause before its texts are planned again.
const TYPING_PAUSE: Duration = Duration::from_millis(400);

/// Each slot's lyrics as the Singer holds them.
pub type Lyrics = Vec<Vec<LiveSyllable>>;
/// Each slot's syllables as the screen shows them (NOW / NEXT): one text per syllable of the
/// slot's `Lyrics`, in the same order. A melisma reads as the syllable it carries on, with a "~".
pub type SylTexts = Vec<Vec<String>>;
/// What Speak says, planned for each preset body.
pub struct Speech {
    /// slot -> body -> line -> gestures
    pub lines: Vec<[Vec<Vec<Gesture>>; 3]>,
    /// slot -> body -> line: when each word and each sound of the line is said (s from its
    /// start), for GPU Face's words at the mouth and SPEAK's Sound slot
    pub spans: Vec<[Vec<LineSpans>; 3]>,
    /// slot -> line: each planned line's text (the screen's NOW / NEXT), in the order of `lines`
    pub texts: Vec<Vec<String>>,
    /// the consonant chart: consonant -> vowel around it -> body -> gestures
    pub pads: Vec<[[Vec<Gesture>; 3]; 4]>,
}

/// The consonant chart's sounds (the Consonant parameter's choices after "-"), and the vowels
/// that can go around them (Pad Vowel), as CHIMERA's chart offers them.
pub const CONSONANTS: [&str; 25] = ["p", "b", "t", "d", "k", "g", "ʔ", "m", "n", "ŋ", "r", "ɾ", "f", "v", "θ", "ð", "s", "z", "ʃ", "ʒ", "x", "h", "ɹ", "j", "l"];
pub const PAD_VOWELS: [&str; 4] = ["ɑ", "i", "u", "ə"];

/// What the audio thread asks for. It writes the whole request when something changes.
#[derive(Clone, Copy, PartialEq)]
pub struct Request {
    pub speech_rate: f32,
    pub ipa: bool,
    /// the Blend mix wanted (None: no blended body)
    pub blend: Option<(f32, f32)>,
    /// HQ: the voices at plain 2x (see `mpc_voice`)
    pub hq: bool,
}

/// Something the audio thread no longer needs; this thread frees it.
pub enum Trash {
    Voice(#[allow(dead_code)] Box<HumanVoice>),
    Speech(#[allow(dead_code)] Speech),
    Lyrics(#[allow(dead_code)] Lyrics),
    Syllables(#[allow(dead_code)] Vec<LiveSyllable>),
    Texts(#[allow(dead_code)] SylTexts),
}

#[derive(Default)]
pub struct Outbox {
    /// the lyrics and their syllables' texts, handed over together
    pub lyrics: Option<(Lyrics, SylTexts)>,
    pub speech: Option<Speech>,
    /// a voice built for this Blend mix, and whether it is an HQ one
    pub blend: Option<((f32, f32), bool, Box<HumanVoice>)>,
    /// HQ switched: every voice again at the new quality, handed over together (the three preset
    /// bodies, and the Blend mix asked for, if any)
    pub voices: Option<Voices>,
}

/// The voices of one quality (HQ or not).
pub struct Voices {
    pub hq: bool,
    pub presets: [Option<Box<HumanVoice>>; 3],
    pub blend: Option<((f32, f32), Box<HumanVoice>)>,
}

pub struct Hub {
    pub request: Mutex<Option<Request>>,
    pub out: Mutex<Outbox>,
    pub trash: Mutex<Vec<Trash>>,
    pub quit: AtomicBool,
}

/// Room in the trash, so the audio thread's push never allocates.
pub const TRASH_ROOM: usize = 64;

impl Hub {
    pub fn new() -> Arc<Hub> {
        Arc::new(Hub { request: Mutex::new(None), out: Mutex::new(Outbox::default()), trash: Mutex::new(Vec::with_capacity(TRASH_ROOM)), quit: AtomicBool::new(false) })
    }
}

/// The worker thread, for the engine to join when it is freed (None if it could not start).
pub fn start(hub: Arc<Hub>, fs: f64, content: Option<String>, texts: Texts) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("chimera-worker".into())
        .spawn(move || {
            normal_priority();
            let _ = catch_unwind(AssertUnwindSafe(|| run(&hub, fs, content.as_deref(), &texts)));
        })
        .ok()
}

/// A new thread takes the scheduling class of the thread that started it. The MPC may start the
/// engine from a real-time thread, and the dictionary load would then run at real-time priority
/// and hold up the MPC's own threads, so the worker moves itself to the normal class first.
#[cfg(target_os = "linux")]
fn normal_priority() {
    #[repr(C)]
    struct SchedParam {
        sched_priority: i32,
    }
    unsafe extern "C" {
        fn pthread_self() -> usize; // pthread_t: unsigned long on Linux
        fn pthread_setschedparam(thread: usize, policy: i32, param: *const SchedParam) -> i32;
    }
    const SCHED_OTHER: i32 = 0;
    let param = SchedParam { sched_priority: 0 };
    // SAFETY: plain libc calls on the calling thread with a valid parameter block; a failure
    // leaves the thread as it was
    unsafe {
        pthread_setschedparam(pthread_self(), SCHED_OTHER, &param);
    }
}

#[cfg(not(target_os = "linux"))]
fn normal_priority() {}

fn read_text(content: Option<&str>, name: &str) -> String {
    content.and_then(|c| std::fs::read_to_string(Path::new(c).join(name)).ok()).unwrap_or_default()
}

/// The pronouncing dictionary, or letter-to-sound rules without it. It is unpacked a piece at a
/// time and left unread once `quit` is raised (the engine is being freed and waits for this
/// thread); CHIMERA's own `load_dict` then builds the table in one go.
fn load_g2p(content: Option<&str>, quit: &AtomicBool) -> EnglishG2P {
    let mut g = EnglishG2P::new();
    if let Some(gz) = content.and_then(|c| std::fs::read(Path::new(c).join("cmudict.txt.gz")).ok()) {
        let mut raw = Vec::with_capacity(gz.len() * 4);
        let mut dec = flate2::read::GzDecoder::new(&gz[..]);
        let mut chunk = vec![0u8; 256 * 1024];
        loop {
            if quit.load(Ordering::Relaxed) {
                return g;
            }
            match dec.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&chunk[..n]),
                Err(_) => return g,
            }
        }
        if let Ok(text) = String::from_utf8(raw)
            && !quit.load(Ordering::Relaxed)
        {
            g.load_dict(&text);
        }
    }
    g
}

/// The lyrics slots of `lyrics.txt`: up to SLOTS non-empty lines, blank and `#` lines skipped;
/// an empty slot sings CHIMERA's default line.
pub fn lyric_slots(text: &str) -> Vec<String> {
    let mut slots: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).take(SLOTS).map(String::from).collect();
    while slots.len() < SLOTS {
        slots.push(DEFAULT_LYRICS.to_string());
    }
    slots
}

/// The speech slots of `speech.txt`: blocks of lines separated by a blank line, each line said
/// by one note; `#` lines skipped. A missing slot says CHIMERA's default.
pub fn speech_slots(text: &str) -> Vec<Vec<String>> {
    let mut slots = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for l in text.lines().map(str::trim) {
        if l.starts_with('#') {
            continue;
        }
        if l.is_empty() {
            if !cur.is_empty() {
                slots.push(std::mem::take(&mut cur));
            }
            continue;
        }
        cur.push(l.to_string());
    }
    if !cur.is_empty() {
        slots.push(cur);
    }
    slots.truncate(SLOTS);
    while slots.len() < SLOTS {
        slots.push(vec!["Hello.".to_string(), "Can you hear me?".to_string()]);
    }
    slots
}

/// The same rules as CHIMERA's: `|`, `.`, `?` and `!` separate phrases.
fn ipa_phrases(text: &str) -> Vec<Phrase> {
    text.split(['|', '.', '?', '!']).map(str::trim).filter(|p| !p.is_empty()).map(|p| Phrase { segments: tokenize_ipa(p), intonation: Intonation::Statement, pause: 0.3, words: Vec::new() }).collect()
}

/// When a line's words and sounds are said (s from the line's start).
#[derive(Clone, Default)]
pub struct LineSpans {
    pub words: Vec<(f64, f64, String)>,
    pub sounds: Vec<(f64, f64, String)>,
}

impl LineSpans {
    /// the word said at `t` (with 50 ms of grace after it, as CHIMERA's spokenWordNow) and its index
    pub fn word_at(&self, t: f64) -> Option<(usize, &str)> {
        self.words.iter().position(|w| t >= w.0 && t < w.1 + 0.05).map(|i| (i, self.words[i].2.as_str()))
    }
    pub fn sound_at(&self, t: f64) -> Option<&str> {
        self.sounds.iter().find(|s| t >= s.0 && t < s.1).map(|s| s.2.as_str())
    }
}

/// A line's gestures for a body, as CHIMERA's plugin plans Speak lines.
fn plan_line(phrases: &[Phrase], body: BodyMix, rate: f64, english: bool) -> Vec<Gesture> {
    plan_line_spans(phrases, body, rate, english).0
}

/// A line's gestures and its words' and sounds' times (CHIMERA's words.ts wordSpans: a word runs
/// from its first segment's start to its last's end; without written words it shows as its IPA).
/// `english` turns on CHIMERA's English speech timing (aspiration and stress), as its plugin does
/// for spoken lines.
fn plan_line_spans(phrases: &[Phrase], body: BodyMix, rate: f64, english: bool) -> (Vec<Gesture>, LineSpans) {
    let input: Vec<PhraseInput> = phrases.iter().map(|p| PhraseInput { segments: p.segments.clone(), intonation: Some(p.intonation), pause: Some(p.pause) }).collect();
    let plan = plan_phrases(&input, &PlanOptions { body, t0: 0.0, rate: Some(rate), f0: Some(default_f0(body)), english_speech: english, ..Default::default() });
    let mut spans = LineSpans { words: Vec::new(), sounds: plan.segments.iter().map(|s| (s.t0, s.t1, s.ipa.clone())).collect() };
    let mut j = 0;
    for p in phrases {
        let (mut wi, mut t0, mut ipa) = (0, None, String::new());
        for (i, seg) in p.segments.iter().enumerate() {
            let n = chimera::phonetics::planner::expand(&seg.ipa).map_or(1, |x| x.len());
            let (first, last) = (plan.segments.get(j), plan.segments.get(j + n.max(1) - 1));
            j += n;
            let (Some(first), Some(last)) = (first, last) else { continue };
            let start = *t0.get_or_insert(first.t0);
            ipa.push_str(&seg.ipa);
            if seg.word_end == Some(true) || i == p.segments.len() - 1 {
                let text = p.words.get(wi).cloned().unwrap_or_else(|| ipa.clone());
                spans.words.push((start, last.t1, text));
                wi += 1;
                t0 = None;
                ipa.clear();
            }
        }
    }
    (plan.gestures, spans)
}

/// One consonant between two vowels, in flat intonation, as CHIMERA's chart says it.
fn plan_pad(ipa: &str, body: BodyMix, rate: f64) -> Vec<Gesture> {
    plan_line(&[Phrase { segments: tokenize_ipa(ipa), intonation: Intonation::Flat, pause: 0.25, words: Vec::new() }], body, rate, false)
}

/// The bank's texts of one target, as the planners take them: lyrics one string a slot, speech a
/// list of lines a slot (a slot with no words says CHIMERA's default).
fn bank_texts(texts: &Texts, target: usize) -> (Vec<String>, u64) {
    let b = match texts.lock() {
        Ok(b) => b,
        Err(p) => p.into_inner(),
    };
    let strings = b.slots[target].iter().map(|s| s.as_str().to_string()).collect();
    (strings, b.generation[target])
}

fn speech_lines(slots: &[String]) -> Vec<Vec<String>> {
    slots
        .iter()
        .map(|t| {
            let lines: Vec<String> = t.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
            if lines.is_empty() { vec!["Hello.".to_string()] } else { lines }
        })
        .collect()
}

/// The syllables' texts as the screen shows them, one per syllable `syllables_from` makes: a
/// melisma (and a syllable whose spelling is only "~") reads as the syllable it carries on with a
/// "~" after it ("air~"); no syllables sing "ah".
pub fn shown_texts(syllables: &[Syllable]) -> Vec<String> {
    if syllables.is_empty() {
        return vec!["ah".to_string()];
    }
    let mut carried = String::new();
    syllables
        .iter()
        .map(|s| {
            let t = s.text.trim();
            if s.melisma == Some(true) || t.chars().all(|c| c == '~') {
                format!("{carried}~")
            } else {
                carried = t.to_string();
                carried.clone()
            }
        })
        .collect()
}

fn plan_lyrics(slots: &[String], g2p: &EnglishG2P) -> (Lyrics, SylTexts) {
    slots
        .iter()
        .map(|t| {
            let s = lyrics_to_syllables(if t.trim().is_empty() { DEFAULT_LYRICS } else { t }, g2p);
            (syllables_from(&s), shown_texts(&s))
        })
        .unzip()
}

/// None when `quit` was raised part of the way (the engine is being freed).
fn plan_speech(slots: &[Vec<String>], g2p: &EnglishG2P, rate: f64, ipa: bool, quit: &AtomicBool) -> Option<Speech> {
    let quitting = || quit.load(Ordering::Relaxed);
    let pads = CONSONANTS
        .iter()
        .map(|c| {
            if quitting() {
                return None;
            }
            let per_vowel = |v: &str| {
                let say = format!("ˈ{v}{c}{v}");
                [plan_pad(&say, BODIES[0], rate), plan_pad(&say, BODIES[1], rate), plan_pad(&say, BODIES[2], rate)]
            };
            Some([per_vowel(PAD_VOWELS[0]), per_vowel(PAD_VOWELS[1]), per_vowel(PAD_VOWELS[2]), per_vowel(PAD_VOWELS[3])])
        })
        .collect::<Option<Vec<_>>>()?;
    let (lines, texts): (Vec<_>, Vec<Vec<String>>) = slots
        .iter()
        .map(|lines| {
            if quitting() {
                return None;
            }
            // the lines with something to say, and their texts (kept in step for the screen)
            let (phrases, texts): (Vec<Vec<Phrase>>, Vec<String>) =
                lines.iter().map(|l| (if ipa { ipa_phrases(l) } else { g2p.to_phrases(l) }, l.clone())).filter(|(p, _)| !p.is_empty()).unzip();
            let per_body = |b: usize| phrases.iter().map(|p| plan_line_spans(p, BODIES[b], rate, true)).unzip::<_, _, Vec<_>, Vec<_>>();
            let ((g0, s0), (g1, s1), (g2, s2)) = (per_body(0), per_body(1), per_body(2));
            Some((([g0, g1, g2], [s0, s1, s2]), texts))
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .unzip();
    let (lines, spans): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
    Some(Speech { lines, spans, pads, texts })
}

/// The planned texts into the bank, for the Start Syl and Start Line knobs' labels.
/// (Copied before the lock and the old ones freed after it: the audio thread types into the bank
/// under a try_lock, so this holds it only for the swap.)
fn set_labels(texts: &Texts, syllables: Option<&SylTexts>, lines: Option<&Vec<Vec<String>>>) {
    let (mut s, mut l) = (syllables.cloned(), lines.cloned());
    {
        let mut b = match texts.lock() {
            Ok(b) => b,
            Err(p) => p.into_inner(),
        };
        // a table moves its generation only when it really changed: a speech plan (Speech Rate,
        // IPA) that names the same lines does not have the host redraw the labels
        if let Some(s) = s.as_mut() {
            if b.syllable_labels != *s {
                std::mem::swap(&mut b.syllable_labels, s);
                b.label_generation[0] += 1;
            }
        }
        if let Some(l) = l.as_mut() {
            if b.line_labels != *l {
                std::mem::swap(&mut b.line_labels, l);
                b.label_generation[1] += 1;
            }
        }
    }
    drop((s, l));
}

fn run(hub: &Hub, fs: f64, content: Option<&str>, texts: &Texts) {
    // the text files fill the slots no project has typed into (once per plugin: the bank outlives
    // engines); read before the bank is locked, so typing and a project load do not wait for the
    // drive
    let filled = texts.lock().map(|b| b.filled).unwrap_or(true);
    let files = (!filled).then(|| (lyric_slots(&read_text(content, "lyrics.txt")), speech_slots(&read_text(content, "speech.txt"))));
    if let Some((lyrics, speech)) = files
        && let Ok(mut b) = texts.lock()
        && !b.filled
    {
        for s in 0..SLOTS {
            b.original[TARGET_LYRICS][s].set(&lyrics[s]);
            b.original[TARGET_SPEECH][s].set(&speech[s].join("\n"));
            if !b.edited[TARGET_LYRICS][s] {
                b.slots[TARGET_LYRICS][s] = b.original[TARGET_LYRICS][s];
            }
            if !b.edited[TARGET_SPEECH][s] {
                b.slots[TARGET_SPEECH][s] = b.original[TARGET_SPEECH][s];
            }
        }
        b.filled = true;
    }
    // (the engine may be freed while this starts up: `quit` is looked at between the steps)
    let quitting = || hub.quit.load(Ordering::Relaxed);
    if quitting() {
        return;
    }
    let g2p = load_g2p(content, &hub.quit);
    if quitting() {
        return;
    }
    let (lyric_text, mut lyrics_gen) = bank_texts(texts, TARGET_LYRICS);
    let lyrics = plan_lyrics(&lyric_text, &g2p);
    if quitting() {
        return;
    }
    set_labels(texts, Some(&lyrics.1), None);
    if let Ok(mut o) = hub.out.lock() {
        o.lyrics = Some(lyrics);
    }
    let (speech_text, mut speech_gen) = bank_texts(texts, TARGET_SPEECH);
    let mut speech_text = speech_lines(&speech_text);
    let mut built_speech: Option<(f32, bool)> = None;
    let mut built_blend: Option<(f32, f32)> = None;
    // the engine starts with its voices at 1x (HQ off)
    let mut built_hq = false;
    let mut typed_at: [Option<Instant>; 2] = [None, None];
    while !hub.quit.load(Ordering::Relaxed) {
        // typing: plan a target again once its texts have stopped changing for a moment
        let gens = texts.lock().map(|b| b.generation).unwrap_or([lyrics_gen, speech_gen]);
        let now = Instant::now();
        for t in [TARGET_SPEECH, TARGET_LYRICS] {
            let seen = if t == TARGET_SPEECH { speech_gen } else { lyrics_gen };
            if gens[t] != seen {
                let at = *typed_at[t].get_or_insert(now);
                if now.duration_since(at) < TYPING_PAUSE {
                    continue;
                }
                let (strings, g) = bank_texts(texts, t);
                // still moving: wait for it to rest
                if g != gens[t] {
                    typed_at[t] = Some(now);
                    continue;
                }
                typed_at[t] = None;
                if t == TARGET_SPEECH {
                    speech_gen = g;
                    speech_text = speech_lines(&strings);
                    built_speech = None;
                } else {
                    lyrics_gen = g;
                    let l = plan_lyrics(&strings, &g2p);
                    set_labels(texts, Some(&l.1), None);
                    if let Ok(mut o) = hub.out.lock() {
                        o.lyrics = Some(l);
                    }
                }
            } else {
                typed_at[t] = None;
            }
        }
        let req = hub.request.lock().ok().and_then(|r| *r);
        if let Some(r) = req {
            if built_speech != Some((r.speech_rate, r.ipa)) {
                let Some(s) = plan_speech(&speech_text, &g2p, r.speech_rate as f64, r.ipa, &hub.quit) else { return };
                built_speech = Some((r.speech_rate, r.ipa));
                set_labels(texts, None, Some(&s.texts));
                // an unclaimed older plan is replaced (and freed) here
                if let Ok(mut o) = hub.out.lock() {
                    o.speech = Some(s);
                }
            }
            // HQ switched: all the voices again, at the new quality
            if r.hq != built_hq {
                let mut presets: [Option<Box<HumanVoice>>; 3] = [None, None, None];
                for (b, slot) in presets.iter_mut().enumerate() {
                    if quitting() {
                        return;
                    }
                    *slot = Some(mpc_voice(fs, BODIES[b], r.hq));
                }
                if quitting() {
                    return;
                }
                let blend = r.blend.map(|mix| (mix, mpc_voice(fs, BodyMix::new(mix.0 as f64, mix.1 as f64), r.hq)));
                built_hq = r.hq;
                built_blend = r.blend;
                // an unclaimed older set is replaced, and freed here (outside the lock)
                let old = hub.out.lock().ok().and_then(|mut o| o.voices.replace(Voices { hq: r.hq, presets, blend }));
                drop(old);
            }
            // no Blend wanted: the one built is gone (the audio thread trashes it when a preset
            // takes over), so the same mix asked for again is built again
            if r.blend.is_none() {
                built_blend = None;
            }
            if let Some(mix) = r.blend
                && built_blend != Some(mix)
                && !quitting()
            {
                let v = mpc_voice(fs, BodyMix::new(mix.0 as f64, mix.1 as f64), r.hq);
                built_blend = Some(mix);
                if let Ok(mut o) = hub.out.lock() {
                    o.blend = Some((mix, r.hq, v));
                }
            }
        }
        // free what the audio thread handed back (dropped outside the lock)
        let dropped: Vec<Trash> = hub.trash.lock().map(|mut t| t.drain(..).collect()).unwrap_or_default();
        drop(dropped);
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(test)]
mod worker_bench;
