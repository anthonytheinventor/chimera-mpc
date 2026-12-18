<!--
controls.md - one entry per control of CHIMERA MPC, in any order. tools/make_manual.py describes
each control in full on the first page of the manual that shows it, adds its range, default and
Q-Link itself, and points back to that entry from every later page.

"## Step" covers Step 1 to Step 16; "## Note" and "## Accent" cover the sixteen squares the same way.

Keys
    what:    what the control does, in plain words (required). Lines that start with "- " become a list.
    listen:  what to listen for
    try:     a good place to start
    note:    anything else worth knowing
    range:   the range, where the source cannot give it

House style: active voice, short sentences, plain statements. American English.
-->

## Gain
what: Turns the voice up or down ahead of its output limiter. A boost gets louder up to the limiter's ceiling and never clips.
- The presets set Gain too, so they all play at about the same loudness.
try: Leave it at 0 dB and set the level with the track's own fader.

## Breath
what: The pressure in the lungs, in centimeters of water (cmH₂O). More pressure pushes more air past the vocal folds, and the voice gets louder and brighter.
- In Sing and Play, velocity adds to it: soft keys breathe gently, hard ones push harder.
- Aftertouch (channel or key pressure) pushes harder too.
listen: Low settings sound tired and soft. High settings sound like a shout.
try: 6 to 9 cmH₂O for singing, 12 to 15 for a belt.

## Pressed
what: How tightly the vocal folds press together. Pressed folds close hard on every cycle and make a buzzy, focused tone. Loose folds let air leak through and sound soft and round.
listen: Turn it up for a pinched, nasal edge. Turn it down for a relaxed, open tone.
try: 40 to 60%.

## Bright
what: The brightness of the vocal folds' own sound. Higher settings make the folds snap shut more sharply on each cycle, which puts more energy into the high harmonics.
listen: The top end of the voice: dull and muffled at 0%, cutting at 100%.
try: 20 to 40% for a natural voice.

## Glide
what: How long the pitch takes to slide from one note to the next.
- Short settings jump between notes. Long settings swoop, like a singer sliding up to a note.
- In Sing, the slide joins notes that overlap: press the next key before you let go of the last. A note after a gap starts at its own pitch.
- In Sing and Play, the pitch wheel follows your hand at any Glide setting.
try: 40 to 80 ms for a natural voice, 200 ms and up for an obvious slide.

## Breathy
what: Adds air to the voice: a gap stays open between the vocal folds, and the air rushing through it hisses under the tone.
listen: A soft, whispery edge at 30%, a breathy pop voice at 60% and up.
try: 10 to 20% for a clean voice.
note: For no tone at all, only breath, use Whisper.

## Rough
what: Makes each cycle of the vocal folds a little different from the last, the irregular shake of a rough or strained voice.
listen: A gravelly growl that grows with the setting.
try: 5 to 15% adds life to a clean voice. 50% and up sounds hoarse.

## Fry
what: Vocal fry, the low creak a voice makes at the bottom of its range or at the end of a phrase. The folds stop vibrating evenly and fall into slow, uneven pops.
listen: A rattling crackle under the notes.
try: 10 to 30%, with low notes.

## Ring
what: The singer's ring: it narrows the tube just above the vocal folds and gives the voice the bright, carrying edge of a trained opera singer.
- Ring and Twang narrow the same place. CHIMERA MPC uses the larger of the two.
listen: A focused shine around 3 kHz that cuts through a mix.
try: 30 to 80% for a classical sound.

## Vibrato
what: How far the pitch wobbles above and below the note, in cents (100 cents make a semitone).
try: 20 to 40 cents for pop, 60 to 80 for opera, 0 for a straight tone.

## Vib Rate
what: How fast the pitch wobbles, in wobbles per second.
try: 5 to 6.5 Hz. Slower sounds lazy, faster sounds nervous.

## Body
what: Picks the airway: Male, Female or Child, or Blend for a mix of them. Each body has its own throat and mouth sizes, its own vowels and consonants, and its own natural pitch.
- On the BODY page, the four chips in the top bar pick it too.
- Building a new body takes a moment. The previous body keeps playing until the new one is ready.
note: The head on the screen stays the same for every body; the caption over it names the body.

