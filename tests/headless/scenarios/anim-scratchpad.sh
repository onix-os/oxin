#!/bin/sh
# A scratchpad hides and comes back as a window closes and opens: in the
# rain, on our renderer. Mid-way the rain falls over it; at the end it is
# gone, or there, with no rain left. wlroots can't draw that, so there it
# is just gone, and just back.
# gpu: also
. "$TESTS/lib.sh"
rain() { check green "$OUT/$1.ppm" 0 0 1280 720; }

home
0xinctl scratchpad pad; sleep 4.5      # started, and rained in
shot shown
window=$(check pixel "$OUT/shown.ppm" 640 360)
0xinctl scratchpad pad                 # hide it
sleep 1.5; shot hiding
sleep 3; shot hidden
0xinctl scratchpad pad                 # bring it back
sleep 1; shot showing
sleep 3.5; shot back
expect "shown, no rain left" "$(rain shown)" 0
expect "hidden at the end" "$(check pixel "$OUT/hidden.ppm" 640 360) $(rain hidden)" "0,0,0 0"
expect "back at the end" "$(check pixel "$OUT/back.ppm" 640 360) $(rain back)" "$window 0"
if [ "${OXIN_RENDERER:-}" = own ]; then
    if [ "$(rain hiding)" -gt 300 ]; then got=raining; else got="$(rain hiding) green"; fi
    expect "hiding: it rains" "$got" raining
    if [ "$(rain showing)" -gt 300 ]; then got=raining; else got="$(rain showing) green"; fi
    expect "showing: it rains" "$got" raining
else
    expect "gone at once" "$(check pixel "$OUT/hiding.ppm" 640 360)" 0,0,0
    expect "back at once" "$(check pixel "$OUT/showing.ppm" 640 360)" "$window"
fi
finish
