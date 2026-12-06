#!/bin/bash
# readme_frames.sh - GPU Face's 3D head for README's pictures (tools/make_readme_images.py --gpu).
#
#   tools/live_face/readme_frames.sh <out folder>
#
# Plays README's script through the engine (engine/examples/rich_lists.rs, RICH_SCRIPT=readme) twice:
# the head held at one turn (for the page stills) and turning gently (wave, for the hero), then draws
# every frame with GPU Face's own GPU code (tools/live_face/rich_render.cpp) on Mesa's software
# renderer in WSL. Writes <out>/still/*.ppm, <out>/wave/*.ppm and <out>/notes.json (the shot count at
# each sung note's start in the hero, and the stills' turn for the BODY page's Turn knob). Run from
# Git Bash on Windows with WSL, g++ and Mesa installed.
set -euo pipefail
STILL_TURN=50   # degrees: far enough round that the stills read as a 3D head, the mouth still in view
mkdir -p "${1:?usage: readme_frames.sh <out folder>}"
OUT=$(cd "$1" && pwd -W)   # a Windows path: cargo runs on Windows
P=$(cd "$(dirname "$0")/../.." && pwd)
for view in still wave; do
    turn=$STILL_TURN; [ $view = wave ] && turn=wave
    mkdir -p "$OUT/$view"
    (cd "$P/engine" && RICH_SCRIPT=readme RICH_3D=$turn RICH_OUT="$OUT/$view" cargo run --release -q --example rich_lists) \
        | grep '^{"hero_notes"' | sed "s/}\$/, \"still_turn\": $STILL_TURN}/" > "$OUT/notes.json"
done
WP=$(wsl -e wslpath -u "$(cd "$P" && pwd -W)")
WO=$(wsl -e wslpath -u "$OUT")
MSYS_NO_PATHCONV=1 wsl -e bash -c "
set -e
B=/tmp/chimera-readme-render; mkdir -p \$B
g++ -O2 -std=c++17 -I'$WP/src' -o \$B/rich_render '$WP/tools/live_face/rich_render.cpp' -ldl -lpthread
for view in still wave; do
    rm -f '$WO'/\$view/*.ppm
    LIBGL_ALWAYS_SOFTWARE=1 \$B/rich_render '$WO'/\$view/rich_lists.bin '$WO'/\$view 1 | tail -1
done"
echo "readme_frames: $OUT/still, $OUT/wave, $OUT/notes.json"
