#!/bin/sh
# Trading places across monitors: A takes the second monitor, the window
# there takes A's old tile.
# outputs: 2
. "$TESTS/lib.sh"
home; P 300 300
term; term                            # A left, B right
P 1620 0
term_logged C                         # C fills monitor 2
P -1620 0                             # back onto A
hold_super 2500
$VPTR p s 100 m 800 30 s 50 m 820 30 s 1000 r   # to (1920,360), C's middle
sleep 2; shot result
expect_log "traded places" "dropped window in place of another on workspace 2"
expect "C's size" "$(last_size C)" "598, 668"
expect_focus result out2-LB,out2-LT,out2-RB,out2-RT
finish
