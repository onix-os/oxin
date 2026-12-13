#!/bin/sh
# A top or overlay layer surface that asks for the keyboard exclusively gets
# it as it maps, without a click: Escape cancels slurp's area picker. slurp
# maps one surface per output; they must not take the keyboard from each
# other. When it goes, the keys go back to the window.
# outputs: 2
. "$TESTS/lib.sh"
home; P 300 300
# A keyboard all along, as a real seat has: slurp dies on keyboard focus
# without a keymap, and this headless seat has none between wtype runs.
wtype -s 20000 & sleep 0.5
foot sh -c "cat > '$OUT/typed'" & sleep 1.5
slurp > "$OUT/slurp.out" 2>&1 & slurp=$!
sleep 1.5
up() { if kill -0 "$slurp" 2>/dev/null; then echo running; else echo gone; fi; }
expect "slurp up" "$(up)" running
key -k Escape
expect "Escape reaches slurp" "$(up)" gone
kill "$slurp" 2>/dev/null
key hi
key -k Return
expect "keys back in the window" "$(cat "$OUT/typed")" hi
finish
