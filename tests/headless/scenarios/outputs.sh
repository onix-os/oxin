#!/bin/sh
# A monitor plugged in gets a workspace of its own and unplugged gives it
# back; rotating an output turns the frame.
. "$TESTS/lib.sh"
term
0xinctl headless-output add 1280x720; sleep 1
outputs() { 0xinctl workspaces | awk '$1 == "workspace" {print $4}' | sort -u | tr '\n' ' '; }
expect "outputs after plugging" "$(outputs)" "HEADLESS-1 HEADLESS-2 "
0xinctl headless-output remove HEADLESS-2; sleep 1
expect "outputs after unplugging" "$(outputs)" "HEADLESS-1 "
0xinctl rotate HEADLESS-1 90; sleep 1
shot rotated
expect "rotated frame" "$(check size "$OUT/rotated.ppm")" "720,1280"
finish
