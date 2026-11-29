//! The words you type on the MPC: a bank of fixed-size texts, one per speech slot and lyrics slot.
//!
//! The plugin makes the bank once (`cm_texts_new`) and keeps it for its whole life, so the typed
//! words survive an engine rebuilt for a new sample rate, and it saves and loads it with the
//! project (`cm_texts_save`, `cm_texts_load`, from the host's thread). The audio thread types into
//! it in place (fixed arrays: no allocation) under a `try_lock`; the engine's own thread reads it
//! and plans a slot again once the typing has paused. A slot starts as the plugin's text file has
//! it; once typed into, it is the project's.

use crate::SLOTS;
use std::sync::{Arc, Mutex};

/// Bytes a slot holds (UTF-8; typed keys are ASCII). The plugin's Cursor parameter has a step
/// for each (kCursorEnd in src/CHIMERAMPC.cpp).
pub const TEXT_CAP: usize = 4096;
pub const TARGET_SPEECH: usize = 0;
pub const TARGET_LYRICS: usize = 1;

/// The Key parameter's steps after "-": the letters, then these, then Del, Line and Clear.
const PUNCT: [u8; 6] = [b' ', b'.', b',', b'?', b'!', b'\''];
pub const KEY_DEL: usize = 33;
pub const KEY_LINE: usize = 34;
pub const KEY_CLEAR: usize = 35;
/// The preview: two rows of up to ROW_CHARS characters (and the cursor), broken at spaces. A row
/// is one parameter's display text, which the SDK framework keeps to 31 bytes.
pub const ROW_CHARS: usize = 29;
const ROW_BYTES: usize = 31;
/// The preview buffer: two rows and the break between them.
pub const PREVIEW_BYTES: usize = 2 * ROW_BYTES + 2;
/// The cursor: a thin bar, about as wide as a space.
const CURSOR: char = '|';

#[derive(Clone, Copy)]
pub struct Slot {
    bytes: [u8; TEXT_CAP],
    len: usize,
}

impl Default for Slot {
    fn default() -> Self {
        Slot { bytes: [0; TEXT_CAP], len: 0 }
    }
}

impl Slot {
    pub fn as_str(&self) -> &str {
        match std::str::from_utf8(&self.bytes[..self.len]) {
            Ok(s) => s,
            Err(e) => std::str::from_utf8(&self.bytes[..e.valid_up_to()]).unwrap_or(""),
        }
    }

    /// The text, cut at a character boundary if it is too long.
    pub fn set(&mut self, s: &str) {
        let mut n = s.len().min(TEXT_CAP);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        self.bytes[..n].copy_from_slice(&s.as_bytes()[..n]);
        self.len = n;
    }

    /// The byte position `from_end` characters before the end (the cursor; clamped to the start).
    fn pos_from_end(&self, from_end: usize) -> usize {
        let mut pos = self.len;
        for _ in 0..from_end {
            if pos == 0 {
                break;
            }
            pos -= 1;
            while pos > 0 && self.bytes[pos] & 0xC0 == 0x80 {
                pos -= 1;
            }
        }
        pos
    }

    /// Put byte `b` (ASCII) in at byte position `pos`.
    fn insert(&mut self, pos: usize, b: u8) {
        if self.len < TEXT_CAP && pos <= self.len {
            self.bytes.copy_within(pos..self.len, pos + 1);
            self.bytes[pos] = b;
            self.len += 1;
        }
    }

    /// Take out the character before byte position `pos` (all of its bytes).
    fn remove_before(&mut self, pos: usize) {
        if pos == 0 || pos > self.len {
            return;
        }
        let mut start = pos - 1;
        while start > 0 && self.bytes[start] & 0xC0 == 0x80 {
            start -= 1;
        }
        self.bytes.copy_within(pos..self.len, start);
        self.len -= pos - start;
    }
}

/// A target's slots (speech, lyrics), on the heap: 16 slots of TEXT_CAP bytes is too much to build
/// on a thread's stack.
pub type SlotTable = Box<[[Slot; SLOTS]; 2]>;

fn slot_table() -> SlotTable {
    let mut rows = Vec::with_capacity(2);
    for _ in 0..2 {
        rows.push(std::array::from_fn::<Slot, SLOTS, _>(|_| Slot::default()));
    }
    match rows.into_boxed_slice().try_into() {
        Ok(t) => t,
        Err(_) => unreachable!("two rows"),
    }
}

