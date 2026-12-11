#!/bin/sh
# An unplugged monitor takes its layer surfaces (bars, wallpapers) with it:
# their clients are told `closed`, and make new ones for whichever monitor
# they want next. Kept, they would point at the gone output, which a monitor
# plugged in later can be given again.
# outputs: 2
. "$TESTS/lib.sh"
closed() { grep -cE 'zwlr_layer_surface_v1#[0-9]+\.closed\(' "$OUT/bg.wl"; }
WAYLAND_DEBUG=1 swaybg -o HEADLESS-2 -c '#ff00ff' 2> "$OUT/bg.wl" & sleep 1.5
expect "open while plugged" "$(closed)" 0
0xinctl headless-output remove HEADLESS-2; sleep 1
expect "closed on unplug" "$(closed)" 1
0xinctl headless-output add 1280x720; sleep 1.5
expect "0xin still answering" "$(0xinctl workspaces > /dev/null 2>&1 && echo yes || echo no)" yes
finish
