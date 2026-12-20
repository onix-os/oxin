#!/bin/sh
# Sharing one window (ext-foreign-toplevel-list, toplevel capture): the
# windows are listed by app id and title, and capturing one gives that
# window alone at its own size, without its border or what overlaps it,
# on a workspace out of sight too. A window that closes leaves the list.
# Not on the GPU: 0xin's own renderer has no part in it (wlroots draws the
# capture), and there grim picks a 3-byte format whose padded rows wlroots
# refuses for this width.
. "$TESTS/lib.sh"
x11() { name=$1; shift; "$X11WIN" "$@" > "$OUT/$name.x11" 2>&1 & sleep 2; }
# The list's identifier for the window with app id $1.
ident() {
    lswt -j | python3 -c 'import json, sys
for t in json.load(sys.stdin)["toplevels"]:
    if t.get("app-id") == sys.argv[1]:
        print(t["identifier"]); break' "$1"
}
# How many listed windows have app id $1.
listed() { lswt -j | python3 -c 'import json, sys
print(sum(t.get("app-id") == sys.argv[1] for t in json.load(sys.stdin)["toplevels"]))' "$1"; }
# Capture the window with app id $1 to $OUT/$2.ppm.
grab() { grim -T "$(ident "$1")" -t ppm "$OUT/$2.ppm"; }

home; P 300 300
x11 a --class sharee                  # green, on the left
term                                  # foot on the right, focused
lswt -j > "$OUT/list.json"
expect "the X11 window is listed" "$(listed sharee)" 1
expect "foot is listed" "$(listed foot)" 1
grab sharee 01-x11
expect "its own size" "$(check size "$OUT/01-x11.ppm")" "598,668"
expect "that window alone, no border" \
    "$(check same "$OUT/01-x11.ppm" 0 0 598 668 32,192,64)" 399464
grab foot 02-foot
expect "foot's capture is foot's" \
    "$(check same "$OUT/02-foot.ppm" 0 0 598 668 32,192,64)" 0
0xinctl dispatch workspace 2; sleep 0.5
grab sharee 03-hidden
expect "out of sight, still captured" \
    "$(check same "$OUT/03-hidden.ppm" 0 0 598 668 32,192,64)" 399464
0xinctl dispatch workspace 1; sleep 0.5
P 700 0; P -700 0                     # over foot, back onto the X11 window
0xinctl dispatch close; sleep 1
expect "a closed window leaves the list" "$(listed sharee)" 0
finish
