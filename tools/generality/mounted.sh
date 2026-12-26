#!/usr/bin/env bash
# Mount the system on a raw disk read-only, put together as a look says it is,
# and run a command that finds its root in $ROOT. As root, inside a workspace:
#
#   mounted.sh <disk.raw> <disk.json> <command>...
#
# <disk.json> is what the look says of the disk (`.report.disk`): which
# partition or subvolume the root is, and where the others are. Those that the
# system mounts nowhere are at $BESIDE/<number>, where they can be read. With
# WRITABLE=1 the command can change what is mounted: only for a copy. With
# ROOT_FROM=<directory> the root is what lies there, in the place of its
# partition: for one that nobody can write to, and that was unpacked. What the
# partitions are called is in the file $PARTITIONS, as the example `look` takes
# it: without it no rule can say whether what is mounted at boot is on the disk.
set -euo pipefail
[ $# -ge 3 ] || { sed -n 2,15p "$0" >&2; exit 2; }
disk=$1 about=$2
shift 2
partition=$(jq -r '.root // 0' "$about") subvolume=$(jq -r '.root_subvolume // empty' "$about")
work=$(mktemp -d)
readonly=--read-only
[ -z "${WRITABLE:-}" ] || readonly=""
loop=$(losetup --find --show $readonly --partscan "$disk")
clean() {
  umount -R "$work/root" 2>/dev/null || true
  umount "$work"/beside/* 2>/dev/null || true
  losetup -d "$loop" 2>/dev/null || true
  rm -rf "$work"
}
trap clean EXIT
udevadm settle 2>/dev/null || sleep 1
mkdir "$work/root" "$work/beside"
# One partition with one more option: read-only, but for a copy. A part that
# cannot be written to is not written to in a copy either.
put() { # number place option
  local from=$loop kind options=nodev,nosuid,noexec${3:+,$3} more=
  [ "$1" = 0 ] || from=${loop}p$1
  kind=$(blkid -p -o value -s TYPE "$from" || true)
  if [ -n "$readonly" ] || ! mount -t "$kind" -o "rw,$options" "$from" "$work/root$2" 2>/dev/null; then
    case "$kind" in ext3 | ext4) more=,noload ;; xfs) more=,norecovery ;; esac
    mount -t "$kind" -o "ro,$options$more" "$from" "$work/root$2"
  fi
}
if [ -n "${ROOT_FROM:-}" ]; then mount --bind "$ROOT_FROM" "$work/root"; else
  put "$partition" / "${subvolume:+subvol=$subvolume}"
fi
# The other parts of the same btrfs, as the system's own fstab has them, and
# the other partitions. The root may be the part that btrfs mounts by itself:
# then nothing on the disk names it, and the others are there all the same.
if [ "$(findmnt -n -o FSTYPE "$work/root")" = btrfs ] && [ -f "$work/root/etc/fstab" ]; then
  awk '!/^[ \t]*#/ && $2 ~ /^\// && $2 != "/" && $4 ~ /subvol(id)?=/ { match($4, /subvol(id)?=[^,]*/); print $2, substr($4, RSTART, RLENGTH) }' "$work/root/etc/fstab" |
    while read -r place option; do put "$partition" "$place" "$option" || true; done
fi
jq -r --argjson root "$partition" '.partitions[] | select(.mounted_at != null and .number != $root) | "\(.number) \(.mounted_at)"' "$about" |
  while read -r number place; do put "$number" "$place" "" || true; done
for number in $(jq -r --argjson root "$partition" '.partitions[] | select(.mounted_at == null and .number != $root and (.filesystem // "swap") != "swap") | .number' "$about"); do
  mkdir "$work/beside/$number"
  mount -o ro,nodev,nosuid,noexec "${loop}p$number" "$work/beside/$number" 2>/dev/null || rmdir "$work/beside/$number"
done
numbers=$(jq -r '.partitions[].number' "$about")
for number in ${numbers:-0}; do
  from=$loop
  [ "$number" = 0 ] || from=${loop}p$number
  is() { blkid -p -o value -s "$1" "$from" 2>/dev/null || true; }
  jq --argjson number "$number" --arg label "$(is LABEL)" --arg uuid "$(is UUID)" --arg partuuid "$(is PART_ENTRY_UUID)" --arg partlabel "$(is PART_ENTRY_NAME)" \
    '[.partitions[] | select(.number == $number)] + [{number: $number}] | first
      | . + ({label: $label, uuid: $uuid, partuuid: $partuuid, partlabel: $partlabel} | with_entries(select(.value != "")))' "$about"
done | jq -s . >"$work/partitions.json"
ROOT=$work/root BESIDE=$work/beside PARTITIONS=$work/partitions.json "$@"
