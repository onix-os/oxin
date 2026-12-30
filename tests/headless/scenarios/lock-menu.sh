#!/bin/sh
# Locking with a menu open: the menu is dismissed and the lock screen gets
# the keyboard, without a click first. Its grab used to keep the keys from it.
. "$TESTS/lib.sh"
keys() { grep -cE 'wl_keyboard#[0-9]+\.key\(' "$OUT/$1.wl"; }
yes_if() { if [ "$@" ]; then echo yes; else echo no; fi; }
wtype -s 30000 & sleep 0.5            # a keyboard all along, as a real seat has
home; P 487 276                       # the "Andrea" combo box (see popup.sh)
WAYLAND_DEBUG=1 gtk3-widget-factory 2> "$OUT/gtk.wl" & sleep 5
$VPTR p s 100 r; sleep 1.5
expect "menu has a grab" "$(yes_if "$(grep -cE 'xdg_popup#[0-9]+\.grab\(' "$OUT/gtk.wl")" -gt 0)" yes
before=$(keys gtk)
WAYLAND_DEBUG=1 swaylock -c 00ff00 2> "$OUT/lock.wl" & lock=$!
sleep 2
expect "menu dismissed" "$(yes_if "$(grep -c 'popup_done()' "$OUT/gtk.wl")" -gt 0)" yes
key abc
expect "lock screen gets the keys" "$(yes_if "$(keys lock)" -ge 6)" yes
expect "the app gets none" "$(keys gtk)" "$before"
kill -USR1 $lock; sleep 1             # swaylock unlocks
key abc
expect "unlocked, the app gets them" "$(yes_if "$(keys gtk)" -gt "$before")" yes
finish
