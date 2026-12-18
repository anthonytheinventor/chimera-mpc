// chimera_mpc.h - the C interface of CHIMERA MPC's voice engine (engine/, Rust).
//
// The engine is CHIMERA by Jameson Hodge (MIT), with the settings that fit a 32-bit MPC.
// cm_new and cm_free allocate and free: call them outside the audio callback. Everything else is
// for the audio thread and allocates nothing. Every function catches a panic inside the engine;
// after one, the engine renders silence and cm_failed returns 1.

#ifndef CHIMERA_MPC_H
#define CHIMERA_MPC_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct ChimeraMpc ChimeraMpc;

// content_dir: the plugin's Content folder (lyrics.txt, speech.txt, cmudict.txt.gz), or null;
// texts: the plugin's text bank (cm_texts_new), or null. Starts the engine's own thread.
ChimeraMpc* cm_new(double sample_rate, const char* content_dir, const void* texts);

// The text bank for the words typed on the MPC: one per plugin, given to every engine it makes;
// freed after the last engine. Save and load are for the host's thread (they may wait).
const void* cm_texts_new(void);
void cm_texts_free(const void* texts);
int cm_texts_save(const void* texts, uint8_t* out, int cap);
int cm_texts_load(const void* texts, const uint8_t* data, int len);
// The Start Syl (lines 0) or Start Line (1) knob's label at position (0..1) in slot: "37 lo",
// NUL-terminated into out; returns its length (the host's thread: it locks the bank).
int cm_texts_label(const void* texts, int lines, int slot, float position, uint8_t* out, int cap);
// Moves when those labels change (a slot planned again).
uint32_t cm_texts_label_generation(const void* texts, int lines);   /* 0 Start Syl's syllables, 1 Start Line's lines */
// The typed slot's end ("_" for the cursor) into out (NUL-terminated); returns a serial that
// moves whenever it changes. The audio thread.
uint32_t cm_text_preview(ChimeraMpc* engine, uint8_t* out, int cap);
void cm_free(ChimeraMpc* engine);

// The engine's parameter defaults in parameter order (n values at most); returns its count.
int cm_param_defaults(float* out, int n);
// Every parameter at once, plain values in parameter order; applied at the next render.
void cm_set_params(ChimeraMpc* engine, const float* values, int n);

// The vowel pad's posture at (front, open), 0..1 each, for the body playing: 9 values (tongue
// fwd, tongue up, jaw, lips open, protrude, lip width, tongue root, larynx, tip curl).
void cm_vowel_posture(ChimeraMpc* engine, float front, float open, float* out9);

// Beat preset `index` (0..6) as the 16 step parameter values, its tempo and swing; 0 if none.
int cm_beat_preset(int index, float* steps16, float* bpm, float* swing);
// Beat preset `index` (0..6)'s hum notes (16 values: a MIDI note, or 0 for the hum's own note) and
// accents (16 values, 0 or 1); 0 if none.
int cm_beat_preset_notes(int index, float* notes16, float* accents16);
// The steps' hum notes (16 MIDI notes, 0 = the hum's own note) and accents (16 values, 0 or 1), as
// the sequencer and the pads play the squares. Once a block, on the audio thread (applied when
// they change).
void cm_step_notes(ChimeraMpc* engine, const float* notes16, const float* accents16);
// The screen's NOW and NEXT as "NOW\nNEXT" into out (UTF-8, NUL-terminated; each part at most 31
// bytes): Sing's syllable last sung and the one the next note sings, Speak's line last said and the
// one the next note says, empty in the other modes. Returns a serial that moves whenever either
// changes. Once a block, on the audio thread.
uint32_t cm_now_next(ChimeraMpc* engine, uint8_t* out, int cap);
// The host's transport for the block about to render (frames in `samples`).
void cm_transport(ChimeraMpc* engine, int playing, int bpm_valid, double bpm, int beats_valid, double beats, int samples);

