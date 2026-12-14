#!/bin/sh
# A window opens and closes in the rain. The one window's box with its
# border is x 20..1259, y 20..699: 37 rows of cells. Whatever the columns'
# random starts and speeds, a third of the way into opening every head is
# between rows 15 and 36 (the top row plain window, the bottom one not yet),
# and half-way into closing every head is between rows 11 and 31 (the top
# row gone, the bottom one still there). wlroots can't draw any of that, so
# there the window is just there, and then just gone.
# gpu: also
. "$TESTS/lib.sh"
inside() { check green "$OUT/$1.ppm" 20 20 1240 680; }

home
foot sh -c 'sleep 300' &
sleep 1; shot opening
sleep 3.5; shot open
window=$(check pixel "$OUT/open.ppm" 640 30)
0xinctl dispatch close
sleep 1.5; shot closing
sleep 3; shot closed
expect "no rain once open" "$(inside open)" 0
expect "gone at the end" "$(check pixel "$OUT/closed.ppm" 640 360)" 0,0,0
expect "no rain once closed" "$(inside closed)" 0
if [ "${OXIN_RENDERER:-}" = own ]; then
    expect "opening: the top is uncovered" "$(check pixel "$OUT/opening.ppm" 640 30)" "$window"
    if [ "$(check pixel "$OUT/opening.ppm" 640 688)" = "$window" ]; then got=shown; else got="not yet"; fi
    expect "opening: the bottom not yet" "$got" "not yet"
    if [ "$(inside opening)" -gt 500 ]; then got=raining; else got="$(inside opening) green"; fi
    expect "opening: it rains" "$got" raining
    if [ "$(check pixel "$OUT/closing.ppm" 640 30)" = "$window" ]; then got=there; else got=gone; fi
    expect "closing: the top is gone" "$got" gone
    expect "closing: the bottom is still there" "$(check pixel "$OUT/closing.ppm" 640 688)" "$window"
    if [ "$(inside closing)" -gt 500 ]; then got=raining; else got="$(inside closing) green"; fi
    expect "closing: it rains" "$got" raining
else
    expect "there at once" "$(check pixel "$OUT/opening.ppm" 640 688)" "$window"
    expect "gone at once" "$(check pixel "$OUT/closing.ppm" 640 688)" 0,0,0
fi
finish
