#!/bin/sh
# M2-8 spike 05: remove the spike's scratch directory inside the workspace.
. "$(dirname "$0")/lib.sh"
for m in mnt-ro mnt-old mnt-new efi-old efi-new; do
  mountpoint -q "$W/$m" 2>/dev/null && umount "$W/$m"
done
for d in nbd0 nbd1 nbd2; do
  [ "$(cat /sys/block/$d/size 2>/dev/null || echo 0)" != "0" ] && qemu-nbd --disconnect "/dev/$d"
done
rm -rf "$W"
echo "05 done"
