#!/bin/sh
# A bar's menus (popups on a layer surface, from gtk-layer-shell's demo):
# from a bottom-layer bar they paint over the windows, a submenu included;
# near the screen's edge they are moved back onto it.
. "$TESTS/lib.sh"
# yes/no: whether the pixel at $2,$3 in screenshot $1 is near white (a menu).
light() { check pixel "$OUT/$1.ppm" "$2" "$3" | awk -F, '{print ($1 > 200 && $2 > 200 && $3 > 200) ? "yes" : "no"}'; }
# The x of the $2-th popup configure in client log $1.
popup_x() { grep -oE 'xdg_popup#[0-9]+\.configure\(-?[0-9]+' "$OUT/$1.wl" | sed -n "$2p" | grep -oE '\-?[0-9]+$'; }

# A bar down the left edge, in the bottom layer, with a window beside it.
# Its menu opens past the bar's edge, and the submenu well over the window.
WAYLAND_DEBUG=1 "$LAYER_DEMO" -l b -a ltb -e 2> "$OUT/left.wl" & demo=$!
sleep 4
term
shot left-closed
home; P 63 142
$VPTR p s 100 r                       # "Popup menu"
sleep 1.2
P 30 27                               # hover "Nested popup"
sleep 1.5
shot left-open
expect "window there before" "$(light left-closed 340 180)" no
expect "submenu over the window" "$(light left-open 340 180)" yes
expect "menu over the window's edge" "$(light left-open 180 196)" yes
kill $demo; sleep 1

# The same bar on the right edge, in the top layer: the menu would run off
# the screen, so it slides left, and the submenu flips to the left.
WAYLAND_DEBUG=1 "$LAYER_DEMO" -l t -a rtb -e 2> "$OUT/right.wl" &
sleep 4
home; P 1195 142
$VPTR p s 100 r
sleep 1.2
P -33 27
sleep 1.5
shot right-open
expect "menu kept on screen" "$([ "$(popup_x right 1)" -lt 0 ] && echo yes || echo "no ($(popup_x right 1))")" yes
expect "submenu flipped left" "$([ "$(popup_x right 2)" -lt 0 ] && echo yes || echo "no ($(popup_x right 2))")" yes
expect "submenu shown" "$(light right-open 1080 180)" yes
finish
