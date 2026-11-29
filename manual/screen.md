<!--
screen.md - one entry per item on the screen that is not a control (the lettered markers on the
page openers that do not stand for a parameter). tools/make_manual.py stops if one is missing.

Keys
    title:   the name in the legend and the entry (required)
    what:    what it shows (required). Lines that start with "- " become a list.
    note:    anything else worth knowing
-->

## head
title: The vocal tract
what: A full head in profile, facing the controls. The tongue (green), the jaw (red), the lips (pink), the soft palate (white) and the larynx each move on their own. The engine's own outlines draw every part.
- In Sing, Speak and Beatbox every part follows the voice. In Play each knob moves its own part, so you see what you shape.
- The amber lines across the mouth and throat glow brighter as the voice gets louder and go dark when it is silent.
- The caption over it names the body: ADULT MALE, ADULT FEMALE, CHILD or BLEND.

## readouts
title: Jaw, Lips and Velum readouts
what: Under the chin on the PLAY page: the Jaw and Lips Open settings in centimeters, and the soft palate's opening. VELUM says SHUT while the soft palate closes off the nose.
- They follow their knobs, and the vowel pad when it moves them.

## now-next-sing
title: NOW and NEXT
what: In Sing, NOW shows the syllable just sung and NEXT the syllable the next note sings.
- A vowel that carries on to the next note (a `-` or `~` between spaces in the lyrics) shows as its syllable with a `~`.
- They show only while Mode is Sing.

## now-next-speak
title: NOW and NEXT
what: In Speak, NOW shows the line just said and NEXT the line the next note says.
- A line longer than the screen's 31 characters ends in "…".
- They show only while Mode is Speak.

## credit
title: The credit
what: The voice is CHIMERA, by Jameson Hodge (MIT). The MPC port is by anthonytheinventor.

## last-note
title: LAST NOTE
what: The note last played, by name and number. One tap on a pad shows the note it sends.

## learn-pad-1
title: LEARN PAD 1
what: For a chromatic pad layout. Tap it, then hit pad 1: that note becomes Pad 1 Note, and pads 2 to 16 follow a semitone apart.
- A 37 picks Classic, the classic MPC layout.

## learn-all
title: LEARN ALL 16
what: For any pad layout. Tap it, then hit pads 1 to 16 in turn. The square whose pad to hit next stays lit.
- CHIMERA MPC keeps each pad's note for its own square, so a key, a scale or another bank works too. Pad 1 Note then says Custom.
- Hit a pad twice by mistake and it still counts once.

## vowel-pad
title: The vowel chart
what: CHIMERA's reference vowels, each at the spot its first two formants give it. Drag across the chart to set Front (left and right) and Open (up and down) at once; the vowel blends from the vowels around the dot.
- Left is front, down is open, as on a phonetician's vowel chart.
- The knobs on PLAY and VOWEL move with it.
