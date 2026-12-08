#!/bin/sh
# Programs 0xin starts get clean signal state (nothing blocked, SIGCHLD not
# ignored, so their own children's exit codes work), and SIGTERM ends 0xin
# cleanly (run.sh checks for its "shut down").
. "$TESTS/lib.sh"
status() { awk -v f="$1:" '$1 == f {print $2}' /proc/$$/status; }
expect "nothing blocked" "$(status SigBlk)" 0000000000000000
expect "SIGCHLD not ignored" "$(( 0x$(status SigIgn) & 0x10000 ))" 0
sh -c 'exit 3'; expect "child exit code" $? 3
kill -TERM $PPID
