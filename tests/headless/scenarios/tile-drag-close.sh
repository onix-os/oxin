#!/bin/sh
# The dragged window closes mid-drag: the preview goes, nothing crashes, a
# stray release reaches nobody, and the next drag works.
. "$TESTS/lib.sh"
home; P 300 300
term_for 5                            # A: closes itself mid-drag
term_logged B                         # right
hold_super 3500
(sleep 1.0; shot mid) &
(sleep 2.6; shot after-close) &
$VPTR p s 100 m 400 0 s 50 m 400 60 s 2600 r
sleep 1.5
term                                  # C splits B; pointer over C
hold_super 2000
$VPTR p s 100 m -500 0 s 50 m -500 0 s 400 r   # C to B's left part
sleep 1.5; shot second-drag
expect_preview mid 656,26,598,668
expect_preview after-close none
expect_focus second-drag out1-LB,out1-LT
expect_log "second drag dropped" "dropped window Left of another"
expect "B got no stray button" "$(buttons B)" 0
finish
