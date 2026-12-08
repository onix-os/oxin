#!/bin/sh
# Mod+right-drag on A | B: A's edge follows the mouse (up/down do nothing,
# there is no edge there); then B's, from the other side.
. "$TESTS/lib.sh"
home; P 300 300
term; term_logged B                   # A (20..630), B (650..1260)
hold_super 1500                       # A: left 200, up 150, down 300
$VPTR P s 100 m -100 0 s 50 m -100 0 s 50 m 0 -150 s 50 m 0 300 s 300 R
sleep 1; shot a-narrower
P 1000 -90                            # onto B (1100,360)
hold_super 1500                       # B: left 200
$VPTR P s 100 m -100 0 s 50 m -100 0 s 300 R
sleep 1; shot b-wider
expect_box a-narrower 20,20,429,699
expect_box b-wider 250,20,1259,699
expect "B got no click" "$(buttons B)" 0
finish
