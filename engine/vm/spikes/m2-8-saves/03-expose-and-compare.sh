#!/bin/sh
# M2-8 spike 03: show two states of the target's main disk as block devices,
# mount them and run the comparison program over them.
# The target must be stopped; $W/t1 is the earlier state (02), the state
# directory holds the later one. Writes only under $W and $O.
. "$(dirname "$0")/lib.sh"
USERHOME=${1:-/home/m2btest}
{
MAIN=$(qemu-img info --output=json "$S/overlay.qcow2" | python3 -c "import json,sys; print(json.load(sys.stdin).get('full-backing-filename') or '')")
echo "== main image: $MAIN"
sha256sum "$S/overlay.qcow2" "$W/t1/overlay.qcow2" "$MAIN" > "$W/before.sha"
mkdir -p "$W/mnt-ro" "$W/mnt-old" "$W/mnt-new" "$W/efi-old" "$W/efi-new"
for d in nbd0 nbd1 nbd2; do echo "$d size before: $(cat /sys/block/$d/size)"; done

echo
echo "#### A. the later state, exported read-only, no extra layer"
t=$(now); qemu-nbd --read-only --format=qcow2 --connect=/dev/nbd2 "$S/overlay.qcow2"; echo "connect exit=$?"
wait_size /dev/nbd2 5; echo "size visible: exit=$?"; took "$t" "connect until size is visible"
n=0; while [ ! -b /dev/nbd2p1 ] && [ "$n" -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
took "$t" "connect until the first partition is visible"
parts /dev/nbd2
blkid /dev/nbd2p* 2>&1
ROOTP=""
for p in /dev/nbd2p*; do
  ty=$(blkid -o value -s TYPE "$p" 2>/dev/null)
  case "$ty" in ext4|xfs|btrfs) ROOTP=$(basename "$p" | sed 's/^nbd2//'); break;; esac
done
echo "root partition suffix: '$ROOTP'"
dmesg -C 2>/dev/null
echo "-- mount -o ro (the journal would have to be replayed onto a read-only device)"
mount -o ro "/dev/nbd2$ROOTP" "$W/mnt-ro"; rc=$?; echo "mount exit=$rc"
dmesg | tail -6
if [ "$rc" = 0 ]; then ls -la "$W/mnt-ro$USERHOME" | grep m28; umount "$W/mnt-ro"; fi
dmesg -C 2>/dev/null
echo "-- mount -o ro,noload (what is on the disk without the journal)"
mount -o ro,noload "/dev/nbd2$ROOTP" "$W/mnt-ro"; rc=$?; echo "mount exit=$rc"
dmesg | tail -6
if [ "$rc" = 0 ]; then
  for f in m28-a.txt m28-b.bin m28-c.txt; do
    if [ -e "$W/mnt-ro$USERHOME/$f" ]; then echo "noload: $f present, $(stat -c %s "$W/mnt-ro$USERHOME/$f") bytes"; else echo "noload: $f absent"; fi
  done
  umount "$W/mnt-ro"; echo "umount exit=$?"
fi
qemu-nbd --disconnect /dev/nbd2; wait_gone /dev/nbd2 5; echo "disconnect: exit=$?"

echo
echo "#### B. both states, each under a throwaway layer, journal replayed into the layer"
rm -f "$W/old.qcow2" "$W/new.qcow2"
t=$(now)
qemu-img create -q -f qcow2 -b "$W/t1/overlay.qcow2" -F qcow2 "$W/old.qcow2"; echo "layer old exit=$?"
qemu-img create -q -f qcow2 -b "$S/overlay.qcow2" -F qcow2 "$W/new.qcow2"; echo "layer new exit=$?"
qemu-nbd --format=qcow2 --connect=/dev/nbd0 "$W/old.qcow2"; echo "connect old exit=$?"
qemu-nbd --format=qcow2 --connect=/dev/nbd1 "$W/new.qcow2"; echo "connect new exit=$?"
n=0; while { [ ! -b "/dev/nbd0$ROOTP" ] || [ ! -b "/dev/nbd1$ROOTP" ]; } && [ "$n" -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
took "$t" "two layers, two connects, partitions visible"
echo "-- partitions old"; parts /dev/nbd0; blkid /dev/nbd0p* 2>&1
echo "-- partitions new"; parts /dev/nbd1; blkid /dev/nbd1p* 2>&1
command -v lsblk >/dev/null && lsblk -b -o NAME,SIZE,TYPE,FSTYPE,PARTTYPE /dev/nbd0 /dev/nbd1 2>&1
dmesg -C 2>/dev/null
t=$(now)
mount -o ro "/dev/nbd0$ROOTP" "$W/mnt-old"; echo "mount old exit=$?"
mount -o ro "/dev/nbd1$ROOTP" "$W/mnt-new"; echo "mount new exit=$?"
took "$t" "two mounts"
dmesg | tail -12
for side in old new; do
  for f in m28-a.txt m28-b.bin m28-c.txt; do
    if [ -e "$W/mnt-$side$USERHOME/$f" ]; then echo "replayed $side: $f present, $(stat -c %s "$W/mnt-$side$USERHOME/$f") bytes"; else echo "replayed $side: $f absent"; fi
  done
done
echo "-- the comparison program over the two mounted trees"
t=$(now); "$G" diff --old "$W/mnt-old" --new "$W/mnt-new" --json > "$O/03-diff.json" 2> "$O/03-diff.err"; echo "diff --json exit=$?"; took "$t" "diff --json"
echo "json bytes: $(stat -c %s "$O/03-diff.json")"; head -c 600 "$O/03-diff.err"
t=$(now); "$G" diff --old "$W/mnt-old" --new "$W/mnt-new" > "$O/03-diff.txt" 2>> "$O/03-diff.err"; echo "diff text exit=$?"; took "$t" "diff text"
echo "text lines: $(wc -l < "$O/03-diff.txt")"
python3 - "$O/03-diff.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
print("top-level keys:", sorted(d.keys()))
f = d.get("files", {})
for k in ("added", "removed", "modified"):
    v = f.get(k, [])
    print("files.%s: %d" % (k, len(v)))
def path(e):
    return e.get("path") if isinstance(e, dict) else e
added = [path(e) for e in f.get("added", [])]
for name in ("m28-a.txt", "m28-b.bin", "m28-c.txt"):
    print("added has %s: %s" % (name, any(p and p.endswith(name) for p in added)))
p = d.get("packages", {})
print("packages.manager:", p.get("manager"), "installed:", len(p.get("installed", [])), "removed:", len(p.get("removed", [])), "changed:", len(p.get("changed", [])))
s = d.get("services", {})
print("services.manager:", s.get("manager"))
print("skipped:", d.get("skipped"))
print("stats:", d.get("stats"))
PY
echo "-- the EFI partition, read-only, on both sides"
for side in old new; do
  [ "$side" = old ] && dev=/dev/nbd0 || dev=/dev/nbd1
  for p in "$dev"p*; do
    ty=$(blkid -o value -s TYPE "$p" 2>/dev/null)
    if [ "$ty" = vfat ]; then
      mount -o ro "$p" "$W/efi-$side"; echo "mount $p (vfat) exit=$?"
      echo "files on it: $(find "$W/efi-$side" -type f | wc -l)"
      umount "$W/efi-$side"
    fi
  done
done
echo "-- take it all down"
t=$(now)
umount "$W/mnt-old"; echo "umount old exit=$?"
umount "$W/mnt-new"; echo "umount new exit=$?"
qemu-nbd --disconnect /dev/nbd0; qemu-nbd --disconnect /dev/nbd1
wait_gone /dev/nbd0 5; echo "old gone: exit=$?"; wait_gone /dev/nbd1 5; echo "new gone: exit=$?"
took "$t" "unmount and disconnect"
echo "throwaway layers grew to: $(stat -c %s "$W/old.qcow2") and $(stat -c %s "$W/new.qcow2") bytes"
rm -f "$W/old.qcow2" "$W/new.qcow2"
pgrep -a qemu-nbd || echo "no qemu-nbd left"

echo
echo "#### C. the files underneath are unchanged"
sha256sum "$S/overlay.qcow2" "$W/t1/overlay.qcow2" "$MAIN" > "$W/after.sha"
if cmp -s "$W/before.sha" "$W/after.sha"; then echo "unchanged: yes"; else echo "unchanged: NO"; diff "$W/before.sha" "$W/after.sha"; fi
cat "$W/after.sha"
} > "$O/03-expose-and-compare.out" 2>&1
echo "03 done: $O/03-expose-and-compare.out"