// A raw MIDI message: status (with its channel) and two data bytes.
void cm_midi(ChimeraMpc* engine, int status, int d1, int d2);
// After a state load: the momentary controls' values (Speak, Consonant, Pad, Key) as they now
// stand do not act; only a later change does.
void cm_settle(ChimeraMpc* engine);
void cm_note_on(ChimeraMpc* engine, int note, int velocity);
void cm_note_off(ChimeraMpc* engine, int note);
void cm_all_notes_off(ChimeraMpc* engine);
// -1..1, the wheel's +-2 semitones
void cm_pitch_bend(ChimeraMpc* engine, float bend);

// n mono samples into out.
void cm_render(ChimeraMpc* engine, float* out, int n);
// 1 once the lyrics and spoken lines are ready (Sing sings "ah" until then, Speak is silent).
int cm_lyrics_ready(const ChimeraMpc* engine);
// 1 when the voice playing is the body the parameters ask for (a Blend takes a moment).
int cm_body_ready(const ChimeraMpc* engine);
// What the screen shows now: out[0] 0 (it was the old face strip's frame), out[1] the soft
// palate's frame (0 shut, then open), out[2] the last drum sound heard (0 none, 1..10 as the Pad
// parameter), out[3] a count that moves at every hit.
void cm_display(ChimeraMpc* engine, int* out4);
// The face's layers now: out[0] the jaw's frame, out[1] the tongue's, out[2] the upper lip's,
// out[3] the lower lip's (in the strip of the jaw shown), out[4] the larynx's, out[5] the sound
// level (0 silent .. 5), from the output since the last call. Once a block, on the audio thread;
// allocates nothing.
void cm_face(ChimeraMpc* engine, int* out6);
// How many frames each of cm_face's layers has, in the same order (any thread).
void cm_face_frames(int* out6);
// The frames cm_face reports for the rest posture, silent (the display parameters' defaults).
// Allocates (call it outside the audio callback).
void cm_face_rest(int* out6);
// A tap on a momentary control: parameter index (Key, Pad, Consonant or Speak) and the step it was
// set to. The audio thread; those parameters then go to cm_set_params as 0.
void cm_tap(ChimeraMpc* engine, int index, int value);
// The BEATBOX square last heard into out[0] (0 none, 1..16: a pad hit, as Pad 1 Note maps the
// notes, or the beat reaching that step), and a count that moves at every one into out[1].
void cm_step_lit(ChimeraMpc* engine, int* out2);
// The notes: out[0] the last note played (0..127, -1 none), out[1] a count that moves at every
// note, out[2] the Pad 1 Note setting Learn learned while the parameter says Learn (else -1: the
// plugin writes it into the parameter). Once a block.
void cm_pad_notes(ChimeraMpc* engine, int* out3);
// The typing cursor: characters before the end of the slot being typed (0: at the end). The audio
// thread, once a block.
void cm_text_cursor(ChimeraMpc* engine, int from_end);
// Custom's table of the pads' notes (16 values, Pad Map 1-16). The audio thread, once a block.
void cm_pad_map(ChimeraMpc* engine, const int* map16);
// The pitch wheel's range each way, 0..24 semitones (2 until it is set). The audio thread, once a block.
void cm_bend_range(ChimeraMpc* engine, float semitones);
// How MPE is set up, while the MPE parameter is on: zone (0 lower, main channel 1; 1 upper, main channel
// 16), its note channels (1..15), a note's bend range each way (0..96 semitones), and whether pressure
// and slide move the voice (0 / 1). Lower, 15, 48, 1, 1 until it is set. The audio thread, once a block.
void cm_mpe(ChimeraMpc* engine, int zone, int channels, float bend_range, int press, int slide);
// HQ: 1 for the voices at plain 2x with fix C (built by the engine's thread; they take over when ready). Once a block.
void cm_set_hq(ChimeraMpc* engine, int on);
// 1 when the voices are at the quality cm_set_hq asks for.
int cm_hq_ready(const ChimeraMpc* engine);
// How the pads play the squares (the plugin's Pad Layout: 0 Pad 1 Note, 1 Auto, 2 Learn 4, 3 Learned)
// and Auto's layout as the project has it (0..CM_AUTO_PADS-1). The audio thread, once a block, after
// cm_pad_map.
#define CM_AUTO_PADS 512
void cm_pad_layout(ChimeraMpc* engine, int layout, int auto_pads);
// What the notes have said: out[0] the layout now (Learn 4 becomes Learned by itself), out[1] Auto's
// layout, out[2] a count that moves when Learn 4, or a note that corrected it, filled the pads' notes:
// cm_pad_fit gives those (16 values, for Pad Map). The audio thread.
void cm_pad_state(const ChimeraMpc* engine, int* out3);
void cm_pad_fit(const ChimeraMpc* engine, int* out16);
// Learn All's (and Learn 4's) progress: out[0] the next pad to hit (0..15), 16 when done, -1 when not learning;
// out[2..18] the notes learned. The audio thread.
void cm_pad_learn(ChimeraMpc* engine, int* out18);
int cm_failed(const ChimeraMpc* engine);

