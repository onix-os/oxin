#!/bin/sh
# A window grows under a resting cursor (its neighbour closed) while keyboard
# focus is elsewhere: once it has redrawn wider, a nudge must not count as
# entering it.
. "$TESTS/lib.sh"
home; P 950 150                       # where B will be; untouched until the nudge
term_for 6                            # A: closes itself
term                                  # B: right half
term                                  # C: splits B; focused
shot before
expect_focus before out1-RB
sleep 3.5                             # A closes: B top, C bottom, both full width
P 1 0
shot nudge
expect_focus nudge out1-LB,out1-RB
finish
