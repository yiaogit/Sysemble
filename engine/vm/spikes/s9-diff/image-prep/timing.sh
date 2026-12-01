#!/bin/bash
set -euo pipefail
mkdir -p /work/timings
BIN=/work/target/release/s9diff
drop(){ sync; echo 3 > /proc/sys/vm/drop_caches; }
now(){ date +%s%N; }

run_group(){
  local group=$1 img=$2
  umount /mnt/before 2>/dev/null || true
  umount /mnt/after 2>/dev/null || true
  mount -t ext4 -o ro,noload,loop /work/base.img /mnt/before
  mount -t ext4 -o ro,noload,loop "$img" /mnt/after
  echo "[$(date +%T)] group $group"
  # cold: drop page cache before every run
  for i in 1 2 3 4 5; do
    drop
    local t0=$(now)
    $BIN --before /mnt/before --after /mnt/after --json /work/timings/${group}_cold_${i}.json --quiet
    local t1=$(now)
    echo "$group cold $i $(( (t1-t0)/1000000 ))ms" | tee -a /work/timings/wall.txt
  done
  # hot: one warmup, then five measured runs
  $BIN --before /mnt/before --after /mnt/after --json /dev/null --quiet
  for i in 1 2 3 4 5; do
    local t0=$(now)
    $BIN --before /mnt/before --after /mnt/after --json /work/timings/${group}_hot_${i}.json --quiet
    local t1=$(now)
    echo "$group hot $i $(( (t1-t0)/1000000 ))ms" | tee -a /work/timings/wall.txt
  done
  umount /mnt/after; umount /mnt/before
}

run_group small /work/small.img
run_group large /work/large.img
run_group boot /work/boot.img
echo TIMING_DONE
