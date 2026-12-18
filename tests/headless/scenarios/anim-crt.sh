#!/bin/sh
# A window opens and closes like a tube switching on and off (kine's
# CrtCollapse). The one window's box with its border is x 20..1259,
# y 20..699, centred on 640, 360. A second into closing (of three) it is
# squashed to a band a few dozen rows high through the middle, a little
# wider than it was (past its left edge at 20), washed almost white, every
# other row darker: the scanlines. Opening plays that backwards from a dot:
# a second in, it is a thin line through the middle, nothing above it.
# wlroots can't draw any of that, so there the window is just there, and
# then just gone.
# gpu: also
. "$TESTS/lib.sh"
red() { check pixel "$OUT/$1.ppm" "$2" "$3" | cut -d, -f1; }

home
foot sh -c 'sleep 300' &
sleep 1; shot opening
sleep 3.5; shot open
window=$(check pixel "$OUT/open.ppm" 640 30)
0xinctl dispatch close
sleep 1; shot closing
sleep 3; shot closed
expect "gone at the end" "$(check pixel "$OUT/closed.ppm" 640 360)" 0,0,0
if [ "${OXIN_RENDERER:-}" = own ]; then
    expect "opening: nothing above the line" "$(check pixel "$OUT/opening.ppm" 640 300)" 0,0,0
    if [ "$(red opening 640 360)" -gt 30 ]; then got=lit; else got=dark; fi
    expect "opening: the line through the middle is lit" "$got" lit
    expect "closing: the top is gone" "$(check pixel "$OUT/closing.ppm" 640 30)" 0,0,0
    expect "closing: squashed" "$(check pixel "$OUT/closing.ppm" 640 300)" 0,0,0
    lit=$(red closing 640 360)
    if [ "$lit" -gt "$(echo "$window" | cut -d, -f1)" ]; then got=brighter; else got="$lit"; fi
    expect "closing: washed towards white" "$got" brighter
    a=$(red closing 640 359) b=$(red closing 640 360) c=$(red closing 640 361)
    if [ $((a - b)) -gt 50 ] || [ $((b - a)) -gt 50 ]; then
        if [ $((b - c)) -gt 50 ] || [ $((c - b)) -gt 50 ]; then got=scanlines; else got="$a $b $c"; fi
    else got="$a $b $c"; fi
    expect "closing: every other row darker" "$got" scanlines
    if [ "$(red closing 10 360)" -gt 30 ]; then got=wider; else got="not wider"; fi
    expect "closing: wider than it was" "$got" wider
else
    expect "there at once" "$(check pixel "$OUT/opening.ppm" 640 300)" "$window"
    expect "gone at once" "$(check pixel "$OUT/closing.ppm" 640 360)" 0,0,0
fi
finish
