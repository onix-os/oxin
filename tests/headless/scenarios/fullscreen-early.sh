#!/bin/sh
# A window that asks for fullscreen before its first commit (here
# grabkeys, as a game or video player may) must not abort 0xin: it waits for
# the window to map, and it opens fullscreen then (the whole 1280x720 output,
# not a tile inside the gaps).
. "$TESTS/lib.sh"
WAYLAND_DEBUG=1 "$GRABKEYS" 30 fullscreen > /dev/null 2> "$OUT/early.wl" &
sleep 1.5
expect "0xin still answering" "$(0xinctl workspaces > /dev/null 2>&1 && echo yes || echo no)" yes
expect "opened fullscreen" "$(last_size early)" "1280, 720"
finish
