#!/bin/sh
# Typing reaches the focused window.
. "$TESTS/lib.sh"
foot sh -c "cat > '$OUT/typed.txt'" & sleep 1.5
key "hello world"
key -k Return
expect "typed text" "$(cat "$OUT/typed.txt")" "hello world"
finish
