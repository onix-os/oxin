#!/bin/sh
# With focus_follows_mouse, the window the pointer rests on after a
# workspace switch, or after the special workspace closes, gets focus as
# soon as the pointer moves in it, even if it was moved there while another
# workspace was shown: the pointer never entered it by hand, but it is
# where the hand put the pointer. On 0xin's own renderer the switch slides,
# and the nudge comes after. A key that moves focus after the switch has
# chosen, and a nudge doesn't undo that.
# gpu: also
. "$TESTS/lib.sh"
home; P 1000 300
term; term                            # A1 left, A2 right (focused)
P -700 0                              # onto A1: focused
shot 01-on-a1
expect_focus 01-on-a1 out1-LB,out1-LT
key -M logo -k 2 -m logo              # to workspace 2, empty
P 700 0                               # where A2 is on workspace 1
key -M logo -k 1 -m logo              # back
P 5 0                                 # a nudge, inside A2
shot 02-back-nudged
expect_focus 02-back-nudged out1-RB,out1-RT
P -700 0                              # onto A1 again
0xinctl dispatch special; sleep 0.5   # the special opens, empty
term                                  # S in it, over everything
P 700 0                               # over S, where A2 is beneath
0xinctl dispatch special; sleep 0.5   # closed: A1 had focus
P 5 0                                 # a nudge, inside A2
shot 03-special-nudged
expect_focus 03-special-nudged out1-RB,out1-RT
P -700 0                              # onto A1: focused
key -M logo -k 2 -m logo
key -M logo -k 1 -m logo              # back, the pointer on A1 all along
key -M logo -k l -m logo              # a key focuses A2; the pointer stays
P 5 0                                 # a nudge, inside A1
shot 04-key-stands
expect_focus 04-key-stands out1-RB,out1-RT
finish
