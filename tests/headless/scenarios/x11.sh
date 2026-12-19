#!/bin/sh
# X11 apps through Xwayland (oxin.xwayland, on by default), with x11win:
# an X11 window tiles like any other and is told where it is, takes typed
# keys, shares its workspace, goes fullscreen, floats by rule (its WM_CLASS
# is its app id), and closes when asked; an override-redirect window (a
# menu, a tooltip) shows where it asks, over the tiles. With
# oxin.xwayland = false there is no X display, so X11 apps can't start.
# variants: on off
# gpu: also
. "$TESTS/lib.sh"
# An X11 window, its output to $OUT/$1.x11. The first starts Xwayland.
x11() { name=$1; shift; "$X11WIN" "$@" > "$OUT/$name.x11" 2>&1 & sleep 2; }
# The last place the X11 window $1 was told it is: "X Y W H".
told() { grep '^configure' "$OUT/$1.x11" | tail -1 | cut -d' ' -f2-; }

if [ "$VARIANT" = off ]; then
    expect "no DISPLAY" "${DISPLAY:-none}" none
    "$X11WIN" > "$OUT/off.x11" 2>&1
    expect "an X11 app can't start" "$?" 1
    expect_log "it says X11 apps are off" "X11 apps off"
    finish
    exit 0
fi

home; P 300 300
x11 a --class tiler                   # alone: the one tile
shot 01-tiled
expect_box 01-tiled 20,20,1259,699
expect "told where it is" "$(told a)" "26 26 1228 668"
expect_log "Xwayland started" "Xwayland ready"
key -k x                              # typed into it
expect "it gets keys" "$(grep -c '^key' "$OUT/a.x11")" 1
term                                  # foot joins on the right, focused
shot 02-shared
expect_focus 02-shared out1-RB,out1-RT
expect "told it moved over" "$(told a)" "26 26 598 668"
P 700 0; P -700 0                     # over foot, then back onto it: focused
shot 03-hovered
expect_focus 03-hovered out1-LB,out1-LT
key -k y
expect "keys follow focus" "$(grep -c '^key' "$OUT/a.x11")" 2
0xinctl dispatch fullscreen; sleep 0.5
shot 04-fullscreen
expect "it covers the output" "$(check pixel "$OUT/04-fullscreen.ppm" 1270 710)" "32,192,64"
expect "told it fills the output" "$(told a)" "0 0 1280 720"
0xinctl dispatch fullscreen; sleep 0.5
expect "told it is back" "$(told a)" "26 26 598 668"
x11 f --class floaty --color 808080   # floats by rule, centred, focused
shot 05-floaty
expect "it floats over the tiles" "$(check pixel "$OUT/05-floaty.ppm" 640 360)" "128,128,128"
expect "the tiles stay" "$(told a)" "26 26 598 668"
x11 m --or 100 100 200 150 --color c0c0c0   # a menu, where it asks
shot 06-menu
expect "a menu shows where it asks" "$(check pixel "$OUT/06-menu.ppm" 150 150)" "192,192,192"
expect "the menu takes no focus" "$(check bbox "$OUT/06-menu.ppm")" \
    "$(check bbox "$OUT/05-floaty.ppm")"
0xinctl dispatch close; sleep 1       # the float, focused, is asked to go
expect "it is asked to close" "$(tail -1 "$OUT/f.x11")" "closed"
shot 07-closed
expect "the float is gone" "$(check pixel "$OUT/07-closed.ppm" 640 360)" \
    "$(check pixel "$OUT/02-shared.ppm" 640 360)"
finish
