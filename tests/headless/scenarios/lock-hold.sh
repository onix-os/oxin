#!/bin/sh
# A long press still held when the screen locks is dropped: its action must
# not run behind the lock. It works as ever before, and after unlocking.
. "$TESTS/lib.sh"
fired() { if [ -e "$OUT/fired" ]; then echo yes; else echo no; fi; }
hold() { wtype -M logo -P k -s "$1" -p k -m logo; }
term
hold 2500
expect "fires unlocked" "$(fired)" yes
rm -f "$OUT/fired"
hold 1500 & sleep 0.5
swaylock -c 00ff00 & lock=$!
sleep 3
expect "not once locked" "$(fired)" no
kill -USR1 $lock; sleep 1             # swaylock unlocks
expect "nor on unlocking" "$(fired)" no
hold 2500
expect "fires again after" "$(fired)" yes
finish
