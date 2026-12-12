#!/bin/sh
# Stage 11's deliverable: a shell script lists windows and switches
# workspaces without touching a keybinding (`0xinctl windows`, `0xinctl
# dispatch ACTION`, with the names `oxin.action` uses).
. "$TESTS/lib.sh"
# "WORKSPACE STATE FOCUS APP_ID" per window, ";"-separated.
windows() { 0xinctl windows | awk '$1 == "window" {printf "%s %s %s %s;", $2, $3, $4, $5}'; }
shown() { 0xinctl workspaces | awk '$1 == "output" {print $3}'; }

term --app-id one
term --app-id two
0xinctl dispatch workspace 2; sleep 0.5
term --app-id three
expect "listed" "$(windows)" "1 tiled unfocused one;1 tiled unfocused two;2 tiled focused three;"

0xinctl dispatch workspace 1; sleep 0.5
expect "switched to 1" "$(shown)" 1
# Find a window's workspace by its app_id, and go there.
ws=$(0xinctl windows | awk '$5 == "three" {print $2}')
0xinctl dispatch workspace "$ws"; sleep 0.5
expect "switched to three's" "$(shown)" 2

0xinctl dispatch fullscreen; sleep 0.5
expect "fullscreen" "$(windows)" "1 tiled unfocused one;1 tiled unfocused two;2 fullscreen focused three;"
0xinctl dispatch fullscreen; sleep 0.3
0xinctl dispatch move_to_workspace 3 follow=false; sleep 0.5
expect "moved, not followed" "$(shown) $(windows)" "2 1 tiled unfocused one;1 tiled unfocused two;3 tiled unfocused three;"
# The same for the next/previous number: stay put when told, else follow.
0xinctl dispatch workspace 3; sleep 0.5
0xinctl dispatch move_to_workspace_next follow=false; sleep 0.5
expect "next, not followed" "$(shown) $(windows)" "3 1 tiled unfocused one;1 tiled unfocused two;4 tiled unfocused three;"
0xinctl dispatch workspace 4; sleep 0.5
0xinctl dispatch move_to_workspace_prev; sleep 0.5
expect "previous, followed" "$(shown) $(windows)" "3 1 tiled unfocused one;1 tiled unfocused two;3 tiled focused three;"

out=$(0xinctl dispatch clsoe 2>&1); status=$?
expect "unknown action refused" "$status $(echo "$out" | grep -c 'no action "clsoe"')" "1 1"
finish
