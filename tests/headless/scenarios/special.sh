#!/bin/sh
# Each output has a special workspace that opens over what it shows, which
# dims behind it. Windows opened while it is open go into it; moving one in
# and out follows it by default, or stays put with follow=false. The other
# output is left alone, and switching workspace closes it.
# outputs: 2
# gpu: also
. "$TESTS/lib.sh"
px() { check pixel "$OUT/$1.ppm" "$2" 360; }
home; P 300 300                       # output 1
term                                  # A, workspace 1
P 1000 0; term; P -1000 0             # B on output 2, back on output 1

0xinctl dispatch special; sleep 0.5   # open, empty: output 1 dims
shot dim
middle=$(px dim 640 | cut -d, -f1)
if [ "$middle" -gt 0 ] && [ "$middle" -lt 36 ]; then got=dimmed; else got="$middle"; fi
expect "workspace 1 dimmed behind it" "$got" dimmed
expect "output 2 not dimmed" "$(px dim 1920)" 36,36,36
expect "listed as shown" "$(0xinctl workspaces | grep -c '^special .* shown empty')" 1

term                                  # S opens in it, over the dim
shot open
expect "S on top, not dimmed" "$(px open 640)" 36,36,36
expect_box open 20,20,1259,699

0xinctl dispatch special; sleep 0.5   # closed: A back, focused
shot closed
expect "A not dimmed" "$(px closed 640)" 36,36,36
expect_box closed 20,20,1259,699

0xinctl dispatch move_to_special; sleep 0.5   # A in, and the special opens
shot moved-in
expect "A beside S, focused" "$(check red "$OUT/moved-in.ppm")" out1-RB,out1-RT
0xinctl dispatch move_to_special; sleep 0.5   # A out again, and it closes
shot moved-out
expect_box moved-out 20,20,1259,699

0xinctl dispatch move_to_special follow=false; sleep 0.5   # A in, stays shut
shot silent
expect "A gone from view" "$(px silent 640)" 0,0,0
expect "special still hidden" "$(0xinctl workspaces | grep -c '^special .* hidden occupied')" 1
expect "both in it" "$(0xinctl windows | grep -c '^window special ')" 2

0xinctl dispatch special; sleep 0.5
key -M logo -k 3 -m logo; sleep 0.5   # switching closes it
expect "closed by the switch" "$(0xinctl workspaces | grep -c '^special .* shown')" 0
finish