pub struct TextBank {
    pub slots: SlotTable,
    /// what the text files say, for a slot a loaded project has not typed into
    pub original: SlotTable,
    /// typed into (so the project keeps it, and the text file no longer fills it)
    pub edited: [[bool; SLOTS]; 2],
    /// moves at every change of a target's texts
    pub generation: [u64; 2],
    /// the planned texts, for the Start Syl and Start Line knobs' labels (the worker writes them
    /// as it plans; the plugin reads them on the host's thread, see `label`): each lyrics slot's
    /// syllables as the screen shows them, and each speech slot's lines that say something
    pub syllable_labels: Vec<Vec<String>>,
    pub line_labels: Vec<Vec<String>>,
    /// moves when those change: [0] the syllables (Start Syl), [1] the lines (Start Line), each
    /// only when its table really changed
    pub label_generation: [u64; 2],
    /// the text files have been read in
    pub filled: bool,
}

pub type Texts = Arc<Mutex<TextBank>>;

/// Where a Start Syl or Start Line position (0..1 across the slot) lands among `n` syllables or
/// lines: the first at 0, the last at 1.
pub fn position_index(position: f32, n: usize) -> usize {
    if n <= 1 {
        return 0;
    }
    let x = if position.is_finite() { position.clamp(0.0, 1.0) as f64 } else { 0.0 };
    ((x * (n - 1) as f64).round() as usize).min(n - 1)
}

/// The most characters of a syllable's or line's text a knob's label shows (then "…").
const LABEL_CHARS: usize = 9;
/// The most bytes of a knob's whole label: the framework's display text holds 31 (mpc_plugin.h kStr).
const LABEL_BYTES: usize = 31;

/// Where the preview's row starting at byte `s` ends: after its last space when more than
/// ROW_CHARS characters are left (or after ROW_CHARS characters when it has none), else at the end.
fn row_end(text: &str, s: usize) -> usize {
    let mut last_space = None;
    for (count, (i, ch)) in text[s..].char_indices().enumerate() {
        if count == ROW_CHARS {
            return last_space.unwrap_or(s + i);
        }
        if ch == ' ' {
            last_space = Some(s + i + 1);
        }
    }
    text.len()
}

pub fn new_bank() -> Texts {
    Arc::new(Mutex::new(TextBank { slots: slot_table(), original: slot_table(), edited: [[false; SLOTS]; 2], generation: [0; 2], syllable_labels: Vec::new(), line_labels: Vec::new(), label_generation: [0; 2], filled: false }))
}

impl TextBank {
    /// Type key `k` (the Key parameter's step) into a slot at the cursor, `from_end` characters
    /// before the end (0: at the end). Typing and Del keep the cursor where it is counted from the
    /// end. Allocation-free.
    pub fn key(&mut self, target: usize, slot: usize, k: usize, from_end: usize) {
        let (t, s) = (target.min(1), slot.min(SLOTS - 1));
        let lines = target == TARGET_SPEECH;
        let sl = &mut self.slots[t][s];
        let pos = sl.pos_from_end(from_end);
        match k {
            1..=26 => sl.insert(pos, b'a' + (k - 1) as u8),
            27..=32 => sl.insert(pos, PUNCT[k - 27]),
            KEY_DEL => sl.remove_before(pos),
            // a new line: in Speech, what the next note says; in lyrics, a space
            KEY_LINE => sl.insert(pos, if lines { b'\n' } else { b' ' }),
            KEY_CLEAR => sl.len = 0,
            _ => return,
        }
        self.edited[t][s] = true;
        self.generation[t] += 1;
    }

    /// The slot around its cursor (`from_end` characters before the end) as two rows into `out`:
    /// the text wrapped at spaces into rows of up to ROW_CHARS characters (a line break shown as
    /// "/"), the row with the cursor and the one before it, a "\n" between them, and the cursor
    /// as a thin bar. Returns the length. Allocation-free, and it walks the text in place (a slot
    /// can be TEXT_CAP long, so no copy of it on the audio thread's stack).
    pub fn preview(&self, target: usize, slot: usize, from_end: usize, out: &mut [u8; PREVIEW_BYTES]) -> usize {
        let sl = &self.slots[target.min(1)][slot.min(SLOTS - 1)];
        let text = sl.as_str();
        let n = text.len();
        let at = sl.pos_from_end(from_end).min(n);
        // the rows (byte ranges), each starting where the last ended: the cursor's row (at the very
        // end: the last row) and the one before it, or the one after it when it is the first
        let mut before: Option<(usize, usize)> = None;
        let mut s = 0;
        let row = loop {
            let e = row_end(text, s);
            if e >= n || at < e {
                break (s, e);
            }
            before = Some((s, e));
            s = e;
        };
        let (first, second) = match before {
            Some(b) => (b, Some(row)),
            None if row.1 < n => (row, Some((row.1, row_end(text, row.1)))),
            None => (row, None),
        };
        // one character into the row (dropped if the row or the buffer is full)
        fn put(ch: char, out: &mut [u8; PREVIEW_BYTES], len: &mut usize, row_len: &mut usize) {
            let mut b = [0u8; 4];
            let e = ch.encode_utf8(&mut b);
            if *row_len + e.len() <= ROW_BYTES && *len + e.len() < out.len() {
                out[*len..*len + e.len()].copy_from_slice(e.as_bytes());
                *len += e.len();
                *row_len += e.len();
            }
        }
        let mut len = 0;
        let mut row_len = 0;
        for (k, r) in [Some(first), second].into_iter().flatten().enumerate() {
            if k > 0 {
                out[len] = b'\n';
                len += 1;
                row_len = 0;
            }
            for (i, ch) in text[r.0..r.1].char_indices() {
                if r.0 + i == at {
                    put(CURSOR, out, &mut len, &mut row_len);
                }
                put(if ch == '\n' { '/' } else { ch }, out, &mut len, &mut row_len);
            }
            if at == n && r.1 >= n {
                put(CURSOR, out, &mut len, &mut row_len);
            }
        }
        len
    }

