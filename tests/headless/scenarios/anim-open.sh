#!/bin/sh
# A window fades and grows in as it opens. A second in, our renderer draws
# it see-through and smaller: its middle darker than at the end, and the
# edge of its full box (the left border, x 20..25) not reached yet. wlroots
# can't draw that, so there it is just there at once.
# gpu: also
. "$TESTS/lib.sh"
home
foot sh -c 'sleep 300' &
sleep 1; shot mid
sleep 3.5; shot end
middle_mid=$(check pixel "$OUT/mid.ppm" 640 360 | cut -d, -f1)
middle_end=$(check pixel "$OUT/end.ppm" 640 360 | cut -d, -f1)
expect "border at the end" "$(check pixel "$OUT/end.ppm" 22 360)" 255,0,0
if [ "${OXIN_RENDERER:-}" = own ]; then
    if [ "$middle_mid" -gt 0 ] && [ "$middle_mid" -lt "$middle_end" ]; then got=fading; else got="$middle_mid of $middle_end"; fi
    expect "see-through mid-way" "$got" fading
    expect "smaller mid-way" "$(check pixel "$OUT/mid.ppm" 22 360)" 0,0,0
else
    expect "there at once" "$middle_mid" "$middle_end"
    expect "full size at once" "$(check pixel "$OUT/mid.ppm" 22 360)" 255,0,0
fi
finish
