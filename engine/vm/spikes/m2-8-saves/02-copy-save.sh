#!/bin/sh
# M2-8 spike 02: a save point as plain copies of the files that change.
# The target must be stopped. Reads the state directory, writes only $W/t1.
. "$(dirname "$0")/lib.sh"
{
echo "== state directory"; ls -la "$S"
echo "== overlay"; qemu-img info --output=json "$S/overlay.qcow2"
rm -rf "$W/t1"; mkdir -p "$W/t1"
echo "== copy"
t=$(now)
for f in "$S"/overlay.qcow2 "$S"/vars.fd "$S"/disk-*.qcow2; do
  [ -e "$f" ] || continue
  cp -p --sparse=always "$f" "$W/t1/$(basename "$f")" || echo "copy failed: $f"
done
took "$t" "copy"
t=$(now); sync; took "$t" "sync"
echo "== sizes: apparent bytes / bytes on disk"
for f in "$S"/overlay.qcow2 "$S"/vars.fd "$S"/disk-*.qcow2 "$W"/t1/*; do
  [ -e "$f" ] || continue
  echo "$(du --apparent-size -B1 "$f" | cut -f1) $(du -B1 "$f" | cut -f1) $f"
done
echo "== digests (and how long they take)"
t=$(now); sha256sum "$S/overlay.qcow2" "$W/t1/overlay.qcow2"; took "$t" "sha256 of both overlays"
[ -e "$S/vars.fd" ] && sha256sum "$S/vars.fd" "$W/t1/vars.fd"
echo "== modes"; stat -c '%a %U:%G %s %n' "$S"/overlay.qcow2 "$S"/vars.fd "$W"/t1/* 2>&1
echo "== room left"; df -B1 /var/tmp | tail -1
} > "$O/02-copy-save.out" 2>&1
echo "02 done: $O/02-copy-save.out"
