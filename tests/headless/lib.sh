# Helpers for the scenario scripts. A scenario runs as 0xin's first client
# (WAYLAND_DISPLAY points at that 0xin); run.sh sets OUT (this run's
# directory), TESTS (tests/headless), VPTR and GRABKEYS (tools/, built),
# CONFIG (the config 0xin was started with) and VARIANT (see run.sh).

# Clients must not inherit the NVIDIA libraries a GPU run starts 0xin with.
unset LD_LIBRARY_PATH __EGL_VENDOR_LIBRARY_FILENAMES GBM_BACKENDS_PATH

# Pointer, relative (wlrctl can't hold a button; use $VPTR for that).
P() { wlrctl pointer move "$1" "$2"; sleep 0.4; }
# Pointer to the top-left corner of the layout.
home() { wlrctl pointer move -5000 -5000; sleep 0.3; }
# Keys, e.g. `key -M logo -k h -m logo`. Binds need virtual_keyboard_binds.
key() { wtype "$@"; sleep 0.6; }
# Hold Super for $1 ms in the background, e.g. around a $VPTR drag. Two holds
# must never overlap: the first one's release would clear Super for the
# second (wlroots takes modifiers from whichever keyboard spoke last).
hold_super() { wtype -M logo -s "$1" -m logo & sleep 0.4; }

# A terminal window running a fixed command, not the user's shell. Extra
# foot options (e.g. --app-id floaty) go first.
term() { foot "$@" sh -c 'sleep 300' & sleep 1.5; }
# The same, logging what the client was told (WAYLAND_DEBUG) to $OUT/$1.wl.
term_logged() {
    name=$1; shift
    WAYLAND_DEBUG=1 foot "$@" sh -c 'sleep 300' 2> "$OUT/$name.wl" & sleep 1.5
}
# A terminal that closes itself after $1 seconds.
term_for() { foot sh -c "sleep $1" & sleep 1.5; }

shot() { grim -t ppm "$OUT/$1.ppm"; }
check() { python3 "$TESTS/check.py" "$@"; }

# Record a result: expect NAME GOT WANT.
expect() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1" >> "$OUT/results"
    else
        echo "FAIL $1: got [$2], want [$3]" >> "$OUT/results"
    fi
}
# Which tiles show the focused (pure red) border in screenshot $1, e.g.
# "out1-LB,out1-LT": output, left/right half, top/bottom half.
expect_focus() { expect "$1 focus" "$(check red "$OUT/$1.ppm")" "$2"; }
# The red border's bounding box in screenshot $1: "x1,y1,x2,y2".
expect_box() { expect "$1 box" "$(check bbox "$OUT/$1.ppm")" "$2"; }
# The drop preview's box in screenshot $1: "x,y,w,h" or "none".
expect_preview() { expect "$1 preview" "$(check preview "$OUT/$1.ppm")" "$2"; }
# Whether 0xin's log has a line matching $2 (yes/no).
expect_log() {
    if grep -q -- "$2" "$OUT/0xin.log"; then got=yes; else got=no; fi
    expect "$1" "$got" "${3:-yes}"
}

# The last size 0xin configured the client logged as $1: "w, h".
last_size() {
    grep -oE 'xdg_toplevel#[0-9]+\.configure\([0-9]+, [0-9]+' "$OUT/$1.wl" \
        | tail -1 | grep -oE '[0-9]+, [0-9]+$'
}
# How many pointer button events the client logged as $1 received.
buttons() { grep -cE 'wl_pointer#[0-9]+\.button' "$OUT/$1.wl"; }

finish() { 0xinctl quit; }
