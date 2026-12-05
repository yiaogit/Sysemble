#!/bin/sh
# M2-8 spike 04: go back to the earlier state by putting the copies back.
# The target must be stopped. THIS ONE WRITES THE STATE DIRECTORY: each file is
# copied next to its place under a temporary name and renamed over it.
. "$(dirname "$0")/lib.sh"
{
echo "== before"; stat -c '%a %U:%G %s %n' "$S"/overlay.qcow2 "$S"/vars.fd 2>&1
t=$(now)
for f in "$W"/t1/*; do
  n=$(basename "$f")
  cp -p --sparse=always "$f" "$S/$n.m28tmp" && mv -f "$S/$n.m28tmp" "$S/$n" || echo "restore failed: $n"
done
sync
took "$t" "copy back, rename, sync"
echo "== after"; stat -c '%a %U:%G %s %n' "$S"/overlay.qcow2 "$S"/vars.fd 2>&1
sha256sum "$S/overlay.qcow2" "$W/t1/overlay.qcow2"
[ -e "$S/vars.fd" ] && sha256sum "$S/vars.fd" "$W/t1/vars.fd"
qemu-img info --output=json "$S/overlay.qcow2" | python3 -c "import json,sys; d=json.load(sys.stdin); print('format', d.get('format'), 'backing', d.get('full-backing-filename'), 'backing format', d.get('backing-filename-format'))"
ls -la "$S"
} > "$O/04-restore.out" 2>&1
echo "04 done: $O/04-restore.out"
