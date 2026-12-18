<!--
manual.md - the text of the CHIMERA MPC user manual, in reading order.

Rebuild the PDF with:      python "plugins/CHIMERA MPC/tools/make_manual.py"

What lives where
    manual.md      this file: the chapters
    controls.md    one entry per control (the build stops if one is missing)
    screen.md      one entry per screen item that is not a control
    programs.md    one line per preset (the build stops if one is missing)
    manual.css     the look

Filled in by the generator
    {{version}} {{controls}} {{pages}} {{programs}} {{beats}} {{vendor}} {{url}}
    [[toc]]                     the contents, with page numbers
    [[controls SING]]           every control and screen item of a page, numbered and lettered as on
                                its opener; each control is described in full the first time, and
                                later pages point back to that entry
    [[programs]]                the presets with their settings
    [[airway]] [[signal]] [[vowels]] [[blend]] [[beats]] [[pads]] [[latency]] [[pagemap]]
    [[program-qlinks]]          figures and tables
    [[screenshot NAME | caption]]   a page's picture
    [[pagebreak]]

Blocks
    ::: cover / ::: chapter / ::: page NAME      "key: value" lines, closed by :::
    ::: note Title ... :::   ::: tip Title ... :::   ::: steps ... :::   ::: cols ... :::

House style: active voice, short sentences, plain statements, American English. No "not X but Y".
Keep the unofficial notice (Jameson Hodge's condition for the name and the look). The generator
warns about sentences that look passive.
-->

::: cover
tag: USER MANUAL
line: Air turns into a voice: CHIMERA's physical-model voice on your MPC.
sub: An instrument plugin for Akai MPC standalone hardware
:::

::: chapter
id: contents
title: Contents
epigraph: Pick a chapter. Every page number links to it.
toc: -
:::

[[toc]]

::: chapter
id: welcome
title: Welcome
toc: What CHIMERA MPC is
epigraph: It sings your lyrics, holds a vowel, speaks your lines and beatboxes. None of it is a sample.
:::

**CHIMERA MPC brings CHIMERA to your MPC.** [CHIMERA](https://github.com/jamesondh/chimera-vocal-synth) is a voice synthesizer by Jameson Hodge. It simulates a human airway, sample by sample: the lungs push air, the vocal folds open and close on it, and the throat, the mouth and the nose shape the sound on its way out. Every vowel, consonant and beatbox hit comes from that simulated body.

CHIMERA MPC runs CHIMERA's own engine on the MPC, with settings that fit the 32-bit models. It is an unofficial port: Jameson Hodge kindly allowed the name and the look, and he did not make or endorse it.

### What it does

| Mode | A note... |
|---|---|
| **Sing** | sings the next syllable of your lyrics, at the note's pitch |
| **Play** | holds a vowel at the note's pitch; the mouth and throat controls shape it |
| **Speak** | says the next line of your text |
| **Beatbox** | hits a beatbox sound or hums, and a 16-step beat plays along with the MPC |

### At a glance

- An instrument for Akai MPC standalone hardware: MIDI in, a mono voice out on both channels.
- Four bodies: Male, Female, Child, and Blend, anywhere between them.
- Your own words, which you type on the touch screen: eight lyrics slots and eight speech slots, up to 4096 characters each.
- A head in profile that moves with the voice: jaw, tongue, lips, soft palate and larynx.
- {{controls}} controls on {{pages}} pages, {{programs}} built-in voices and {{beats}} beats.
- **HQ**, for the full top end of CHIMERA's desktop plugin.
- This manual describes version {{version}}.

[[screenshot SING | The SING page, as the MPC shows it.]]

### How to read this manual

- **Quick start** gets you from the download to a voice in a few minutes.
- **Air into voice** explains what the simulation does, which makes every control easier to understand.
- Then each mode has a chapter. Each of its pages gets a full-page picture, with the Q-Link knobs numbered and the rest of the screen lettered, and an entry for every control.
- A control's full entry comes the first time it shows up. Later pages point back to it.

::: chapter
id: start
title: Quick start
toc: Install CHIMERA MPC and hear it sing
epigraph: From the download to the first sung word.
:::

## Install

CHIMERA MPC needs **MPC OS 3.10.1 or later**. It is an instrument, so it does not run on the MPC Sample.

::: steps
1. Download `chimera-mpc-{{version}}-mpc.zip` from the project's Releases page (`{{url}}/releases`) and unzip it.
2. Copy the folder `{{vendor}} - VST - CHIMERA MPC` into a `VST2 Plugins` folder at the top level of a USB drive, an SD card or the MPC's internal drive.
3. On the MPC, open **Preferences > Enhancements (Beta)** and switch on **Enable Enhancements** and **External Plugin Support**.
4. Restart the MPC.
5. Find CHIMERA MPC in the plugin browser under **External Plugins**, and load it as a track's instrument.
:::

The Open MPC Plugin Manager installs CHIMERA MPC too, from the `armv7`, `aarch64` and `sdk` zips on the same Releases page.

## First sound

::: steps
1. CHIMERA MPC opens in **Sing**, on the SING page. Play a few notes on the pads or a keyboard: each note sings the next syllable of "Hello there, I am a voice made of air."
2. Watch the head on the right: the tongue, jaw and lips move with every syllable, and the NOW and NEXT words in front of the face show where you are in the line.
3. Tap **PLAY** in the top bar, then press the function key under **PLAY**. Hold a note: the voice holds a vowel. Turn **Jaw**, **Rounding** and **Lips Open** and watch the head change with the sound.
4. Tap **SPEAK** in the top bar. Each note now says a line: "Hello." then "Can you hear me?"
5. Tap **BEATBOX** in the top bar, press the function key under **BEATBOX**, then press **PLAY BEAT** at the top left. The voice beatboxes.
:::

::: note The first moment
Right after loading, while the pronunciation dictionary loads, a note sings "ah". The words start a moment later.
:::

## Play the pads in Beatbox

In Beatbox the MPC's pads 1 to 16 each play one square of the beat. On a new track, just hit them: CHIMERA MPC works out which pad is which from the notes they send.

If you set the track's pads to another key or scale, tap **LEARN 4** on the BEATBOX page and hit pads 1 to 4 in turn. CHIMERA MPC fills in the rest.

::: chapter
id: air
title: Air into voice
toc: What the simulation does
epigraph: Lungs, two folds of tissue, and a tube that changes shape.
:::

Your voice starts in your lungs. You push air up the windpipe, and at the top it meets the **vocal folds**, two small folds of tissue in the larynx (the voice box). Held together, they block the air until the pressure blows them apart; then they snap shut again. They do this hundreds of times a second, and each puff of air is one cycle of the tone. How fast they open and close sets the pitch.

That buzz alone sounds like nothing much. The tube above it shapes it into a voice: the throat, the mouth and, when the soft palate opens, the nose. Each shape of that tube favors different frequencies, its **formants**, and you hear those as vowels: move the tongue forward and up for "ee", drop the jaw for "ah". Close the tube for a moment, at the lips, behind the teeth or at the back of the mouth, then open it, and you hear a consonant.

CHIMERA simulates all of it: the air pressure in the lungs, the folds as masses on springs, and the tube as a chain of short sections the sound travels through, one sample at a time. So every control on CHIMERA MPC names a part of the body.

[[airway]]

## From a key to the sound

A note goes first to the **mode**, which decides what the body does: Sing plans the next syllable, Speak the next line, Beatbox the moves of a beatbox hit. The plan is a set of **gestures**: the lips close here, the tongue rises there, the breath pushes now. The engine moves the body through them, and the airway turns the breath into sound.

[[signal]]

Two things follow from this:

- **A mouth needs time.** A "p" needs the lips closed before they can burst open. Beatbox's own beat gets ready ahead of time and lands on the beat; a pad or a sung note starts when you play it. The chapter **Playing it** explains how.
- **The controls are the body.** Breath is a pressure, Jaw is a distance, Soft Palate an area. Small moves make natural changes; extreme ones make strange, inhuman sounds, which is half the fun.

## Bodies

CHIMERA has three bodies: an adult male, an adult female and a child. **Blend** mixes them. The chapter **Body and quality** covers them.

::: chapter
id: screen
title: The screen
toc: Pages, the top bar, colors and Q-Links
epigraph: Glowing outlines on black: the controls on the left, the head on the right.
:::

CHIMERA MPC keeps CHIMERA's look: thin glowing lines on black. The Q-Link knobs fill the left side of each page. The right side holds the head in profile, or what the page is for: the vowel chart, the consonants, the pads, the text. When you turn a knob, the MPC's Q-Link window slides in from the right, clear of the controls.

## Ten pages, six keys

The pages sit under the MPC's function keys, as tabs. Press a key to open its page. Press it again to step to the next page under it.

[[pagemap]]

| Page | What it is for |
|---|---|
| **SING** | the voice while it sings, and the lyrics |
| **PLAY** | a held vowel: the voice, the tone, the mouth and the throat |
| **VOWEL** | the vowel chart and the tongue in detail |
| **SPEAK** | spoken lines, and the voice while it speaks |
| **SOUNDS** | single consonants, as CHIMERA's consonant chart says them |
| **BEATBOX** | the 16-step beat, in the layout of the MPC's pads |
| **KIT** | the beat's settings, the hum voice and ten pads to tap |
| **NOTES** | each square's hum note and accent |
| **WORDS** | the touch-screen keyboard for your own lyrics and lines |
| **BODY** | the body and the setup switches; press again for the MPE settings |

## The top bar

- **The main button**, at the top left in amber, is the page's main action: **BREATHE** on PLAY and VOWEL, **SPEAK** on SPEAK, SOUNDS and WORDS, **PLAY BEAT** on BEATBOX, KIT and NOTES.
- **The page's chips** follow it: **WHISPER** on every mode's pages, **MIC FX** and **FOLLOW** on the Beatbox pages. On BODY, the four body chips take their place.
- **The mode chips**, SING, PLAY, SPEAK and BEATBOX, switch the mode from any page. The lit chip is the mode playing. Switching modes leaves the page where it is.
- **HQ**, the red chip right of the mode chips, switches HQ from any page.

Each mode has its own pages: SING for Sing, PLAY and VOWEL for Play, SPEAK and SOUNDS for Speak, BEATBOX, KIT and NOTES for Beatbox. Open one while another mode plays, and its mode chip turns amber and the screen's title row says which mode is on, for example "SING MODE IS ON: TAP BEATBOX TO PLAY THIS PAGE". Tap the amber chip to switch. Opening a page never changes the mode by itself.
- **CHIMERA** at the top right is the wordmark.

A button that is on is solid. Off, it is an outline.

## The Q-Link columns

The sixteen knobs sit in four columns of four, and each column is one of CHIMERA's "pages of four": VOICE, TONE, MOUTH, THROAT and so on. The rows have colors, the same on every page: **green** at the top, then **red**, **pink** and **white**. The Q-Link window on the MPC uses the same colors, so you can tell which knob is which at a glance.

- **On an MPC with sixteen Q-Links**, such as the MPC X, each knob turns the control in the same place on the screen. Q-Link 13 is the top-left knob.
- **On an MPC with four Q-Links**, such as the MPC One and the MPC Live, the four knobs turn one column at a time, top to bottom. Touch any control in a column and the four knobs take over that column.
- On BEATBOX and NOTES the squares sit as the pads do, and Q-Link n turns square n.

## Q-Links in Program mode

When the MPC's Q-Links are in Program mode, they turn sixteen fixed controls whatever page is showing: the voice and the most useful mouth shapes.

[[program-qlinks]]

::: chapter
id: sing
title: Sing
toc: Each note sings the next syllable
epigraph: Type a line, play a melody, and the voice sings it.
:::

In Sing, each note sings the next syllable of the lyrics at the note's pitch, as CHIMERA's own Sing mode does. Play five notes and the voice sings "Hel-lo there, I am". At the end of the line it starts again at the top.

## How the words become syllables

CHIMERA MPC looks up each English word in the CMU Pronouncing Dictionary, which comes with the plugin, and splits it into syllables. A word of two syllables takes two notes.

- **A lone `-` or `~`** between spaces holds the previous vowel onto the next note, as a singer stretches a word across two notes. "Hel - lo" sings "Hel", holds its vowel on the second note, then sings "lo" on the third.
- **A hyphen inside a word** breaks it where you put it: "hel-lo".
- **Punctuation** (`.` `,` `?` `!`) ends a phrase.

## Where the lyrics come from

Sing has eight lyrics slots. **Lyrics** picks the slot; **Start Syl** picks where in it Sing starts, and shows the syllable it lands on (`3 there`). The slots start with the eight lines of `Content/lyrics.txt`:

| Slot | Line |
|---|---|
| 1 | Hello there, I am a voice made of air. |
| 2 | Every sound comes from a simulated airway. |
| 3 | She sells sea shells by the sea shore. |
| 4 | Twinkle twinkle little star, how I wonder what you are. |
| 5 | Row, row, row your boat, gently down the stream. |
| 6 | Happy birthday to you. |
| 7 | Do re mi fa so la ti do. |
| 8 | La la la la la la la la. |

Type your own on the WORDS page (the chapter **Your own words**), or edit the file on a computer.

Velocity sets the breath of each note: play softly for a gentle phrase and harder for a pushed one.

To slide from note to note, turn up **Glide** and play the notes overlapping: press the next key before you let go of the last.

::: page SING
epigraph: The voice while it sings, and the lyrics it sings.
:::

[[controls SING]]

::: chapter
id: play
title: Play
toc: A held vowel you shape by hand
epigraph: One sustained sound, and every part of the mouth on a knob.
:::

In Play, a note sings one held vowel at its pitch. Nothing moves on its own: the mouth holds the shape the knobs give it, and you hear every change you make. Play is the mode for drones, pads, choirs and strange, inhuman vowels.

- **One voice, legato.** The last key held sets the pitch, and Glide slides between keys.
- **Velocity sets the breath,** as in Sing.
- **Breathe** keeps the voice sounding with no key down, at the pitch **Pitch** sets. Turn it on to shape the vowel with both hands on the knobs.

## Shaping a vowel

Each mouth and throat control moves its own part of the head on the screen. Start from the default "uh" and try these:

| For | Turn |
|---|---|
| **ah** | Jaw up to 1.5 cm, Tongue Up down to about 5.5 cm |
| **ee** | Tongue Fwd up to 3.5 cm, Tongue Up up to 7.6 cm, Jaw down to 0.3 cm |
| **oo** | Rounding to 90%, Protrude to 0.9 cm, Tongue Fwd down to 1.5 cm |
| **a nasal vowel** | Soft Palate up to 0.3 cm² |
| **an "r" vowel** | Tip Curl to 60% |
| **a darker voice** | Larynx down to −0.6 cm |

Or let the vowel chart do it: the VOWEL page blends CHIMERA's reference vowels for you.

## The vowel chart

Press the PLAY function key again for the VOWEL page. Its chart places CHIMERA's vowels by their formants, as phoneticians draw them: front vowels on the left, back vowels on the right, close vowels at the top and open ones at the bottom.

[[vowels]]

Drag across the chart, or turn **Front** and **Open**. The chart blends the vowels around the dot and sets the mouth and throat controls to match, so their knobs move with it. Turn any of them afterward to change just that part.

::: page PLAY
epigraph: A held vowel: the voice, its tone, the mouth and the throat.
:::

[[controls PLAY]]

::: page VOWEL
epigraph: The vowel chart, and the tongue in detail.
:::

[[controls VOWEL]]

::: chapter
id: speak
title: Speak
toc: Each note says the next line
epigraph: It says your lines on cue, at any pitch.
:::

In Speak, each note says the next line of the chosen text. Speak plans a whole line at once, with its rhythm and its rising and falling pitch, and the note sets where that pitch sits.

- **C3 speaks at the body's natural pitch.** Other keys move the whole line up or down, up to two octaves either way. Play low keys for a deep, slow-sounding voice and high keys for a cartoon.
- **Speech Rate** sets how fast it talks.
- **Speak**, the main button, says the next line without a key.
- At the end of the slot it starts again at the top.

## Where the lines come from

Speak has eight speech slots. **Text Slot** picks the slot and **Start Line** where in it Speak starts. The slots start with the eight blocks of `Content/speech.txt`; a block can hold several lines, and each note says the next one:

| Slot | Lines |
|---|---|
| 1 | Hello. / Can you hear me? |
| 2 | I am a voice made of air. / Every sound comes from a simulated airway. |
| 3 | One, two, three, four. |
| 4 | Yes. / No. / Maybe. |
| 5 | Welcome to the machine. |
| 6 | Turn it up. / Drop the beat. |
| 7 | The quick brown fox jumps over the lazy dog. |
| 8 | Good night. |

## IPA

With **IPA** on, Speak reads its text as IPA, the International Phonetic Alphabet, and says exactly the sounds you write. Use it for words the dictionary lacks, for other languages, or for sounds that are no word at all. The MPC's keyboard types plain letters, so write IPA lines into `Content/speech.txt` on a computer.

## Single consonants

Press the SPEAK function key again for the SOUNDS page: CHIMERA's consonant chart. Each button says one consonant between two vowels ("ah-pa-ah"), and **Pad Vowel** picks the vowel around it. Use it to hear how CHIMERA makes each sound, or to play consonants as percussion.

::: page SPEAK
epigraph: Spoken lines, and the voice while it speaks.
:::

[[controls SPEAK]]

::: page SOUNDS
epigraph: One consonant at a time, between two vowels.
:::

[[controls SOUNDS]]

::: chapter
id: beatbox
title: Beatbox
toc: A 16-step beat, every hit from the mouth
epigraph: Kicks from the lips, hats from the tongue, snares from a breath.
:::

In Beatbox, CHIMERA's simulated mouth makes drum sounds the way a beatboxer does. A 16-step pattern plays them, and the MPC's pads play them too.

## The ten sounds

| Sound | Step | How the mouth makes it |
|---|---|---|
| **Kick** | `B` | the rising larynx squeezes the air, and the lips burst open on it |
| **Hat** | `t` | the tongue tip lets go into a short hiss |
| **Open Hat** | `tss` | the same hat, left ringing as a long hiss |
| **Snare** | `Pf` | the lips burst, then the lower lip hisses against the teeth |
| **Rim** | `K` | the larynx squeezes the air, and the back of the tongue bursts open on it |
| **Inward** | `^K` | a sharp breath in past the back of the tongue: the inward snare |
| **Click** | `!` | the tongue seals a pocket of air, hollows it and pops |
| **Pop** | `P!` | the lips seal, the jaw drops, and the lips pop open |
| **Crash** | `kch` | the back of the tongue lets go into a long rounded hiss |
| **Hum** | `m` | a hummed bass note through the nose |

## The beats

**Beat** picks one of CHIMERA's seven beats. Each fills the sixteen steps, their hum notes and accents, Tempo and Swing. Change a step and the pattern becomes **Your Beat**.

[[beats]]

## Playing the beat

- **Play Beat** runs it, at the beat's Tempo.
- With **Follow Host** on (the default), the beat locks to the MPC: Tempo follows the MPC's tempo, and whenever the MPC's sequence runs, the beat plays along in time with the bar.
- With Follow Host off, only Play Beat runs the beat, at its own Tempo.
- **Swing** delays every second sixteenth note.
- **Mic FX** puts CHIMERA's close-mic sound on the hits: a mic held against the lips, with boosted lows and a compressor.

## The pads

The squares on the BEATBOX page sit as the MPC's pads do, and each pad plays the square with its number. The square lights as it plays, and the beat lights its squares as it reaches them.

[[pads]]

- **AUTO** (the default) works out which pad is which as you play. It knows the MPC's C major, chromatic and classic layouts on every pad bank. After you change the layout or bank, it follows within a few hits, and the project keeps what it heard.
- **LEARN 4** learns another key or scale: tap it, then hit pads 1 to 4 in turn. Those four name the MPC's scale, and CHIMERA MPC fills in the other twelve pads. If no scale of the MPC's starts that way, keep going to pad 16.
- **LEARN ALL 16** learns all sixteen pads, one at a time: use it for a pad layout of your own.
- **PADS** shows the layout the squares play by now.
- **LAST NOTE** shows the note last played, so one tap on a pad shows what it sends.

To set the layout by hand, turn **Pad 1 Note** on the KIT page: the note pad 1 sends, with pads 2 to 16 a semitone apart. It takes over from AUTO.

## Other keys

With AUTO on, every note is a pad. With the other layouts (LEARN 4, LEARN ALL 16 and Pad 1 Note), the keys that aren't one of the pads' sixteen notes play too:

| Keys | Sound |
|---|---|
| 35, 36 | Kick |
| 37 | Rim |
| 38 | Snare |
| 39 | Click |
| 40 | Inward |
| 41, 43, 45, 47, 48, 50 (the toms) | Pop |
| 42, 44, 51, 53, 59 (the closed hats and rides) | Hat |
| 46 | Open Hat |
| 49, 52, 55, 57 (the crashes) | Crash |
| 60 (C3) and up | Hum, two octaves lower |

These follow General MIDI's drum map, so a drum pattern you wrote for any GM kit plays on the mouth: set **Pad Layout** to **Pad 1 Note** on the KIT page for it. The pads' sixteen notes come first: a key that is one of them plays its square.

## Hum notes and accents

Press the BEATBOX function key a third time for the NOTES page. Each square has a **Note**, the pitch it hums at when its sound is `m`, and an **Accent**, which hits its sound 1.3 times as hard. The beat and the pads both play them. Hum Bass shows the idea: its hums play a bass line (G1, A1, E1) under the kicks and snares.

::: page BEATBOX
epigraph: The sixteen steps, in the layout of the MPC's pads.
:::

[[controls BEATBOX]]

::: page KIT
epigraph: The beat's settings, the hum voice, and ten pads to tap.
:::

[[controls KIT]]

::: page NOTES
epigraph: Each square's hum note and accent.
:::

[[controls NOTES]]

::: chapter
id: words
title: Your own words
toc: Typing lyrics and lines, and the text files
epigraph: Eight slots for Sing, eight for Speak, 4096 characters each.
:::

## On the MPC

The WORDS page (function key 5) has a keyboard across the screen. Pick **Type Into** (Speak or Sing) and **Type Slot** (1 to 8), then type.

| Key | What it does |
|---|---|
| **Letters, Space** | type at the cursor |
| **. , ? ! '** | punctuation |
| **DEL** | takes back the character before the cursor |
| **CLEAR** | empties the slot |
| **LINE /** | starts a new line; in Speak, each note says the next line |

- The slot starts with the line from the text file. What you type replaces it, and the MPC saves it with the project.
- A moment after you stop typing, the next note sings or says the new words.
- The text box shows two rows of the text around the cursor, each up to 30 characters, with breaks at spaces.
- **To fix something earlier,** tap the text box and turn the data wheel: the cursor moves one character a click, and the keys type there.
- The keyboard types only while the sequence isn't running.

## On a computer

The plugin folder holds two text files, under `Content/`. Edit them with any text editor to change the words every new instance starts with.

`Content/lyrics.txt` holds one line per lyrics slot:

```
# Lines starting with # and blank lines are skipped.
Hello there, I am a voice made of air.
Every sound comes from a simulated airway.
Twin-kle twin-kle lit-tle star ~ ~
```

`Content/speech.txt` holds blocks of lines, one block per speech slot, with a blank line between blocks:

```
# Each note says the next line of the chosen block.
Hello.
Can you hear me?

I am a voice made of air.
```

::: note Words in a project
A slot you typed on the MPC keeps your words in the project, whatever the files say later.
:::

::: page WORDS
epigraph: The keyboard for your own lyrics and lines.
:::

[[controls WORDS]]

::: chapter
id: body
title: Body and quality
toc: Bodies, Blend, HQ and the setup switches
epigraph: Who sings, and how finely CHIMERA simulates the air.
:::

## Bodies

**Body** picks the airway: **Male**, **Female** or **Child**. Each one is a different instrument, with its own anatomy, vowels and pitch.

**Blend** mixes the three with **Female** and **Child**:

[[blend]]

## HQ

CHIMERA MPC's standard voice runs the airway at the sample rate, with tone filters that match the sound of CHIMERA's desktop plugin. From 4 to 16 kHz, its spectrum comes within 2 dB of the desktop's on average. Beatbox uses a darker tone, which keeps clicks out of its hits.

**HQ** runs the airway at twice the sample rate (2× oversampling), as the desktop plugin does. From 4 to 16 kHz, it comes within 0.1 dB of the desktop's spectrum on average. The red **HQ** chip in the top bar switches it from any page. It is off by default.

## Setup switches

The BODY page also holds the setup switches: **Whisper**, **Breathe** and **Restart**. **Bend Range** sets how far the pitch wheel bends. The **MPE** button opens the MPE settings; the chapter **Playing it** covers them.

## GPU Face

The **SCREEN** controls on the BODY page draw the head live. **GPU Face** draws it straight onto the screen with the MPC's graphics chip, moving with the voice. **3D** shows while GPU Face is on and swaps in CHIMERA's 3D head; **Turn** shows while 3D is on and turns it. GPU Face is off by default.

::: page BODY
epigraph: The body and the setup switches.
:::

[[controls BODY]]

::: chapter
id: presets
title: Presets
toc: Eight built-in voices
epigraph: Eight voices to start from.
:::

The eight built-in voices are in the MPC's preset list. Each sets the voice and the body: the first fourteen controls, Gain through Child. The mode, your words, the mouth's shape and the beat stay as they are, so you can change voices mid-song and keep your lyrics. A preset you save from the plugin's preset menu keeps everything.

[[programs]]

::: chapter
id: playing
title: Playing it
toc: Velocity, bend, pressure, MPE, and timing
epigraph: A voice responds to how you play.
:::

| Control | What it does |
|---|---|
| **Velocity** | In Sing and Play, sets the breath: soft keys breathe gently, hard ones push harder and brighter. In Beatbox, how hard each hit is. |
| **Pitch wheel** | Bends the voice up to **Bend Range** each way: 0 to 24 semitones, 2 by default. Set it on the BODY page. |
| **Aftertouch** | Channel or key pressure breathes harder while you hold the note. |
| **MPE** | With **MPE On** on the MPE page, each note has its own bend, pressure and slide (CC 74, which moves the brightness). See **MPE** below. |

## MPE

MPE gives each note its own bend, pressure and slide, from an MPE controller or the MPC's pads. CHIMERA sings one note at a time, so MPE lets your finger shape the voice while it sounds.

MPC software with MPE support for plugins sets CHIMERA MPC up for you: when you add it to a track, it takes the track's MPE settings. If you change the track's settings later, or you want to set MPE yourself, tap the **MPE** button on the BODY page, or press BODY's function key again.

[[screenshot MPE | The MPE page, with MPE on.]]

| Setting | What it does |
|---|---|
| **MPE On** | Turns MPE on. The lamp on the **MPE** button lights while it is on. |
| **Zone** | **Lower Zone**: the main channel is 1, and the notes use channels from 2 up. **Upper Zone**: the main channel is 16, and the notes use channels from 15 down. |
| **Channels** | How many channels the notes use, 1 to 15. |
| **Bend Range** | How far a note's own bend reaches each way, 0 to 96 semitones. Match it to the track or the controller. |
| **Press** | Pressure breathes harder. |
| **Slide** | Slide moves the brightness. |
| **Param Lock** | Keeps the settings beside it when you load a preset. |

The pitch wheel on the main channel still bends by the **Bend Range** on the BODY page.

## On the beat

A mouth needs time to get ready. A kick needs the lips sealed and the larynx rising before the lips burst open; a sung "s" starts before the vowel it leads into.

CHIMERA MPC never holds back what it plays, whether the MPC's sequence runs or not.

[[latency]]

| What plays | When it sounds |
|---|---|
| **Beatbox's beat**, following the MPC | On its steps. CHIMERA MPC knows the pattern ahead and starts each sound early by as much as it needs. Only in the first 180 ms after you press play can a step come late: as soon as the mouth can make it, or not at all if it would run into the next step. |
| **Pads, drum keys and the hum** | As soon as the mouth can make them: **100 to 174 ms** after you strike, depending on the sound. |
| **Sing** | At once: the consonants first, then the vowel. To put the vowels exactly on the beat, move a recorded part's notes a little earlier. |

::: chapter
id: port
title: Inside the port
toc: How CHIMERA fits on a 32-bit MPC
epigraph: The same engine, on a 32-bit MPC.
:::

CHIMERA simulates the airway sample by sample. As its desktop plugin runs it, the engine needs about two and a half times everything one core of an MPC One+ can do.

[mpc-plugin-optimize](https://github.com/anthonytheinventor/mpc-plugin-optimize), a Claude skill for cutting the CPU cost of MPC plugin DSP on the 32-bit models, made the port fit. It makes one change at a time, times it on the device and checks the output after each one:

- bit for bit, where a change should be exact;
- against a 4× oversampled reference, where it trades accuracy for speed.

The engine models the same body. What changed:

- **Exact speedups**: geometry lookups through a box index, cached wall terms, a hardware square root.
- **Settings for the MPC**: the airway at the sample rate, longer sections in the windpipe and the nose, the mouth's shape worked out every fourth control step.
- **The airway in single precision** on the MPC's vector unit (NEON), with its ports and joints in compact structures.
- **A notch at a quarter of the sample rate**, which removes a chirp that updating the shape every few samples leaves on consonants.
- **Cleanup for the shortcuts**: the engine eases closures in four steps and keeps the tongue out of the palate between shape updates.
- **A tone for each kind of sound**: a high shelf for Sing, Play and Speak that matches the desktop plugin, and a darker tone for Beatbox, which keeps clicks out of the hits.
- **Profile-guided optimization**: the compiler lays out the 32-bit engine from a recording of which code paths run in every mode. The samples that come out stay the same.

HQ puts the 2× airway back, for those who have the CPU to spare.

::: chapter
id: questions
title: Questions
toc: When something sounds wrong
epigraph: The common surprises, and what to do about them.
:::

### The first note sings "ah".
The pronunciation dictionary takes a moment to load after the plugin opens. The words start right after.

### The pads play the wrong squares in Beatbox.
Tap **AUTO** on the BEATBOX page and hit a few pads. If the track's pads play another key or scale, tap **LEARN 4** and hit pads 1 to 4 in turn. For a pad layout of your own, tap **LEARN ALL 16** and hit pads 1 to 16 in turn.

### Pad hits feel a little late.
A mouth sound needs 100 to 174 ms to get ready before its hit, so a pad or drum key sounds that long after you strike it. Beatbox's own beat gets ready ahead of time and lands on the beat. For recorded pad parts, move the notes a little earlier.

### Sing starts in the middle of the line.
Sing carries on from where it stopped. Turn on **Restart** to start from Start Syl each time the sequence starts, or turn **Start Syl** to jump back.

### The keyboard does not type.
The keys type only while the MPC's sequence isn't running. Stop it, then type.

### Changing the body or HQ takes a moment.
CHIMERA MPC builds the new voice in the background. The old one keeps playing until the new one is ready.

### The voice sounds nasal.
**Soft Palate** is open. Turn it down to 0 or below to shut the door to the nose.

### A Beatbox accent barely stands out.
**Mic FX** compresses the hits, which evens them out. Turn it off for accents with more punch.

### There is no sound in Play.
Play sounds while a key is down. Turn on **Breathe** for a voice with no key down. For a tone, turn **Whisper** off.

### The CPU meter is high.
Turn off **HQ**.

::: chapter
id: specs
title: Specifications
toc: Specifications, license and credits
epigraph: The facts, and the people behind them.
:::

| | |
|---|---|
| **Type** | Instrument plugin (VST2) for Akai MPC standalone hardware |
| **Version** | {{version}} |
| **Needs** | MPC OS 3.10.1 or later, with Enhancements and External Plugin Support on |
| **Runs on** | The 32-bit MPCs (MPC X, Live, Live II, One, One+, Key 61, Key 37, Force) and the 64-bit ones (Live III, XL) |
| **Voice** | CHIMERA's physical-model airway, one mono voice on both outputs |
| **Modes** | Sing, Play, Speak, Beatbox |
| **Bodies** | Male, Female, Child, Blend |
| **Controls** | {{controls}} on {{pages}} pages |
| **Presets** | {{programs}} voices |
| **Beats** | {{beats}}, 16 steps, 10 sounds |
| **Words** | 8 lyrics slots and 8 speech slots, up to 4096 characters each |
| **Latency** | None reported; Beatbox's own beat sets up ahead, pads sound 100 to 174 ms after the note |
| **Source** | `{{url}}` |

## License and credits

CHIMERA MPC is free and open source, under the MIT license.

- **The voice** is CHIMERA, by Jameson Hodge, under the MIT license. Its license comes with the plugin, in `Content/CHIMERA-LICENSE.txt`.
- **The pronunciations** come from the CMU Pronouncing Dictionary, copyright Carnegie Mellon University, under the license in `Content/CMUDICT-LICENSE.txt`.
- **The captions** on the screen and in this manual use AVHershey Simplex, Stewart C. Russell's font (CC0 / WTFPL) from Allen V. Hershey's stroke fonts.
- **The MPC port** is by {{vendor}}.

CHIMERA MPC is an unofficial, independent port. Jameson Hodge did not make or endorse it, and he kindly allowed the name and the look. Akai and MPC are trademarks of their owners, who have no tie to CHIMERA MPC and do not endorse it.

## Tip jar

CHIMERA MPC is free. If it ends up on your tracks, you can leave a tip at [ko-fi.com/anthonytheinventor](https://ko-fi.com/anthonytheinventor).
