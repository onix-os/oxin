#!/bin/sh
# Dropped in another window's middle, the two trade places; with
# replace = false the same drop goes beside instead.
# variants: on off
. "$TESTS/lib.sh"
home; P 300 300
term_logged A; term_logged B; term    # A left, B top-right, C bottom-right
hold_super 2500
(sleep 1.0; shot mid) &
$VPTR p s 100 m 300 -60 s 50 m 355 -55 s 1500 r   # to (955,185), B's middle
sleep 2; shot result
case $VARIANT in
on)
    expect_preview mid 656,26,598,318
    expect_log "traded places" "dropped window in place of another"
    expect "A's size" "$(last_size A)" "598, 318"
    expect "B's size" "$(last_size B)" "598, 668"
    expect_focus result out1-RT ;;
off)
    expect_preview mid 26,26,598,324
    expect_log "dropped beside" "dropped window Left of another"
    expect_focus result out1-LT ;;
esac
finish
