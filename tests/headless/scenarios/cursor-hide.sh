#!/bin/sh
# oxin.cursor.hide_after: the cursor hides once the pointer has gone unused
# that long, and comes back when it moves. What an app sets while it is
# hidden (foot's text cursor) waits, and shows when it comes back.
. "$TESTS/lib.sh"
# Whether the cursor shows at layout x,y: yes or no.
shows() {
    grim -c -t ppm "$OUT/$1.ppm"
    white=$(check white "$OUT/$1.ppm" "$2" "$3" 30 30)
    if [ "$white" -gt 10 ]; then echo yes; else echo no; fi
}
home
"$GRABKEYS" 60 > /dev/null & sleep 1.5          # left, sets no cursor: the arrow
P 300 300
expect "shows while used" "$(shows 01-used 300 300)" yes
sleep 1.5
expect "hidden once unused" "$(shows 02-idle 300 300)" no
P 10 10
expect "back when moved" "$(shows 03-moved 310 310)" yes
sleep 0.4; P 10 10              # over a second since it came back, but moved
expect "moving keeps it up" "$(shows 04-kept 320 320)" yes
sleep 1.5
foot sh -c 'sleep 300' & sleep 1.5              # right, focused; not entered yet
P 640 0                                         # over foot, which sets its own
expect "an app's own cursor shows" "$(shows 05-foot 960 320)" yes
sleep 1.5
expect "and hides like ours" "$(shows 06-foot-idle 960 320)" no
finish
