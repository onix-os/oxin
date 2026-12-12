#!/bin/sh
# Solo shows only the focused window, in the box a lone tile gets: the
# usable area less the outer gap, so it stays inside the same margin (and
# any frame a shell draws there) as when it tiles alone. Solo again brings
# the other back beside it.
. "$TESTS/lib.sh"
home
term; term                            # two tiles, the second focused
0xinctl dispatch solo; sleep 0.5
shot solo
expect_box solo 20,20,1259,699
0xinctl dispatch solo; sleep 0.5
shot back
expect "the other back beside it" "$(check red "$OUT/back.ppm")" out1-RB,out1-RT
finish