// ---- GPU Face (experimental; engine/src/live.rs, src/live_face.h) ------------------------------
// The snapshot: one per plugin, freed after the last engine and drawer. cm_live_publish is for the
// audio thread, once a block after cm_face (atomic stores only).
typedef struct LiveSnapHandle LiveSnapHandle;
typedef struct ChimeraLive ChimeraLive;
// One draw command (engine/src/live.rs Cmd): kind 0 line, 1 hot line (with a whitish core), 2 the
// tongue's opaque inside, 3 a line kept inside it, 4 text (GPU drawing only; see live.rs TEXT);
// count points from first in the point list (x, y in px from the head box's top-left corner);
// opacity o0 at the first point to o1 at the last.
typedef struct ChimeraLiveCmd
{
    uint8_t kind, closed, r, g, b, pad[3];
    float width, o0, o1;
    uint32_t first, count;
} ChimeraLiveCmd;
const LiveSnapHandle* cm_live_snap_new(void);
void cm_live_snap_free(const LiveSnapHandle* snap);
void cm_live_publish(ChimeraMpc* engine, const LiveSnapHandle* snap);
// The audio thread, with cm_live_publish: GPU Face's view, 3D on or off and the 3D head's turn (degrees).
void cm_live_set_view(const LiveSnapHandle* snap, int three_d, float turn_degrees);
// A drawer (allocates; the drawing thread): scale px per cm, body cm (x0, y1) at the box's
// top-left, mirrored in a box box_w px wide when mirror.
ChimeraLive* cm_live_new(const LiveSnapHandle* snap, double scale, double x0, double y1, double box_w, int mirror);
void cm_live_free(ChimeraLive* live);
// The moving parts' list for the posture now: the number of commands, 0 if nothing changed since
// the last build (unless force), -1 on failure.
int cm_live_build(ChimeraLive* live, int force);
// The parts that never move (the static picture), once: the number of commands, -1 on failure.
int cm_live_build_static(ChimeraLive* live);
const ChimeraLiveCmd* cm_live_cmds(const ChimeraLive* live);
const float* cm_live_points(const ChimeraLive* live);
// Each point's own opacity (one float per point, as cm_live_points' pairs), for the commands whose
// pad[0] has bit 0 set (the 3D head); null when the list has none.
const float* cm_live_alphas(const ChimeraLive* live);
// 1 when the list's lines blend by their brightest instead of adding (the 3D head).
int cm_live_blend_max(const ChimeraLive* live);
// GPU Face on the GPU (engine/src/live_rich.rs): the desktop anatomy view's look in a box_w x
// box_h box; build at `now` (s, the drawing thread's clock); the skin's page under the head (0
// unknown, 1 SING, 2 PLAY, 3 SPEAK, 4 BEATBOX, 5 NOTES, 6 BODY); 1 when the static picture must be
// built again (the voice's body changed).
ChimeraLive* cm_live_new_rich(const LiveSnapHandle* snap, double box_w, double box_h);
int cm_live_build_at(ChimeraLive* live, int force, double now);
void cm_live_set_page(ChimeraLive* live, int page);
int cm_live_static_dirty(const ChimeraLive* live);
// Tests only: a check posture into the snapshot (0 rest, 1 /ɑ/, 2 /i/, 3 /u/, 4 /p/), level the output mean square.
void cm_live_snap_posture(const LiveSnapHandle* snap, int which, double level);

#ifdef __cplusplus
}
#endif

#endif
