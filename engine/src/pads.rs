//! Which BEATBOX square a note is for: the MPC tells a plugin a pad's note, never which pad it was,
//! nor the pad bank or the Pad Perform layout, so this works them out from the notes.
//!
//! Auto holds one window: a layout and the note of its pad 1. A note the window has plays its
//! square; one it does not have moves to the window that fits it best, by the last few notes and by
//! how likely the MPC is to be set that way. A new plugin track starts in NOTES, C Major, on pad
//! bank C (pad 1 sends 72), and CHROMATIC there starts at 48, so those two come first.
//!
//! The white keys of a chromatic window are the pads of a NOTES one, so until a black key is heard a
//! chromatic window is a guess: three pads in a row of the NOTES window there correct it.
//!
//! Learn 4 takes pads 1 to 4 and finds the MPC scale (or the chromatic or classic layout) they begin.

use crate::{CLASSIC_PADS, STEPS};

/// A window's number: its layout times 128, plus the note of its pad 1 (saved in projects as the
/// plugin's Auto Layout parameter, so the numbers stay as they are).
const NOTES: u16 = 0; // NOTES in C Major
const CHROMATIC: u16 = 1;
const CLASSIC: u16 = 2;
const CHROMATIC_GUESS: u16 = 3; // chromatic, with no black key heard yet
/// The highest window number, and the one a new track starts in (NOTES, C Major, pad bank C).
pub const AUTO_MAX: u16 = CHROMATIC_GUESS * 128 + 127;
pub const AUTO_FIRST: u16 = NOTES * 128 + 72;

/// The MPC's scales (MPC OS 3.10), the likelier first: where pads 1 to 4 begin several, the first
/// one is taken until another note rules it out.
const SCALES: [&[u8]; 18] = [
    &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], // chromatic
    &[0, 2, 4, 5, 7, 9, 11],                 // major
    &[0, 2, 3, 5, 7, 8, 10],                 // natural minor
    &[0, 2, 3, 5, 7, 8, 11],                 // harmonic minor
    &[0, 2, 4, 7, 9],                        // pentatonic major
    &[0, 3, 5, 7, 10],                       // pentatonic minor
    &[0, 3, 5, 6, 7, 10],                    // blues
    &[0, 2, 3, 5, 7, 9, 10],                 // dorian
    &[0, 2, 4, 5, 7, 9, 10],                 // mixolydian
    &[0, 1, 3, 5, 7, 8, 10],                 // phrygian
    &[0, 2, 4, 6, 7, 9, 11],                 // lydian
    &[0, 1, 3, 5, 6, 8, 10],                 // locrian
    &[0, 1, 4, 5, 7, 8, 11],                 // flamenco
    &[0, 2, 3, 6, 7, 8, 10],                 // gypsy
    &[0, 2, 3, 6, 7, 8, 11],                 // Hungarian gypsy
    &[0, 1, 4, 5, 6, 8, 11],                 // Persian
    &[0, 2, 4, 5, 7, 8, 9, 11],              // major bebop
    &[0, 2, 4, 6, 8, 10],                    // whole tone
];
const MAJOR: usize = 1;

/// Pad `i`'s note (0..16) in `scale` from its step `turn`, with pad 1 at `first`.
fn scale_note(scale: &[u8], turn: usize, first: u8, i: usize) -> i32 {
    let at = |k: usize| (k / scale.len()) as i32 * 12 + scale[k % scale.len()] as i32;
    first as i32 + at(turn + i) - at(turn)
}

/// The square `note` plays in window `id`, if it has it.
pub fn auto_square(id: u16, note: u8) -> Option<usize> {
    let first = (id % 128) as u8;
    match id / 128 {
        NOTES => (0..STEPS).find(|&i| scale_note(SCALES[MAJOR], 0, first, i) == note as i32),
        CHROMATIC | CHROMATIC_GUESS => note.checked_sub(first).map(usize::from).filter(|&i| i < STEPS),
        CLASSIC => CLASSIC_PADS.iter().position(|&n| n == note),
        _ => None,
    }
}

/// The windows Auto knows, each with how likely it is: the MPC's layouts on its pad banks.
fn windows() -> impl Iterator<Item = (u16, f32)> {
    const LIKELY: [(u16, f32); 9] = [
        (AUTO_FIRST, 2.5),               // NOTES, pad bank C: a new track
        (CHROMATIC * 128 + 48, 2.5),     // CHROMATIC, bank C
        (CHROMATIC * 128 + 36, 2.0),     // CHROMATIC, bank B; the Chromatic C1 note map on bank A
        (NOTES * 128 + 48, 1.0),         // NOTES, bank B
        (CHROMATIC * 128 + 24, 1.0),     // CHROMATIC, bank A
        (NOTES * 128 + 24, 0.8),         // NOTES, bank A
        (CHROMATIC * 128 + 60, 0.7),     // CHROMATIC, bank D
        (NOTES * 128 + 96, 0.7),         // NOTES, bank D
        (CLASSIC * 128, 0.5),            // the Classic MPC note map
    ];
    // another octave or bank of NOTES and CHROMATIC, then the two chromatic note maps' other banks
    let octaves = (0..10u16).flat_map(|o| [(NOTES * 128 + 12 * o, 0.4), (CHROMATIC * 128 + 12 * o, 0.3)]);
    let banks = (0..8u16).flat_map(|b| [(CHROMATIC * 128 + 16 * b, 0.2), (CHROMATIC * 128 + (36 + 16 * b).min(112), 0.2)]);
    LIKELY.into_iter().chain(octaves).chain(banks)
}

