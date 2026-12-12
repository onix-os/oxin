#!/bin/sh
# A closing window fades and shrinks out. A second after it closed, our
# renderer still draws it, see-through and smaller: its middle darker than
# it was, the edge of its box (the left border, x 20..25) already left
# behind. wlroots can't draw that, so there it is just gone. Closing a
# window that is still opening, and quitting while one closes, break
# nothing.
# gpu: also
. "$TESTS/lib.sh"
home
term; sleep 2                         # opened all the way
shot open
middle_open=$(check pixel "$OUT/open.ppm" 640 360 | cut -d, -f1)
0xinctl dispatch close
sleep 1; shot mid
sleep 3; shot end
middle_mid=$(check pixel "$OUT/mid.ppm" 640 360 | cut -d, -f1)
expect "gone at the end" "$(check pixel "$OUT/end.ppm" 640 360)" 0,0,0
if [ "${OXIN_RENDERER:-}" = own ]; then
    if [ "$middle_mid" -gt 0 ] && [ "$middle_mid" -lt "$middle_open" ]; then got=fading; else got="$middle_mid of $middle_open"; fi
    expect "see-through mid-way" "$got" fading
    expect "smaller mid-way" "$(check pixel "$OUT/mid.ppm" 22 360)" 0,0,0
else
    expect "gone at once" "$middle_mid" 0
fi
foot sh -c 'sleep 300' & sleep 0.5    # still opening...
0xinctl dispatch close                # ...when it closes
sleep 0.5
finish                                # and 0xin quits while it fades
