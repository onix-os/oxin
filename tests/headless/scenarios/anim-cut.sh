#!/bin/sh
# A window moved to the workspace on the monitor next door glides over,
# and only shows on the monitor it is going to: half-way, nothing of it is
# on monitor 1 (x 0..1279), while it is on its way into monitor 2. Our own
# renderer cuts it to that monitor (`anim::bounds`); wlroots can't, so there
# it shows on both on the way, and only where it ends up is checked.
# outputs: 2
# gpu: also
. "$TESTS/lib.sh"
# Lit pixels on monitor 1, clear of the pointer in its top-left corner.
on1() { check lit "$OUT/$1.ppm" 40 40 1200 640; }
on2() { check lit "$OUT/$1.ppm" 1280 0 1280 720; }
more() { if [ "$1" -gt "$2" ]; then echo more; else echo "$1 not more than $2"; fi; }

home
term                                  # on monitor 1: 20..1259
sleep 3.5                             # its opening glide is over
before=$(shot before; on1 before)
0xinctl dispatch move_to_workspace 2 follow=false
sleep 1; shot mid
sleep 3; shot end
expect "on monitor 1 at first" "$(more "$before" 100000)" more
expect "ends on monitor 2" "$(more "$(on2 end)" 100000)" more
expect "and not on monitor 1" "$(on1 end)" 0
if [ "${OXIN_RENDERER:-}" = own ]; then
    expect "half-way: nothing of it on monitor 1" "$(on1 mid)" 0
    expect "half-way: on its way into monitor 2" "$(more "$(on2 mid)" 1000)" more
fi
finish
