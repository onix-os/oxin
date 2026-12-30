#!/bin/sh
# Tiling a scratchpad (Mod+V) makes it an ordinary window for good: its
# toggle starts a fresh one and leaves the tiled one alone, also once that
# floats again.
. "$TESTS/lib.sh"
# The scratchpad app's windows, as "STATE/FOCUS ...", sorted.
pads() {
    0xinctl windows | awk '$5 == "pad" {print $3 "/" $4}' | sort | paste -sd' ' -
}
toggle() { 0xinctl scratchpad pad; sleep "$1"; }
float() { key -M logo -k v -m logo; }

home
toggle 2
expect "started" "$(pads)" "floating/focused"
float
expect "tiled" "$(pads)" "tiled/focused"
toggle 2
expect "a fresh one" "$(pads)" "floating/focused tiled/unfocused"
toggle 1
expect "the fresh one hides" "$(pads)" "hidden/unfocused tiled/focused"
toggle 1
expect "and comes back" "$(pads)" "floating/focused tiled/unfocused"
toggle 1
float
expect "the first floats again" "$(pads)" "floating/focused hidden/unfocused"
toggle 1
expect "the toggle shows the other" "$(pads)" "floating/focused floating/unfocused"
toggle 1
expect "and hides only that" "$(pads)" "floating/focused hidden/unfocused"
finish
