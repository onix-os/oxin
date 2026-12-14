#!/bin/sh
# Drag-and-drop between apps (wl_data_device). A drag from one window to the
# other: the app's icon (a red square) follows the pointer, and the drop
# brings the text across. A workspace switched to mid-drag gets the
# keyboard, and the drop lands there. A drag asked for without a press is
# refused, and locking the screen ends one.
# gpu: also
. "$TESTS/lib.sh"
# yes/no: whether file $1 has a line matching $2.
has() { if grep -qE -- "$2" "$OUT/$1"; then echo yes; else echo no; fi; }

home
"$DND" src 60 > "$OUT/src" & sleep 1.5
"$DND" dst 60 > "$OUT/dst" & sleep 1.5       # src 20..629, dst 650..1259
P 320 360
# Press in src and move off a little (the drag starts over src), then over
# dst, held there for a screenshot, then let go.
"$VPTR" p s 100 m 10 0 s 100 m 640 0 s 1500 r & sleep 1.2
shot mid
wait $!; sleep 0.5
expect "the icon under the pointer" "$(check pixel "$OUT/mid.ppm" 990 380)" 255,0,0
expect "dropped on dst" "$(has dst '^dropped src$')" yes
expect "src told it is done" "$(has src '^finished$')" yes

# Workspace 2 has a window of its own.
key -M logo -k 2 -m logo
"$DND" w2 60 > "$OUT/w2" & sleep 1.5
key -M logo -k 1 -m logo
P -650 0                                     # back over src
"$VPTR" p s 100 m 10 0 s 1500 m 10 0 s 300 r & sleep 0.8
key -M logo -k 2 -m logo                     # mid-drag
wait $!; sleep 0.5
expect "dropped on the workspace switched to" "$(has w2 '^dropped src$')" yes
key -k x
expect "the keyboard went with the switch" "$(has w2 '^key ')" yes
expect "not to the window left behind" "$(has src '^key ')" no

# A drag from no press at all, as soon as the pointer enters: refused.
"$DND" liar 10 bogus > "$OUT/liar" & sleep 1.5   # w2 20..629, liar 650..1259
P 640 0
sleep 0.5
expect "a drag from no press is refused" "$(has liar '^cancelled$')" yes
expect_log "and says so" "0xin: drag refused"

# Locking the screen mid-drag ends the drag then and there, dropping
# nothing: before the button is let go (over the lock, which would cancel
# it anyway).
P -650 0                                     # over w2
"$VPTR" p s 100 m 10 0 s 3000 r & drag=$!; sleep 0.6
swaylock -c 00ff00 & sleep 1
expect "a lock ends a drag" "$(has w2 '^cancelled$')" yes
wait $drag
finish
