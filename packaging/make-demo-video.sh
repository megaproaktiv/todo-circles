#!/bin/bash
# Records the scripted walkthrough and turns it into the demo video,
# two short animated clips and the README pictures in docs/.
# Needs ffmpeg (brew install ffmpeg). Uses example data only, never your tasks.
set -euo pipefail
cd "$(dirname "$0")/.."

REC="target/demo"
DOCS="docs"
FPS=30

cargo build --release
mkdir -p "$REC" "$DOCS/img"
target/release/circle-todo --record "$REC"

# Full walkthrough video (H.264, plays everywhere).
ffmpeg -y -loglevel error -framerate $FPS -i "$REC/frames/frame_%05d.png" \
    -c:v libx264 -pix_fmt yuv420p -crf 22 -movflags +faststart \
    "$DOCS/circle-todo-demo.mp4"

# Short clips for the README: time-lapse growth, and a daily task dragged into the week.
clip() { # name first_frame last_frame
    ffmpeg -y -loglevel error -start_number "$2" -framerate $FPS -i "$REC/frames/frame_%05d.png" \
        -frames:v $(( $3 - $2 + 1 )) \
        -vf "fps=12,scale=640:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=bayer:bayer_scale=4" \
        "$DOCS/img/$1.gif"
}
clip growth 345 560
clip move-to-week 605 770

cp -f "$REC"/stills/*.png "$DOCS/img/"
echo "Done: $DOCS/circle-todo-demo.mp4 and $DOCS/img/"
