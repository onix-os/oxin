#!/bin/sh
# oxin.tile_drag's sides: a drop nearest B's bottom edge but nearer its left
# side than its right goes below B with every side, left of B with left and
# right only, and nowhere with dragging off (the click reaches the app).
# variants: all lr off
. "$TESTS/lib.sh"
home; P 300 300
term_logged A; term
hold_super 2000
$VPTR p s 100 m 400 350 s 400 r       # A to (700,650), inside B
sleep 1.5; shot result
case $VARIANT in
all)
    expect_log "dropped below" "dropped window Down of another"
    expect_focus result out1-LB,out1-RB ;;
lr)
    expect_log "dropped left" "dropped window Left of another"
    expect_focus result out1-LB,out1-LT ;;
off)
    expect_log "nothing dropped" "dropped window" no
    expect "A got the click" "$(buttons A)" 2 ;;
esac
finish