    /// The Start Syl (`lines` false) or Start Line knob's label at `position` in `slot`: the
    /// syllable's or line's number (from 1) and its text, cut to LABEL_CHARS characters ("37 lo",
    /// "4 Every so…"); the number alone until the slot is planned.
    pub fn label(&self, lines: bool, slot: usize, position: f32) -> String {
        let table = if lines { &self.line_labels } else { &self.syllable_labels };
        let Some(texts) = table.get(slot.min(SLOTS - 1)) else { return "1".to_string() };
        let i = position_index(position, texts.len());
        let Some(text) = texts.get(i) else { return "1".to_string() };
        // at most LABEL_CHARS characters, and the whole label within the framework's 31 bytes of
        // display text (it cuts there, which would split a character such as a kana or the "…")
        let total = text.chars().count();
        let mut take = total.min(LABEL_CHARS);
        loop {
            let shown: String = text.chars().take(take).collect();
            let label = if take < total { format!("{} {}…", i + 1, shown.trim_end()) } else { format!("{} {}", i + 1, shown.trim_end()) };
            if label.len() <= LABEL_BYTES || take == 0 {
                return label;
            }
            take -= 1;
        }
    }

    /// The typed slots, for the project: "CMT1", then per slot target, slot, length (u16 LE), text.
    pub fn save(&self) -> Vec<u8> {
        let mut out = b"CMT1".to_vec();
        for t in 0..2 {
            for s in 0..SLOTS {
                if self.edited[t][s] {
                    let b = self.slots[t][s].as_str().as_bytes();
                    out.push(t as u8);
                    out.push(s as u8);
                    out.extend_from_slice(&(b.len() as u16).to_le_bytes());
                    out.extend_from_slice(b);
                }
            }
        }
        out
    }

    /// A project's typed slots (as `save` wrote them); the slots it did not type into go back to
    /// the text files' words. Returns false if the data is not ours.
    pub fn load(&mut self, data: &[u8]) -> bool {
        if data.len() < 4 || &data[..4] != b"CMT1" {
            return false;
        }
        for t in 0..2 {
            for s in 0..SLOTS {
                if self.edited[t][s] {
                    self.slots[t][s] = self.original[t][s];
                    self.edited[t][s] = false;
                    self.generation[t] += 1;
                }
            }
        }
        let mut i = 4;
        while i + 4 <= data.len() {
            let (t, s) = (data[i] as usize, data[i + 1] as usize);
            let n = u16::from_le_bytes([data[i + 2], data[i + 3]]) as usize;
            i += 4;
            if i + n > data.len() || t > 1 || s >= SLOTS {
                break;
            }
            let text = String::from_utf8_lossy(&data[i..i + n]);
            self.slots[t][s].set(&text);
            self.edited[t][s] = true;
            self.generation[t] += 1;
            i += n;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A knob's label stays within the framework's 31 bytes of display text, cut on a character
    /// (review 2026-11-29: a kana line made 32 bytes, and the framework split the "…").
    #[test]
    fn a_label_fits_the_framework_display_text() {
        let t = new_bank();
        let mut b = t.lock().unwrap();
        b.line_labels = vec![vec!["あいうえおかきくけこさしすせそ".to_string()]];
        let kana = b.label(true, 0, 0.0);
        assert!(kana.len() <= LABEL_BYTES && kana.ends_with('…'), "{kana:?} ({} bytes)", kana.len());
        b.syllable_labels = vec![vec!["Hel".to_string(), "lo".to_string()]];
        assert_eq!(b.label(false, 0, 0.0), "1 Hel");
        b.line_labels = vec![vec!["Can you hear me?".to_string()]];
        assert_eq!(b.label(true, 0, 0.0), "1 Can you h…");
    }
}
