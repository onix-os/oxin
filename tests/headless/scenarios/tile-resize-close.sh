#!/bin/sh
# The window being resized closes mid-drag: nothing crashes, and a resize
# afterwards works.
. "$TESTS/lib.sh"
home; P 300 300
term_for 4.5                          # A: closes itself mid-drag
term                                  # B right
hold_super 3500
$VPTR P s 100 m -50 0 s 2500 m -50 0 s 200 R
sleep 1.5
term                                  # C: B | C; pointer over B
hold_super 1500
$VPTR P s 100 m -100 0 s 50 m -100 0 s 300 R
sleep 1.2; shot after
expect_box after 20,20,429,699
finish
