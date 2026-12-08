#!/bin/sh
# A window that moves during a drag in it (its neighbour closes, it jumps to
# full width) keeps getting coordinates for where it is now.
. "$TESTS/lib.sh"
home; P 900 300
term_for 4                            # B: closes itself mid-drag
term_logged A                         # right half, under the pointer
$VPTR p s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 m 5 0 s 300 r
sleep 0.5
expect "A's origin during the drag" "$(check origins "$OUT/A.wl" 900 5)" "656 26"
finish
