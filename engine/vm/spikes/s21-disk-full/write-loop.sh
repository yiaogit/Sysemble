#!/bin/sh
i=0
while true; do
  i=$((i+1)); ts=$(date +%s.%N)
  dd if=/dev/zero of=/var/tmp/w bs=4k count=1 oflag=direct conv=notrunc 2>/tmp/dd.err
  rc=$?
  echo "$ts rc=$rc $(cat /tmp/dd.err | tr '\n' ' ')"
  sleep 1
done
