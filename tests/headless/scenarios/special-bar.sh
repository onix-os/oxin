#!/bin/sh
# A bar (a top-layer surface, from gtk-layer-shell's demo, down the left
# edge) stays over its monitor's special workspace while that is open: not
# dimmed with what is behind, and it can be clicked, its menu showing over
# the special. A fullscreen window covers it all the same, in the special
# and out of it.
# gpu: also
. "$TESTS/lib.sh"
bar() { check pixel "$OUT/$1.ppm" 40 680; }
# yes/no: whether the pixel at $2,$3 in screenshot $1 is near white (a menu).
light() { check pixel "$OUT/$1.ppm" "$2" "$3" | awk -F, '{print ($1 > 200 && $2 > 200 && $3 > 200) ? "yes" : "no"}'; }

"$LAYER_DEMO" -l t -a ltb -e &
sleep 4
term                                  # A, beside the bar
shot before
plain=$(bar before)

0xinctl dispatch special; sleep 0.5
shot special
if [ "$(check pixel "$OUT/special.ppm" 640 360)" = "$(check pixel "$OUT/before.ppm" 640 360)" ]; then
    got="not dimmed"; else got=dimmed; fi
expect "A dimmed behind the special" "$got" dimmed
expect "the bar not dimmed" "$(bar special)" "$plain"
expect "no menu yet" "$(light special 180 196)" no
home; P 63 142
$VPTR p s 100 r                       # "Popup menu"
sleep 1.2
shot menu
expect "its menu shows over the special" "$(light menu 180 196)" yes
P 600 0
$VPTR p s 100 r                       # click away: the menu goes
sleep 0.8

term                                  # S, in the special
0xinctl dispatch fullscreen; sleep 0.8
shot full
if [ "$(bar full)" = "$plain" ]; then got=shown; else got=covered; fi
expect "a fullscreen window in the special covers it" "$got" covered

0xinctl dispatch special; sleep 0.5   # closed: A again
shot closed
expect "the bar as it was" "$(bar closed)" "$plain"
0xinctl dispatch fullscreen; sleep 0.8
shot normal-full
if [ "$(bar normal-full)" = "$plain" ]; then got=shown; else got=covered; fi
expect "a fullscreen window out of it covers it" "$got" covered
finish
