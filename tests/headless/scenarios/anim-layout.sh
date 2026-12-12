#!/bin/sh
# A window glides to its new place: once A closes, B goes from the right
# half to the whole screen. A second in, its border is somewhere in
# between; at the end, where it would have jumped to. Off, it jumps. On our
# own renderer the border goes round the box B is drawn in, stretched; when
# wlroots draws, round B at its own size, already the whole width.
# variants: on off
# gpu: also
. "$TESTS/lib.sh"
home
term_logged A; term_logged B          # A (20..629), B (650..1259), B focused
sleep 3.5                             # A's own glide to the left half is over
0xinctl dispatch focus left           # close A: B takes its place
0xinctl dispatch close
sleep 1; shot mid
sleep 3; shot end
box=$(check bbox "$OUT/mid.ppm")
left=$(echo "$box" | cut -d, -f1)
right=$(echo "$box" | cut -d, -f3)
case $VARIANT in
on)
    if [ "$left" -gt 20 ] && [ "$left" -lt 650 ]; then got=between; else got=$box; fi
    expect "mid-way" "$got" between
    # B grows as it goes left, so the right edge of the box it is drawn in
    # stays put. At its own size, already the whole width, it would run off
    # the screen (1279).
    if [ "${OXIN_RENDERER:-}" = own ]; then
        expect "border round the drawn box" "$right" 1259
    fi ;;
off)
    expect "jumped" "$left" 20 ;;
esac
expect_box end 20,20,1259,699
finish
