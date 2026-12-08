#!/bin/sh
# Mod+drag moves a floating window; when the drag ends the window gets enter
# again and its own cursor replaces the grab hand.
. "$TESTS/lib.sh"
home; P 300 300
term                                  # tiled, full output
term_logged F --app-id floaty         # floating, centred
P 300 0                               # onto the floating window (x=600)
shot before
hold_super 2500
$VPTR p s 100 m 50 0 s 50 m 50 0 s 50 m 50 0 s 300 r
sleep 2.5
shot after
grim -c -t ppm "$OUT/cursor.ppm"
expect_box before 335,20,944,699
expect_box after 485,20,1094,699
expect "enters" "$(grep -cE 'wl_pointer#[0-9]+\.enter' "$OUT/F.wl")" 2
# The I-beam is a thin cursor; the grab hand would cover far more white.
cur=$(check white "$OUT/cursor.ppm" 720 270 60 60)
expect "own cursor back" "$([ "$cur" -lt 100 ] && echo yes || echo "no ($cur white px)")" yes
finish
