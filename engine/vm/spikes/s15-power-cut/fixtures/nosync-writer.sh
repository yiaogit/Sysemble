#!/bin/sh
# S15 supplemental observation: append a number every 0.1 s, never sync.
file=${1:-/root/nosync.txt}
console=${2:-/dev/ttyS0}
: >"$file" || exit 1
n=0
while :; do
  n=$((n + 1))
  echo "$n" >>"$file" || exit 1
  echo "NOSYNC $n" >"$console"
  sleep 0.1
done
