#!/bin/sh
# Mod+drag a tiled window onto an empty monitor (it fills it), then another
# beside it there.
# outputs: 2
. "$TESTS/lib.sh"
home; P 300 300
term; term                            # A left (under the pointer), B right
hold_super 2500                       # A onto monitor 2 (1920,360)
(sleep 1.0; shot mid1) &
$VPTR p s 100 m 400 0 s 50 m 400 0 s 50 m 400 0 s 50 m 420 60 s 1500 r
sleep 2; shot on-monitor-2
P -1300 0                             # onto B
hold_super 2500                       # B to A's left part (1350,360)
(sleep 1.0; shot mid2) &
$VPTR p s 100 m 300 0 s 50 m 430 0 s 1500 r
sleep 2; shot left-of-a
expect_preview mid1 1300,20,1240,680
expect_focus on-monitor-2 out2-LB,out2-LT,out2-RB,out2-RT
expect_preview mid2 1306,26,604,668
expect_focus left-of-a out2-LB,out2-LT
expect_log "dropped onto monitor 2" "dropped window onto workspace 2"
expect "monitor 1 empty" "$(0xinctl workspaces | grep -c '^workspace 1 empty')" 1
finish
