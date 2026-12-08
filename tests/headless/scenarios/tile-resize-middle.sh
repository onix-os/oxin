#!/bin/sh
# A window with neighbours on both sides (C in A | (B over (C | D))): the
# edge nearer where it is grabbed moves.
. "$TESTS/lib.sh"
home; P 700 500                       # where C's left part will be
term_logged A; term; term; term_logged D
hold_super 1500                       # C's left part: left 100 moves A's edge
$VPTR P s 100 m -50 0 s 50 m -50 0 s 300 R
sleep 1.2
a1=$(last_size A); d1=$(last_size D)
P 250 0                               # C's right part (850,500)
hold_super 1500                       # left 100 moves D's edge
$VPTR P s 100 m -50 0 s 50 m -50 0 s 300 R
sleep 1.2; shot final
expect "A after the left-part drag" "$a1" "498, 668"
expect "D after the left-part drag" "$d1" "333, 318"
expect "A after the right-part drag" "$(last_size A)" "498, 668"
expect "D after the right-part drag" "$(last_size D)" "433, 318"
expect_box final 550,370,794,699
finish
