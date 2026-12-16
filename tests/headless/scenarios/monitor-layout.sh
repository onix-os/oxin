#!/bin/sh
# Monitors sit side by side, or stacked: the other one above the main one,
# its bottom-left corner on the main one's top-left. Switched at runtime (the
# monitor_layout action), a monitor takes its windows, floats included, and
# the pointer along. A reload keeps a switch unless the setting itself
# changed, and unplugging a monitor closes the gap it leaves.
. "$TESTS/lib.sh"
# The whole layout's size, from a screenshot of all of it.
layout() { grim -t ppm "$OUT/$1.ppm"; check size "$OUT/$1.ppm"; }
# The focused (red) border's box on the first monitor.
float_box() { grim -o HEADLESS-1 -t ppm "$OUT/$1.ppm"; check bbox "$OUT/$1.ppm"; }
on_ws() { 0xinctl windows | awk -v w="$1" '$2 == w' | wc -l; }

home; P 300 300
term --app-id floaty
box=$(float_box 01-float)
expect "a float to follow" "$([ "$box" != none ] && echo yes)" yes
0xinctl headless-output add 1920x1080 > /dev/null; sleep 1.5
expect_log "the second one to the right" "output HEADLESS-2 online @ 1280,0 1920x1080"
expect "side by side" "$(layout 02-right)" 3200,1080

0xinctl dispatch monitor_layout above > /dev/null; sleep 0.5
expect_log "logged" "monitors above: HEADLESS-1 0,1080 1280x720; HEADLESS-2 0,0 1920x1080"
expect "stacked" "$(layout 03-above)" 1920,1800
expect "the float went along" "$(float_box 04-float)" "$box"
term                                   # where the pointer is: still output 1
expect "the pointer went along" "$(on_ws 1)" 2
home; P 300 300                        # the top one now
term
expect "a window on the top one" "$(on_ws 2)" 1

0xinctl reload > /dev/null; sleep 0.5
expect "a reload keeps the switch" "$(layout 05-reloaded)" 1920,1800
0xinctl dispatch monitor_layout toggle > /dev/null; sleep 0.5
expect "toggled back" "$(layout 06-toggled)" 3200,1080
echo 'oxin.monitor_layout = "above"' >> "$CONFIG"
0xinctl reload > /dev/null; sleep 0.5
expect "the config's, on a reload that changes it" "$(layout 07-config)" 1920,1800

0xinctl headless-output remove HEADLESS-2 > /dev/null; sleep 1
expect "the gap closes on unplug" "$(layout 08-unplugged)" 1280,720
expect_log "back to 0,0" "monitors above: HEADLESS-1 0,0 1280x720"
finish
