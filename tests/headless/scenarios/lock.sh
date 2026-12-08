#!/bin/sh
# The lock screen covers everything; if the locker dies, the screen stays
# covered (black) rather than showing the windows.
. "$TESTS/lib.sh"
term
swaylock -c 00ff00 & sleep 1.5
shot locked
expect "lock surface shown" "$(check pixel "$OUT/locked.ppm" 640 360)" "0,255,0"
kill $!; sleep 1
shot locker-gone
expect "still covered" "$(check pixel "$OUT/locker-gone.ppm" 640 360)" "0,0,0"
finish