## Female
what: With Body at Blend, how far the voice moves from the male body toward the female one.
try: 50% (the default) for a voice halfway between the two adults.

## Child
what: With Body at Blend, how far the voice moves toward the child body, on top of the Female mix.
- At 100% the voice is the child body, whatever Female says.
try: 25 to 50% for a younger-sounding adult.

## Jaw
what: How far the jaw is open, in centimeters at the front teeth. An open jaw makes the vowel more open, like the "a" in father.
- The jaw on the screen opens with it.
- In Sing, Speak and Beatbox the voice moves the jaw itself; this knob sets the shape for Play.
try: 0.3 cm for close vowels (ee, oo), 1.5 cm and up for ah.

## Lips Open
what: How far apart the lips are, in centimeters. At 0 and below the lips meet, as on the "m" in hum.
listen: With the lips closed and Soft Palate open, the voice hums through the nose.
try: 0.7 cm for a relaxed vowel.

## Protrude
what: How far the lips push forward, as for "oo". Longer lips lengthen the tube and lower its resonances, so the vowel sounds darker.
try: 0.8 cm or more with Rounding at 80% for an "oo".

## Rounding
what: How round the lips are. At 0% they spread wide, as in a smile; at 100% they pucker into a small round opening.
listen: Rounding darkens a vowel: ee turns toward the French "u", ah toward "aw".
try: 80 to 100% for oo and oh, 0 to 20% for ee.

## Tongue Root
what: Moves the back of the tongue toward the front (plus) or the back wall of the throat (minus), in centimeters.
- Forward widens the throat for an open, ringing sound. Back narrows it for a pressed, "pharyngeal" sound.
try: Small moves: ±0.3 cm already changes the color.

## Tip Curl
what: Curls the tip of the tongue up and back, as for an American "r".
listen: The vowel takes on an "r" color, like the vowel in "bird".
try: 40 to 70% for a rhotic vowel.

## Soft Palate
what: Opens the door between the mouth and the nose, as an area in square centimeters. At 0 or below it shuts, and no sound goes through the nose. Open, the voice turns nasal.
listen: A nasal "French" color at 0.3 cm², a full hum through the nose with the lips closed.
try: −0.15 cm² (the default, shut) for clear vowels, 0.2 to 0.5 cm² for a nasal vowel.

## Larynx
what: Raises or lowers the voice box, in centimeters. A low larynx lengthens the throat and darkens the voice, as in a classical or "covered" sound. A high larynx shortens it and brightens the voice, as in a speaking or comic voice.
try: −0.5 cm for opera, +0.5 cm for a bright pop sound.

## Twang
what: Narrows the tube just above the vocal folds for the bright, brassy sound of country singing or a witch's cackle.
- Twang and Ring narrow the same place. CHIMERA MPC uses the larger of the two.
try: 20 to 50%.

## False Folds
what: Brings in the false vocal folds, the pair just above the real ones. They add a buzz on top of the tone: the growl of a metal singer or of throat singing.
listen: A distorted rasp that grows with the setting.
try: 20 to 40% for a growl, with Rough.

## Tongue Fwd
what: Moves the body of the tongue forward (higher values) or back, in centimeters on CHIMERA's head template. Forward makes front vowels such as ee and eh; back makes back vowels such as oo and aw.
- The vowel pad's Front sets it too.
try: 3.5 cm and up for ee, 1.5 cm and below for oo.

## Tongue Up
what: Raises the body of the tongue toward the roof of the mouth (higher values) or lowers it, in centimeters on CHIMERA's head template. High makes close vowels such as ee and oo; low makes open vowels such as ah.
- The vowel pad's Open sets it too.
try: 7.5 cm and up for ee and oo, 5.5 cm and below for ah.

## Tip Fwd
what: Moves the tip of the tongue forward or back, in centimeters on CHIMERA's head template.
- At its starting value the tip rests where the jaw and the tongue body put it. Move it to place the tip yourself.
try: Leave it at 6.45 cm unless you are shaping a sound by hand.