/// One of the last notes speaks this much for a window that has it.
const EVIDENCE: f32 = 1.5;
/// How many different notes back Auto looks.
const RECENT: usize = 4;

/// Auto's window and the last different notes it heard (the newest first).
pub struct Auto {
    id: u16,
    recent: [u8; RECENT],
    heard: usize,
}

impl Auto {
    pub const fn new() -> Self {
        Auto { id: AUTO_FIRST, recent: [0; RECENT], heard: 0 }
    }

    pub fn id(&self) -> u16 {
        self.id
    }

    /// A window from a project (one out of range is the first), with no notes heard yet.
    pub fn set(&mut self, id: u16) {
        *self = Auto { id: if id <= AUTO_MAX { id } else { AUTO_FIRST }, ..Auto::new() };
    }

    /// The square `note` plays, after moving to another window if this one does not have it.
    pub fn square(&mut self, note: u8) -> Option<usize> {
        if auto_square(self.id, note).is_none() {
            let mut best = f32::MIN;
            for (id, likely) in windows().filter(|w| auto_square(w.0, note).is_some()) {
                let fits = self.recent[..self.heard].iter().filter(|&&n| auto_square(id, n).is_some()).count();
                let score = likely + EVIDENCE * fits as f32;
                if score > best {
                    best = score;
                    self.id = id;
                }
            }
            if self.id / 128 == CHROMATIC {
                self.id += (CHROMATIC_GUESS - CHROMATIC) * 128;
            }
        }
        let same = self.recent[..self.heard].iter().position(|&n| n == note);
        let end = same.unwrap_or_else(|| {
            self.heard = (self.heard + 1).min(RECENT);
            self.heard - 1
        });
        self.recent.copy_within(0..end, 1);
        self.recent[0] = note;
        self.settle();
        auto_square(self.id, note)
    }

    /// A chromatic window is sure once a black key was heard, and a NOTES one after all when the
    /// last three notes are neighboring pads there, up or down.
    fn settle(&mut self) {
        let (layout, first) = (self.id / 128, self.id % 128);
        if layout != CHROMATIC && layout != CHROMATIC_GUESS {
            return;
        }
        if self.recent[..self.heard].iter().any(|n| !SCALES[MAJOR].contains(&(n % 12))) {
            self.id = CHROMATIC * 128 + first;
        } else if layout == CHROMATIC_GUESS && self.heard >= 3 {
            let pad = |k: usize| auto_square(NOTES * 128 + first, self.recent[k]).map(|i| i as i32);
            if let (Some(a), Some(b), Some(c)) = (pad(0), pad(1), pad(2))
                && (a - b).abs() == 1
                && a - b == b - c
            {
                self.id = NOTES * 128 + first;
            }
        }
    }
}

