#!/bin/sh
# A | (B over C), grabbing B: left widens B and C together, down grows B
# into C, up gives it back.
. "$TESTS/lib.sh"
home; P 900 150
term; term; term_logged C             # A left, B top-right, C under B
hold_super 1500                       # B: left 200, down 100
$VPTR P s 100 m -100 0 s 50 m -100 50 s 50 m 0 50 s 300 R
sleep 1.2; shot left-down
c1=$(last_size C)
hold_super 1500                       # B again: up 200
$VPTR P s 100 m 0 -100 s 50 m 0 -100 s 300 R
sleep 1.2; shot up
expect_box left-down 450,20,1259,449
expect "C after left/down" "$c1" "798, 218"
expect_box up 450,20,1259,249
expect "C after up" "$(last_size C)" "798, 418"
finish