## Tip Up
what: Raises or lowers the tip of the tongue, in centimeters on CHIMERA's head template. Raised against the ridge behind the teeth it shapes "l", "t" and "n" sounds.
- At its starting value the tip rests where the jaw and the tongue body put it.
try: Leave it at 7.30 cm unless you are shaping a sound by hand.

## Front
what: The vowel pad's left-right axis: from back vowels (0%, oo and aw) to front vowels (100%, ee and eh).
- The pad blends CHIMERA's reference vowels and writes the result into the mouth and throat controls: Tongue Fwd, Tongue Up, Jaw, Lips Open, Protrude, Rounding, Tongue Root, Larynx and Tip Curl. Turn one of them afterward to change just that part.
note: On the VOWEL page's chart, left is front: dragging left raises Front.

## Open
what: The vowel pad's other axis: from close vowels (0%, ee and oo) to open vowels (100%, ah).
- Like Front, it writes the blended vowel into the mouth and throat controls.
note: On the VOWEL page's chart, down is open.

## Whisper
what: Turns the voicing off in every mode. The vocal folds stop vibrating and only breath goes through the mouth: a whispered song, whispered speech, a whispered hum.
- Its chip is in the top bar of every mode's pages, and it is a knob on the BODY page.
listen: Consonants stay clear. Vowels turn to breath, and the mouth shapes it.

## Pitch
what: The pitch of the voice in Play while no key is down, in hertz (cycles per second). Breathe on and Pitch together make a drone you can tune by hand.
- A key sets the pitch while you hold it.
try: 110 Hz is A2, a low male note. 220 Hz is A3, 440 Hz is A4.

## Mode
what: Picks how notes play: Sing sings the next syllable of the lyrics, Play holds a vowel at the note's pitch, Speak says the next line, and Beatbox hits beatbox sounds.
- The four mode chips in the middle of the top bar switch it from any page.
- Switching modes leaves the page where it is. Pick a page with the function keys.

## Breathe
what: In Play, keeps the voice breathing with no key down, at the pitch Pitch sets. With Breathe off, the voice sounds only while a key is down.
- On the PLAY and VOWEL pages it is the main button at the top left.
listen: Turn it on, then shape the vowel with the knobs: you hear each move as you make it.

## Restart
what: With Restart on, Sing and Speak go back to Start Syl and Start Line each time the MPC's sequence starts, so every take begins on the same word.
- Off, they carry on from wherever they stopped.

## Bend Range
what: How far the pitch wheel bends the voice, up and down, in semitones.
- With MPE on, each note's own bend has its own range: Bend Range on the MPE page. At 0 the wheel does nothing.
range: 0 to 24 semitones
try: 2 for natural bends, 12 for octave dives.

## Lyrics
what: Picks one of the eight lyrics slots that Sing sings.
- The slots start with the eight lines of `Content/lyrics.txt`. Type over any of them on the WORDS page.
range: Slots 1 to 8

## Start Syl
what: Where Sing starts in the lyrics. Its readout shows the syllable it lands on, with its number (`3 there`).
- Sing goes back to it when you turn it, and with Restart on, each time the sequence starts.
range: The slot's first syllable to its last

## Text Slot
what: Picks one of the eight speech slots that Speak says.
- The slots start with the eight blocks of `Content/speech.txt` (a blank line ends each block). Type over any of them on the WORDS page.
range: Slots 1 to 8

## Start Line
what: Where Speak starts in its slot. Its readout shows the line it lands on, with its number.
- Speak goes back to it when you turn it, and with Restart on, each time the sequence starts.
range: The slot's first line to its last

## Speech Rate
what: How fast Speak talks: 1× is CHIMERA's natural speed, 0.5× half as fast, 1.8× nearly twice as fast.
try: 0.8× for clear, deliberate speech; 1.3× for a fast talker.

## IPA
what: With IPA on, Speak reads its text as IPA (the International Phonetic Alphabet) and says exactly the sounds you write. Off, it reads English words and looks each one up in the pronunciation dictionary.
- Type IPA into `Content/speech.txt` on a computer: the MPC's keyboard has plain letters only.
- Its chip is in the top bar of the SPEAK and SOUNDS pages.

