#!/bin/sh
# The pointer. An app asks for its cursor by name (cursor-shape-v1), drawn
# from our theme. Entering another app's window shows the arrow, not what
# the last app left: here foot hides the pointer while typing, and grabkeys,
# which never sets a cursor, must still show one.
. "$TESTS/lib.sh"
# A keyboard all along, so foot has a keymap when it is typed into.
wtype -s 30000 & sleep 0.5
home
"$GRABKEYS" 60 > /dev/null & sleep 1.5          # left
WAYLAND_DEBUG=1 foot -o mouse.hide-when-typing=yes sh -c 'cat > /dev/null' 2> "$OUT/foot.wl" &
sleep 1.5                                       # right, focused
P 960 360                                       # over foot
if grep -qE 'wp_cursor_shape_device_v1#[0-9]+\.set_shape\(' "$OUT/foot.wl"; then got=yes; else got=no; fi
expect "foot names its cursor" "$got" yes

key x                                           # foot hides the pointer
grim -c -t ppm "$OUT/hidden.ppm"
expect "hidden over foot" "$(check white "$OUT/hidden.ppm" 960 360 30 30)" 0

P -640 0                                        # onto grabkeys
grim -c -t ppm "$OUT/other.ppm"
white=$(check white "$OUT/other.ppm" 320 360 30 30)
expect "arrow over an app that sets none" "$([ "$white" -gt 10 ] && echo yes || echo "no ($white white px)")" yes
expect_log "Adwaita unless told otherwise" "0xin: cursor theme Adwaita, size 24"
finish
