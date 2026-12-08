#!/bin/sh
# After the layout changes under a resting pointer (windows opening, a
# workspace switch, a window closing), the next nudge isn't an "enter": the
# window the keyboard focus is on keeps it.
. "$TESTS/lib.sh"
home; P 300 300
term; P 1 0                           # X alone on workspace 1, pointer in it
key -M logo -k 2 -m logo              # workspace 2, empty
term; term                            # Y left (under the pointer), Z right (focused)
P 1 0
shot a-new-windows
expect_focus a-new-windows out1-RB,out1-RT
key -M logo -k l -m logo
key -M logo -k 1 -m logo; P 1 0       # workspace 1: pointer in X
key -M logo -k 2 -m logo              # back: Z focused, pointer over Y
P 1 0
shot b-workspace-switch
expect_focus b-workspace-switch out1-RB,out1-RT
P 600 -200                            # over Z
term                                  # W splits Z's tile; W focused
key -M logo -k q -m logo              # close it
sleep 0.5
shot c1-closed
P 1 0
shot c2-nudge
expect "close nudge" "$(check red "$OUT/c2-nudge.ppm")" "$(check red "$OUT/c1-closed.ppm")"
finish