## Speak
what: Says the next line of the chosen speech slot, as a note would, at the body's natural pitch. It is the main button at the top left of SPEAK, SOUNDS and WORDS.

## Consonant
what: Says one consonant between two vowels, as CHIMERA's consonant chart does: "ah-pa", "ah-sha". Tap a button on the SOUNDS page to hear it.
- Pad Vowel picks the vowel on each side.
- The buttons show IPA. ʔ is the catch in "uh-oh", ŋ the "ng" in sing, r a rolled r, ɾ the flap in American "butter".
- θ is the "th" in thin, ð the "th" in this, ʃ "sh", ʒ the "s" in measure.
- x is the "ch" in Scottish loch, ɹ the English "r", j the "y" in yes.
range: p b t d k g ʔ m n ŋ r ɾ f v θ ð s z ʃ ʒ x h ɹ j l

## Pad Vowel
what: The vowel around the consonants on the SOUNDS page: ah, ee, oo or uh.
range: ɑ (ah) · i (ee) · u (oo) · ə (uh)

## Beat
what: Picks one of CHIMERA's seven beats, or Your Beat. Picking a beat fills the sixteen steps, their hum notes and accents, Tempo and Swing.
- Change any step afterward and the pattern is yours: Beat then says Your Beat.
- On BEATBOX and NOTES, the beat's name stands in front of the face. Tap it and turn the data wheel, or double-tap it for the list.

## Tempo
what: The beat's tempo in beats per minute. Play Beat runs at it.
- With Follow Host on, Tempo follows the MPC's tempo.
- Picking a beat sets it to that beat's tempo.

## Swing
what: Delays every second sixteenth note, for a shuffle. 0% is straight; 60% is a heavy swing.
- Picking a beat sets it to that beat's swing.

## Mic FX
what: CHIMERA's close-mic sound for Beatbox: the sound of a mic held against the lips. It boosts the lows (9 dB below 120 Hz) and the presence (3 dB at 3.5 kHz), then compresses the hits.
- Its chip is in the top bar of the BEATBOX, KIT and NOTES pages.
listen: On, the hits sound fat and even. Off, they sound dry and natural, and accents stand out more.

## Follow Host
what: With Follow Host on, the beat locks to the MPC: Tempo follows the MPC's tempo, and while the MPC's sequence runs the beat plays along with it, in time with the bar.
- With it off, the beat runs only with Play Beat, at its own Tempo.
- Its chip (FOLLOW) is in the top bar of the BEATBOX, KIT and NOTES pages.

## Play Beat
what: Runs the beat. It is the main button at the top left of BEATBOX, KIT and NOTES.
- With Follow Host on it runs at the MPC's tempo while the sequence isn't running. While the sequence runs, the beat follows the sequence.

## Step
what: The sound each of the sixteen steps plays: `.` (a rest), or one of the ten beatbox sounds.
- Tap a square and turn the data wheel, or double-tap it for the list. Q-Link n turns square n.
- The squares sit as the MPC's pads do: 1 to 4 on the bottom row, 13 to 16 on top. Each one also plays on its pad.
- A square lights while its pad plays it or the beat reaches it.

## Pad
what: Hits one beatbox sound now. Tap a pad on the KIT page: KICK, HAT, SNARE, RIM, INWARD, CLICK, POP, OPEN HAT, CRASH or HUM.
- The pad last heard lights up, whether you tapped it, played its drum key or the beat played it.

## Type Into
what: Picks which words the keyboard edits: Speak's lines or Sing's lyrics.

## Type Slot
what: Picks which of the eight slots the keyboard edits.
- Type Slot and the slot that plays move together, so the words on the WORDS page are the words you hear.
range: Slots 1 to 8

