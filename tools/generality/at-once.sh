#!/usr/bin/env bash
# How many looks with an exam run side by side here: one for each processor, as
# long as each has a gigabyte of memory.
set -euo pipefail
processors=$(nproc)
memory=$(awk '/^MemAvailable:/ { print int($2 / 1048576) }' /proc/meminfo)
[ "$memory" -ge 1 ] || memory=1
echo $((processors < memory ? processors : memory))
