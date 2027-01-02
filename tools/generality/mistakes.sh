#!/usr/bin/env bash
# Make one of somebody's mistakes on a copy of a system's disk (step 6 of
# section 3 in docs/plan/generality-test.md). As root, inside a workspace:
#
#   mistakes.sh <disk.raw> <disk.json> <directory with N.sh> <N> <copy.raw>
#
# Each has a copy of its own: together they could hide each other, or one could
# be taken for another. The script finds the root of the system in $ROOT and
# changes what is there. A root that nobody can write to (squashfs, erofs) is
# unpacked, changed and packed again. Ends with 1 when the script failed, or
# left everything as it was. What it changed is said behind "made N.sh"
# (changed.py): whoever judges the mistake goes by that.
set -euo pipefail
[ $# -eq 5 ] || { sed -n 2,13p "$0" >&2; exit 2; }
disk=$1 about=$2 script=$(cd "$3" && pwd -P)/$4.sh copy=$5
here=$(cd "$(dirname "$0")" && pwd -P)
[ -f "$script" ] || { echo "mistakes: there is no $script" >&2; exit 2; }
cp --sparse=always --reflink=auto "$disk" "$copy"
number=$(jq -r '.root // 0' "$about")
loop=$(losetup --find --show --partscan "$copy")
# On a file system of the workspace itself: beside the copy, in a directory that
# a host shares, nobody can give a file to somebody else, as unpacking does.
work=$(mktemp -d "${TMPDIR:-/var/tmp}/mistakes.XXXXXX")
clean() {
  umount "$work/mounted" 2>/dev/null || true
  losetup -d "$loop" 2>/dev/null || true
  rm -rf --one-file-system "$work"
}
trap clean EXIT
udevadm settle 2>/dev/null || sleep 1
part=$loop
[ "$number" = 0 ] || part=${loop}p$number
kind=$(blkid -p -o value -s TYPE "$part" || true)
rc=0
case "$kind" in
  squashfs | erofs)
    mkdir "$work/mounted" "$work/root"
    mount -o ro "$part" "$work/mounted"
    cp -a "$work/mounted/." "$work/root/"
    umount "$work/mounted"
    slot=$(blockdev --getsize64 "$part")
    before=$(unsquashfs -s "$part" 2>/dev/null | awk '/^Compression/ { by = $2 } /^Block size/ { size = $3 } END { print "-comp", by, "-b", size }') || true
    losetup -d "$loop"
    # With the other partitions where the system has them: what is put into one
    # of them goes there, and not below it.
    ROOT_FROM=$work/root WRITABLE=1 bash "$here/mounted.sh" "$copy" "$about" python3 -I "$here/changed.py" sh "$script" >"$work/said" 2>&1 || rc=$?
    # As it was packed before, or as small as it gets.
    if [ "$kind" = squashfs ]; then
      for as in "$before" "${before% *} 1M" "-comp xz -b 1M"; do
        # shellcheck disable=SC2086 # several options
        mksquashfs "$work/root" "$work/image" -noappend -no-progress $as >/dev/null
        [ "$(stat -c %s "$work/image")" -gt "$slot" ] || break
      done
    else
      for as in -zlz4hc,12 -zlzma,9 -zzstd,19; do
        mkfs.erofs "$as" "$work/image" "$work/root" >/dev/null 2>&1 || continue
        [ "$(stat -c %s "$work/image")" -gt "$slot" ] || break
      done
    fi
    loop=$(losetup --find --show --partscan "$copy")
    udevadm settle 2>/dev/null || sleep 1
    part=$loop
    [ "$number" = 0 ] || part=${loop}p$number
    [ "$(stat -c %s "$work/image")" -le "$slot" ] || { echo "mistakes: packed again it is larger than its partition" >&2; exit 2; }
    dd if="$work/image" of="$part" bs=1M conv=fsync status=none ;;
  *)
    losetup -d "$loop"
    WRITABLE=1 bash "$here/mounted.sh" "$copy" "$about" python3 -I "$here/changed.py" sh "$script" >"$work/said" 2>&1 || rc=$? ;;
esac
if [ "$rc" = 0 ]; then echo "made ${script##*/}"; grep '^changed: ' "$work/said"; else
  echo "FAILED ${script##*/}: $(tail -3 "$work/said" | tr '\n' ' ')"
  exit 1
fi