## Key
what: The WORDS page's keyboard: the letters, Space, the punctuation `. , ? ! '`, Del, Line and Clear. Each tap types one key.
- Del takes back the character before the cursor. Clear empties the slot. Line starts a new line (for Speak, each note says the next line).
- The keys type only while the MPC's sequence isn't running, so taps the MPC records as automation never type again on playback.
range: A to Z, Space, . , ? ! ', Del, Line, Clear

## Cursor
what: Where the keyboard types. Tap the text box on the WORDS page and turn the data wheel: the cursor (a thin `|`) moves one character a click. The keys then type there and Del deletes there.
- Picking another slot puts it back at the end.
range: The end of the slot, back to its first character (up to 4096)

## Pad Layout
what: How the MPC's pads find their squares on the BEATBOX page.
- **Auto** works it out from the notes the pads send. Every note is a pad.
- **Learn 4** takes the next four notes as pads 1 to 4 and fills in the scale they start. It then says **Learned**.
- **Pad 1 Note** goes by the Pad 1 Note knob, and so does LEARN ALL 16.
range: Pad 1 Note, Auto, Learn 4, Learned
note: A project saved with an earlier version keeps the pads it had. Tap **AUTO** on the BEATBOX page to switch it.

## Pad 1 Note
what: The note the MPC's pad 1 sends, when you set the pads by hand. Pads 2 to 16 follow a semitone apart, and each plays the square with its number. Turning it takes over from Auto.
- **Classic** is the classic MPC layout: pad 1 sends 37, pad 2 36, pad 3 42, pad 4 82, and on.
- **Learn** takes the next note you play as pad 1's (37 picks Classic).
- **Learn All** is the LEARN ALL 16 button: hit pads 1 to 16 in turn. CHIMERA MPC keeps each pad's note for its own square, and Pad 1 Note then says **Custom**.
range: Notes 0 (C−2) to 112 (E7), Classic, Learn, Custom, Learn All
note: The MPC names notes with C3 at 60, so 36 is C1, the first pad of its Chromatic C1 layout.

## Note
what: The pitch a square hums at when its sound is `m` (Hum), with the MPC's note names (60 is C3, 36 is C1). `-` hums at the hum's own note, 40 (E1).
- On the NOTES page, Q-Link n turns square n's note. The note shows in amber on the squares that hum, and dim on the others.
- Changing a square's sound keeps its note, ready for when it hums again.
range: − (the hum's own note, E1), or 24 (C0) to 60 (C3)

## Accent
what: Hits a square's sound 1.3 times as hard, as CHIMERA's `>` does. It works on every sound.
- On a pad, it multiplies the pad's velocity.
note: Accents stand out most with Mic FX off: the close mic's compressor evens the hits out.

## GPU Face
what: Draws the head straight onto the MPC's screen, moving with the voice, in place of the film-strip pictures: the tongue, lips, jaw, soft palate and folds move with every sound, and the air glows as it flows.
- It draws on a thread of its own with the MPC's graphics chip, never on the audio thread, and only while CHIMERA MPC's page is on the screen.
- If the MPC can't show it, the switch goes off and the film strips come back.
- With several CHIMERA MPC instances, each draws its own head on its own page. Up to seven can have GPU Face on at once; an eighth's switch goes back off.
- It takes about 9% of one core on an MPC One+ while it draws.
range: Off, On

## 3D
what: Swaps the flat head for CHIMERA's 3D head, as its web view draws it: the face, the tract and the folds in depth, the far side fading. **Turn** turns it.
- The head moves with the voice: the chin rises on high notes and drops on low ones, the head sways on a long note and with the vibrato, and it nods in time while the beat plays.
- The switch shows while GPU Face is on.
- It takes about two and a half times the CPU of the flat head: about 23% of one core on an MPC One+.
range: Off, On

## Turn
what: Turns the 3D head around its upright axis. At 0° you see it from the side, the face to the left, as the flat head shows it; at 90° it faces you.
- The knob shows while 3D is on. A Q-Link turns it, and the MPC records it as automation.
try: 35°, the default, shows the face and the tract together.

## HQ
what: Runs the voice at 2× oversampling, as CHIMERA's desktop plugin does, with no tone filters.
- It takes about twice the CPU of the standard voice.
- Switching takes a moment: the voice playing carries on until the new one is ready.
try: Leave it off while you write. Turn it on for a solo voice or a final take, when the MPC has CPU to spare.
