#!/bin/sh
# A layer-shell background surface shows under the windows.
. "$TESTS/lib.sh"
swaybg -c '#ff00ff' & sleep 1.5
term
shot with-window
# swaybg stretches a tiny buffer, which the software renderer blends towards
# the edges: look for magenta, not an exact value.
px=$(check pixel "$OUT/with-window.ppm" 5 5)
expect "background layer in the gap" "$(echo "$px" | awk -F, '{print ($1 > 30 && $2 == 0 && $1 == $3) ? "magenta" : $0}')" magenta
finish
