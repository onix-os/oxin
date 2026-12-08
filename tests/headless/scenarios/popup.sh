#!/bin/sh
# A client's popup menu (a GTK combo box's list) is created, configured and
# shown.
. "$TESTS/lib.sh"
home; P 487 276                       # where the "Andrea" combo box will be
WAYLAND_DEBUG=1 gtk3-widget-factory 2> "$OUT/gtk.wl" & sleep 5
shot before
$VPTR p s 100 r                       # click it
sleep 1.5
shot open
expect "popup created" "$(grep -q 'get_popup' "$OUT/gtk.wl" && echo yes || echo no)" yes
expect "popup configured" "$(grep -qE 'xdg_popup#[0-9]+\.configure\(' "$OUT/gtk.wl" && echo yes || echo no)" yes
changed=$(check differ "$OUT/before.ppm" "$OUT/open.ppm")
expect "popup shown" "$([ "$changed" -gt 2000 ] && echo yes || echo "no ($changed px changed)")" yes
finish
