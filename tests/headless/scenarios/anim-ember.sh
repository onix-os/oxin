#!/bin/sh
# A window burns away as it closes, and back out of the ash as it opens
# (kine's ember). The one window's box with its border is x 20..1259,
# y 20..699. The burn starts at the bottom: half-way, whatever its noise,
# the bottom third has more burnt away (black) and less of the window left
# than the top third, and the edge between glows orange and yellow. Opening
# plays it backwards, so there too the top is back before the bottom. wlroots
# can't draw any of that, so there the window is just there, and then just
# gone.
# gpu: also
. "$TESTS/lib.sh"
top() { check same "$OUT/$1.ppm" 30 30 1220 220 "$2"; }
bottom() { check same "$OUT/$1.ppm" 30 470 1220 220 "$2"; }
hot() { check hot "$OUT/$1.ppm" 20 20 1240 680; }
more() { if [ "$1" -gt "$2" ]; then echo more; else echo "$1 not more than $2"; fi; }

home
foot sh -c 'sleep 300' &
sleep 2; shot opening
sleep 3; shot open
window=$(check pixel "$OUT/open.ppm" 640 360)
0xinctl dispatch close
sleep 1.5; shot closing
sleep 3; shot closed
expect "nothing glows once open" "$(hot open)" 0
expect "gone at the end" "$(check pixel "$OUT/closed.ppm" 640 360)" 0,0,0
if [ "${OXIN_RENDERER:-}" = own ]; then
    expect "closing: more of the top left" "$(more "$(top closing "$window")" "$(bottom closing "$window")")" more
    expect "closing: more of the bottom burnt" "$(more "$(bottom closing 0,0,0)" "$(top closing 0,0,0)")" more
    expect "closing: the edge glows" "$(more "$(hot closing)" 200)" more
    expect "opening: the top back first" "$(more "$(top opening "$window")" "$(bottom opening "$window")")" more
    expect "opening: the edge glows" "$(more "$(hot opening)" 200)" more
else
    expect "there at once" "$(check pixel "$OUT/opening.ppm" 640 360)" "$window"
    expect "gone at once" "$(check pixel "$OUT/closing.ppm" 640 360)" 0,0,0
fi
finish
