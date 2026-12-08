#!/bin/sh
# Mod+drag a tiled window beside another on the same workspace; the preview
# shows exactly where it lands, also when the target grows as the dragged
# window leaves its side.
. "$TESTS/lib.sh"
home; P 300 300
term; term                            # A left (under the pointer), B right
hold_super 2500                       # A to B's right edge (1200,360)
(sleep 1.0; shot mid1) &
$VPTR p s 100 m 200 0 s 50 m 200 0 s 50 m 200 0 s 50 m 300 60 s 1500 r
sleep 2; shot right
hold_super 2500                       # A to B's bottom part (325,650)
(sleep 1.0; shot mid2) &
$VPTR p s 100 m -400 100 s 50 m -475 190 s 1500 r
sleep 2; shot below
expect_preview mid1 656,26,598,668
expect_focus right out1-RB,out1-RT
expect_preview mid2 26,370,1228,324
expect_focus below out1-LB,out1-RB
expect_log "dropped right" "dropped window Right of another"
expect_log "dropped below" "dropped window Down of another"
finish
