#!/bin/sh
# tile_resize = false: Mod+right-click on a tiled window reaches the app;
# floating windows still resize.
. "$TESTS/lib.sh"
home; P 100 300
term_logged A                         # tiled, full output
hold_super 1500
$VPTR P s 100 m -50 0 s 300 R
sleep 1.2
term_logged F --app-id floaty         # floating, centred
P 550 0                               # onto it
before=$(last_size F)
hold_super 1500
$VPTR P s 100 m 50 0 s 50 m 50 0 s 300 R
sleep 1.2
expect "A got the right-click" "$(grep -cE 'wl_pointer#[0-9]+\.button\([0-9]+, [0-9]+, 273' "$OUT/A.wl")" 2
expect "floating before" "$before" "598, 668"
expect "floating after" "$(last_size F)" "698, 668"
finish
