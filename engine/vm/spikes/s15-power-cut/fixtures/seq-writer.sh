#!/bin/sh
# seq-writer: the writer used to check that a power cut behaves like one
# (M2 contract L11, validation S15).
#
# Every 0.1 s it appends the next number of a sequence to FILE, one per line.
# After every 10th number it runs `sync`, and once `sync` has returned it
# prints that number to the console as `SEQ-SYNCED <n>`. A number reported
# this way was on disk before the report was written.
#
# After a power cut and a restart, the last complete line of FILE is some n.
# The cut was a faithful one if n is at least the last number reported and at
# most that number plus 10: nothing that was synced is lost, and nothing can
# be there that was never written.
#
# Usage: seq-writer.sh FILE [CONSOLE]
#   FILE     is created, or emptied if it exists.
#   CONSOLE  defaults to /dev/ttyS0; it must be writable by the caller.
#
# Needs a `sleep` that accepts fractions of a second (GNU coreutils, BusyBox).
# Runs until it is killed.
set -u

file=${1:?usage: seq-writer.sh FILE [CONSOLE]}
console=${2:-/dev/ttyS0}

: >"$file" || exit 1
sync
echo "SEQ-START" >"$console" || exit 1

n=0
while :; do
    n=$((n + 1))
    echo "$n" >>"$file" || exit 1
    if [ $((n % 10)) -eq 0 ]; then
        sync
        echo "SEQ-SYNCED $n" >"$console"
    fi
    sleep 0.1
done
