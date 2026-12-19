#!/bin/sh
# A window comes apart in cells that lift off and evaporate as it closes,
# and settles back out of them as it opens (kine's dissolve). The one
# window's box with its border is x 200..1079, y 200..519, with nothing
# above it. Mid-way, whatever the columns' random starts, cells have risen
# into the room above it (y 92..199), and they and their wake are washed
# in the tint, pure green here. wlroots can't draw any of that, so there the
# window is just there, and then just gone.
# gpu: also
. "$TESTS/lib.sh"
above() { check lit "$OUT/$1.ppm" 200 92 880 100; }
tinted() { check green "$OUT/$1.ppm" 200 92 880 428; }
more() { if [ "$1" -gt "$2" ]; then echo more; else echo "$1 not more than $2"; fi; }

home
foot sh -c 'sleep 300' &
sleep 2; shot opening
sleep 3; shot open
window=$(check pixel "$OUT/open.ppm" 640 360)
0xinctl dispatch close
sleep 1; shot closing
sleep 3.5; shot closed
expect "nothing above once open" "$(above open)" 0
expect "no tint once open" "$(tinted open)" 0
expect "gone at the end" "$(check pixel "$OUT/closed.ppm" 640 360)" 0,0,0
expect "nothing left above at the end" "$(above closed)" 0
if [ "${OXIN_RENDERER:-}" = own ]; then
    expect "closing: cells rise above it" "$(more "$(above closing)" 300)" more
    expect "closing: washed in the tint" "$(more "$(tinted closing)" 300)" more
    expect "opening: cells come down into it" "$(more "$(above opening)" 300)" more
    expect "opening: washed in the tint" "$(more "$(tinted opening)" 300)" more
else
    expect "there at once" "$(check pixel "$OUT/opening.ppm" 640 360)" "$window"
    expect "gone at once" "$(check pixel "$OUT/closing.ppm" 640 360)" 0,0,0
fi
finish
