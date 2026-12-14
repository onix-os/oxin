#!/bin/sh
# A control-socket client that connects and then sends nothing (a stuck
# script, `nc -U` left open) can't hold 0xin up: other requests are still
# answered, and keys still reach windows, while it hangs on.
. "$TESTS/lib.sh"
sock="$XDG_RUNTIME_DIR/0xin-control-$(echo "$WAYLAND_DISPLAY" | tr / _).sock"
# yes/no: whether the terminal logged in $OUT/$1.wl was sent a key.
got_key() {
    if grep -qE 'wl_keyboard#[0-9]+\.key\(' "$OUT/$1.wl"; then echo yes; else echo no; fi
}

term_logged typing
python3 -c 'import socket, sys, time
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
time.sleep(6)' "$sock" & stall=$!
sleep 0.5
expect "the socket still answers" "$(timeout 2 0xinctl workspaces | head -1)" ok
timeout 2 wtype -k x; sleep 0.3
expect "keys still reach windows" "$(got_key typing)" yes
kill $stall 2>/dev/null
finish
