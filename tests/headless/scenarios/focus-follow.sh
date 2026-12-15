#!/bin/sh
# A focus key takes the pointer to the window it focuses; when the focused
# window goes (closed, or a scratchpad hidden), focus falls to the window the
# pointer rests on, even under a closing window's copy, not to the next one in
# the workspace's list (which here is always the right tile).
# gpu: also
. "$TESTS/lib.sh"
home; P 1000 300
term; term                            # A1 left, A2 right (focused, under the pointer)
key -M logo -k h -m logo              # focus A1: the pointer goes to its middle
shot 01-key-left
expect_focus 01-key-left out1-LB,out1-LT
P 640 0                               # from A1's middle into A2; unwarped, off its edge
shot 02-into-a2
expect_focus 02-into-a2 out1-RB,out1-RT
P -815 0                              # onto A1, left of where the float will be
term --app-id floaty                  # a float in the middle, focused
shot 03-float
expect_focus 03-float out1-LB,out1-LT,out1-RB,out1-RT
key -M logo -k q -m logo              # close it: the pointer is on A1
shot 04-closed-beside
expect_focus 04-closed-beside out1-LB,out1-LT
term --app-id floaty
P 300 0                               # onto the float, over A1
key -M logo -k q -m logo              # close it: A1 is under the pointer
shot 05-closed-over
expect_focus 05-closed-over out1-LB,out1-LT
0xinctl scratchpad pad; sleep 2       # the pad, focused
0xinctl scratchpad pad; sleep 0.8     # hidden: the pointer is on A1
shot 06-pad-hidden
expect_focus 06-pad-hidden out1-LB,out1-LT
finish
