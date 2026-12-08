#!/bin/sh
# Focus follows the mouse: entering a window focuses it; keyboard focus moves
# survive a mouse jiggle; a workspace switch's warp doesn't hand focus to what
# is under the warped cursor; turning the option off on reload stops it.
# outputs: 2
. "$TESTS/lib.sh"
home; P 300 300                       # output 1, left
term; term                            # A1 left, A2 right; A2 focused (new)
shot 01-new-window
expect_focus 01-new-window out1-RB,out1-RT
P 0 0; P -50 0                        # moves inside A1, which opened under the pointer
shot 02-inside-a1
expect_focus 02-inside-a1 out1-RB,out1-RT
P 600 0                               # into A2
shot 03-into-a2
expect_focus 03-into-a2 out1-RB,out1-RT
key -M logo -k h -m logo              # keyboard: focus A1, pointer still in A2
shot 04-key-left
expect_focus 04-key-left out1-LB,out1-LT
P 15 15; P -10 10                     # jiggle inside A2: no enter
shot 05-jiggle
expect_focus 05-jiggle out1-LB,out1-LT
P 1000 0                              # onto output 2, empty
term; term                            # B1 left, B2 right
P -200 0                              # inside B1, which opened under the pointer
shot 06-inside-b1
expect_focus 06-inside-b1 out2-RB,out2-RT
for i in 1 2 3 4; do key -M logo -M ctrl -k l -m ctrl -m logo; done  # B1 past the middle
key -M logo -k l -m logo              # keyboard: focus B2, pointer in B1
shot 07-key-b2
expect_focus 07-key-b2 out2-RB,out2-RT
P -600 0                              # onto output 1, into A2
shot 08-into-a2
expect_focus 08-into-a2 out1-RB,out1-RT
key -M logo -k 2 -m logo              # workspace 2: warp to output 2's centre, in B1
shot 09-after-warp
expect_focus 09-after-warp out2-RB,out2-RT
sed -i 's/focus_follows_mouse = true/focus_follows_mouse = false/' "$CONFIG"
0xinctl reload; sleep 0.8
P -100 0; P -700 0                    # into A2 with the option off
shot 10-option-off
expect_focus 10-option-off out2-RB,out2-RT
finish
