#!/bin/sh
# A button held in A keeps the pointer on A, even outside it; releasing it
# over B enters B, and with focus-follows-mouse focuses it.
. "$TESTS/lib.sh"
home; P 300 300
term_logged A                         # left once B opens
term                                  # B right, focused; pointer over A
(sleep 1.2; shot dragging) &
$VPTR p s 150 m 100 0 s 80 m 100 0 s 80 m 100 0 s 80 m 100 0 s 80 m 100 0 s 80 m 100 0 s 1500 r
sleep 0.4
shot released
expect_focus dragging out1-LB,out1-LT
expect_focus released out1-RB,out1-RT
# A saw: press, every motion (past its own edge), release, then leave.
events=$(grep -oE 'wl_pointer#[0-9]+\.(button\([^)]*, [01]\)|motion|leave)' "$OUT/A.wl" \
    | sed -E 's/.*\.(button).*, ([01])\)/\1\2/; s/.*\.//' | sed -n '/button1/,$p' | uniq -c \
    | awk '{print $2 ($1 > 1 ? "x" $1 : "")}' | tr '\n' ' ')
expect "A's events" "$events" "button1 motionx6 button0 leave "
finish
