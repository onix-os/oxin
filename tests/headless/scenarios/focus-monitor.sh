#!/bin/sh
# Super+Alt+Down/Up go from monitor to monitor, wrapping round: focus goes to
# the window that monitor had focused, and the pointer with it, so the next
# window opens there too.
# outputs: 2
. "$TESTS/lib.sh"
down() { key -M logo -M alt -k Down -m alt -m logo; }
up() { key -M logo -M alt -k Up -m alt -m logo; }
home; P 300 300
term                                  # A, alone on output 1
down                                  # output 2, empty: the pointer to its middle
term                                  # B opens there
shot 01-b
expect_focus 01-b out2-LB,out2-LT,out2-RB,out2-RT
down                                  # round to output 1: A again
shot 02-wrapped
expect_focus 02-wrapped out1-LB,out1-LT,out1-RB,out1-RT
up                                    # back to output 2: B
shot 03-up
expect_focus 03-up out2-LB,out2-LT,out2-RB,out2-RT
term                                  # opens where the pointer went
expect "windows on output 2" "$(0xinctl windows | awk '$2 == 2' | wc -l)" 2
expect_log "logged" "focused output HEADLESS-2"
finish
