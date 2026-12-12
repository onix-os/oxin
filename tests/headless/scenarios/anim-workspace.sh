#!/bin/sh
# Switching workspaces slides the old one out and the new one in. Workspace
# 3, on output 1 with a window, gives way to workspace 1 (a lower number):
# it slides out to the right, towards output 2. A second in, our renderer
# still shows part of it on output 1 (x 1270), and nothing on output 2
# (x 1290, 1500), which it is cut off from. wlroots can't cut it, so there
# the switch is instant. At the end nothing shows either way, and back on 3
# the window is in its place.
# outputs: 2
# gpu: also
. "$TESTS/lib.sh"
home; P 300 300                       # output 1
key -M logo -k 3 -m logo; sleep 0.5   # workspace 3, here
term; sleep 2
key -M logo -k 1 -m logo              # back to 1: 3 slides out right
sleep 0.4; shot mid
sleep 3.5; shot end
px() { check pixel "$OUT/$1.ppm" "$2" 360; }
if [ "${OXIN_RENDERER:-}" = own ]; then
    [ "$(px mid 1270)" != 0,0,0 ] && got=shown || got="not shown"
    expect "part of it on output 1, mid-way" "$got" shown
    expect "none of it on output 2 (x 1290)" "$(px mid 1290)" 0,0,0
    expect "none of it on output 2 (x 1500)" "$(px mid 1500)" 0,0,0
else
    expect "gone at once" "$(px mid 1270)" 0,0,0
fi
expect "gone at the end (x 640)" "$(px end 640)" 0,0,0
expect "gone at the end (x 1270)" "$(px end 1270)" 0,0,0
key -M logo -k 3 -m logo; sleep 4.5   # and back, sliding in from the right
shot back
expect_box back 20,20,1259,699
finish