/// All 16 pads' notes from pads 1 to 4: the first MPC layout that begins with them and, when a
/// later `note` is given, has it on one of its other pads. None: no layout of the MPC's does.
pub fn fit(four: &[u8], note: Option<u8>) -> Option<[u8; STEPS]> {
    let has = |map: &[u8; STEPS]| map[..4] == four[..4] && note.is_none_or(|n| map.contains(&n));
    if has(&CLASSIC_PADS) {
        return Some(CLASSIC_PADS);
    }
    // each scale from its root (how the MPC starts a pad bank), then from its other steps
    let turns = (0..12).flat_map(|turn| SCALES.iter().filter(move |s| turn < s.len()).map(move |s| (*s, turn)));
    turns
        .map(|(s, turn)| core::array::from_fn(|i| scale_note(s, turn, four[0], i).clamp(0, 127) as u8))
        .find(|map| has(map))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pads(scale: usize, first: u8) -> [u8; 16] {
        core::array::from_fn(|i| scale_note(SCALES[scale], 0, first, i) as u8)
    }

    /// Every pad of `map` in turn, from a fresh start: how many play their own square.
    fn right(map: [u8; 16], order: impl Iterator<Item = usize>) -> usize {
        let mut a = Auto::new();
        order.filter(|&i| a.square(map[i]) == Some(i)).count()
    }

    #[test]
    fn a_new_track_is_right_from_the_first_pad() {
        // as the MPC's Pad Perform screen lists them on a new plugin track (bank C, C4 to D6)
        let notes = [72, 74, 76, 77, 79, 81, 83, 84, 86, 88, 89, 91, 93, 95, 96, 98];
        assert_eq!(pads(MAJOR, 72), notes);
        for i in 0..16 {
            assert_eq!(Auto::new().square(notes[i]), Some(i), "pad {} first", i + 1);
        }
        assert_eq!(right(notes, 0..16), 16);
        assert_eq!(right(notes, (0..16).rev()), 16);
        // CHROMATIC on the same bank (C2 to D#3)
        for i in 0..16 {
            assert_eq!(Auto::new().square(48 + i as u8), Some(i), "chromatic pad {} first", i + 1);
        }
    }

    #[test]
    fn every_bank_settles() {
        // after its 16 pads were heard once, each pad plays its own square, in any order
        for map in [pads(MAJOR, 24), pads(MAJOR, 48), pads(MAJOR, 72), pads(MAJOR, 96), pads(0, 24), pads(0, 36), pads(0, 48), pads(0, 60), pads(0, 52), CLASSIC_PADS] {
            let mut a = Auto::new();
            for i in 0..16 {
                a.square(map[i]);
            }
            for i in [5, 0, 15, 3, 8, 12, 1, 14, 2, 7, 4, 13, 6, 9, 11, 10] {
                assert_eq!(a.square(map[i]), Some(i), "{map:?} pad {}", i + 1);
            }
        }
    }

    #[test]
    fn pads_hit_from_1_up_soon_go_right() {
        for map in [pads(MAJOR, 24), pads(MAJOR, 48), pads(MAJOR, 72), pads(MAJOR, 96), pads(0, 24), pads(0, 36), pads(0, 48)] {
            let n = right(map, 0..16);
            assert!(n >= 14, "{map:?}: {n} of 16 right");
        }
        // CHROMATIC's bank D begins with bank C's last four notes: those are taken for pads 13 to 16
        assert_eq!(right(pads(0, 60), 0..16), 12);
    }

    #[test]
    fn a_black_key_means_chromatic() {
        let mut a = Auto::new();
        assert_eq!(a.square(48), Some(0));
        assert_eq!(a.square(49), Some(1));
        assert_eq!(a.id(), CHROMATIC * 128 + 48);
    }

    #[test]
    fn the_window_stays_with_the_project() {
        let mut a = Auto::new();
        a.square(40);
        a.square(42);
        assert_eq!(a.id(), CHROMATIC * 128 + 36);
        let mut b = Auto::new();
        b.set(a.id());
        assert_eq!(b.square(48), Some(12));
        // sure of it: a beat on pads 1, 3 and 5 is not taken for three pads in a row
        for (n, i) in [(36, 0), (38, 2), (40, 4), (38, 2), (36, 0)] {
            assert_eq!(b.square(n), Some(i));
        }
        b.set(60000);
        assert_eq!(b.id(), AUTO_FIRST);
    }

    #[test]
    fn a_wrong_turn_costs_one_hit() {
        // CHROMATIC's pads 1, 3, 5 and 7 first: the third looks like NOTES, the black key settles it
        let mut a = Auto::new();
        assert_eq!([48, 50, 52, 54, 50, 52].map(|n| a.square(n)), [0, 2, 2, 6, 2, 4].map(Some));
        // NOTES one pad bank down: the second pad is taken for CHROMATIC's third, then it is right
        let mut a = Auto::new();
        assert_eq!([48, 50, 52, 53, 48, 50].map(|n| a.square(n)), [0, 2, 2, 3, 0, 1].map(Some));
    }

    #[test]
    fn every_note_has_a_square() {
        for n in 0..128u8 {
            assert!(Auto::new().square(n).is_some(), "note {n}");
        }
    }

    #[test]
    fn four_pads_name_every_layout() {
        for (k, s) in SCALES.iter().enumerate() {
            for first in [24u8, 43, 72] {
                let map = pads(k, first);
                let mut now = fit(&map[..4], None).unwrap();
                // a scale that begins like a likelier one: its first odd note corrects the rest
                for &n in &map {
                    if !now.contains(&n) {
                        now = fit(&map[..4], Some(n)).unwrap();
                    }
                }
                assert!(map.iter().all(|n| now.contains(n)), "{s:?} from {first}: {now:?}");
            }
        }
        assert_eq!(fit(&[72, 74, 76, 77], None), Some(pads(MAJOR, 72)));
        assert_eq!(fit(&[36, 37, 38, 39], None), Some(pads(0, 36)));
        assert_eq!(fit(&[37, 36, 42, 82], None), Some(CLASSIC_PADS));
        // a hand-made map: no layout, so the learning goes on to all 16
        assert_eq!(fit(&[36, 50, 41, 60], None), None);
    }
}
