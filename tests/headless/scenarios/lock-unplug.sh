#!/bin/sh
# When the lock surface with the keyboard goes (its monitor was unplugged),
# another monitor's gets the keyboard, so a password can still be typed.
# 0xinctl can't unplug one while locked, so the test locker drops it itself.
# outputs: 2
. "$TESTS/lib.sh"
keys() { grep -c '^key$' "$OUT/locker.out"; }
wtype -s 30000 & sleep 0.5            # a keyboard all along, as a real seat has
term
"$LOCKER" 3000 7000 > "$OUT/locker.out" & sleep 1.5
key abc
expect "typing reaches it" "$(keys)" 3
sleep 2
expect "surface dropped" "$(grep -c dropped "$OUT/locker.out")" 1
key abc
expect "typing still reaches it" "$(keys)" 6
sleep 4                               # the locker unlocks
finish
