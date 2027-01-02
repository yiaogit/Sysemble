#!/usr/bin/env bash
# tools/generality/whole-disk.py makes a disk out of directories: the table, the
# names and the numbers of the partitions are those that were asked for, and every
# file is there with its owner and its rights. Needs root, sfdisk, mkfs.ext4,
# mksquashfs, mkfs.vfat and mcopy; says so where one is missing.
# shellcheck disable=SC2016 # other shells read those lines
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
for tool in sfdisk mkfs.ext4 mksquashfs unsquashfs mkfs.vfat mcopy mdir debugfs blkid jq; do
  command -v "$tool" >/dev/null || PATH=$PATH:/usr/sbin:/sbin
  command -v "$tool" >/dev/null || { echo "SKIP: no $tool"; echo "SUMMARY 0 passed, 0 failed"; exit 0; }
done
if [ "$(id -u)" -ne 0 ]; then
  sudo -n true 2>/dev/null || { echo "SKIP: this needs root"; echo "SUMMARY 0 passed, 0 failed"; exit 0; }
  exec sudo -n bash "$0"
fi
passed=0 failed=0
expect() { # what command...
  local what=$1
  shift
  if "$@" >/dev/null 2>&1; then passed=$((passed + 1)) && echo "PASS $what"; else failed=$((failed + 1)) && echo "FAIL $what"; fi
}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tool=$here/../generality/whole-disk.py

product=$work/one
mkdir -p "$product/root/bin" "$product/root/etc" "$product/part-1/EFI/BOOT" "$product/part-3/log"
echo 'root:x:0:0::/:/bin/sh' >"$product/root/etc/passwd"
echo program >"$product/root/bin/tool"
chmod 4755 "$product/root/bin/tool"
ln -s tool "$product/root/bin/other"
echo loader >"$product/part-1/EFI/BOOT/BOOTAA64.EFI"
echo line >"$product/part-3/log/messages"
chown 1000:1001 "$product/part-3/log/messages"
chmod 640 "$product/part-3/log/messages"
cat >"$product/disk.json" <<'P'
{"table": "gpt", "root": 2, "root_filesystem": "squashfs", "partitions": [
 {"number": 1, "filesystem": "vfat", "bytes": 67108864, "label": "BOOT", "uuid": "439A-9184", "partuuid": "10CE8766-BA38-4304-9B65-198601F08CBC", "partlabel": "boot", "mounted_at": "/boot"},
 {"number": 2, "filesystem": "squashfs", "bytes": 805306368, "label": "", "uuid": "", "partuuid": "5E45B699-B2E7-4969-949D-BB333094F6D4", "partlabel": "root", "mounted_at": "/"},
 {"number": 3, "filesystem": "ext4", "bytes": 1073741824, "label": "data", "uuid": "86a33e95-cd91-42dc-be80-2d563dce8a4a", "partuuid": "CB0B036F-FB1B-48B2-BBEF-CE4EC4A731E7", "partlabel": "data", "mounted_at": "/var"},
 {"number": 4, "filesystem": null, "bytes": 402653184, "label": null, "uuid": null, "partuuid": "D5D9650C-DAFB-4920-94CD-A21295AB3528", "partlabel": "other", "mounted_at": null}]}
P
disk=$work/one.raw
expect "a disk is made" python3 -I "$tool" "$product" "$disk"
table=$(sfdisk -J "$disk")
said() { [ "$(jq -r "$1" <<<"$table")" = "$2" ]; }
expect "with the table that was asked for" said .partitiontable.label gpt
expect "and all partitions, in their order" said '[.partitiontable.partitions[].name] | join(" ")' "boot root data other"
expect "with their numbers" said '[.partitiontable.partitions[].uuid] | join(" ")' "10CE8766-BA38-4304-9B65-198601F08CBC 5E45B699-B2E7-4969-949D-BB333094F6D4 CB0B036F-FB1B-48B2-BBEF-CE4EC4A731E7 D5D9650C-DAFB-4920-94CD-A21295AB3528"
# One partition by itself.
cut_out() { # number
  local start size
  read -r start size < <(jq -r --argjson n "$1" '.partitiontable.partitions[$n - 1] | "\(.start) \(.size)"' <<<"$table")
  dd if="$disk" of="$work/$1.img" bs=512 skip="$start" count="$size" status=none
}
for number in 1 2 3 4; do cut_out "$number"; done
is() { [ "$(blkid -p -o value -s "$2" "$work/$1.img")" = "$3" ]; }
expect "the first is FAT, with its number" is 1 UUID 439A-9184
expect "and its name" is 1 LABEL BOOT
expect "its file is there" bash -c 'mcopy -i "$1" ::/EFI/BOOT/BOOTAA64.EFI - | grep -qx loader' - "$work/1.img"
expect "the root is a squashfs" is 2 TYPE squashfs
unsquashfs -n -q -d "$work/back" "$work/2.img" >/dev/null 2>&1 || true
same() { [ "$(cd "$1" && find . -printf '%M %U %G %P %l\n' | sort)" = "$(cd "$2" && find . -printf '%M %U %G %P %l\n' | sort)" ]; }
expect "with the same names, links, owners and rights" same "$product/root" "$work/back"
expect "the third is ext4, with its number" is 3 UUID 86a33e95-cd91-42dc-be80-2d563dce8a4a
about=$(debugfs -R "stat /log/messages" "$work/3.img" 2>/dev/null)
expect "its file has its owner and its rights" grep -qE "Mode: +0640" <<<"$about"
expect "and the group" grep -qE "User: +1000 +Group: +1001" <<<"$about"
expect "the fourth has no file system" bash -c '! blkid -p "$1"' - "$work/4.img"

# The older table, and the sizes as they are.
jq '.table = "dos" | .partitions |= [.[0, 1] | .bytes = 50331648 | .partuuid = "7c2e41d5-0\(.number)" | del(.partlabel)]' "$product/disk.json" >"$work/disk.json"
mv "$work/disk.json" "$product/disk.json"
expect "the older table" python3 -I "$tool" "$product" "$disk" --as-it-is
table=$(sfdisk -J "$disk")
expect "has its number" said .partitiontable.id 0x7c2e41d5
expect "and the sizes that were asked for" said '[.partitiontable.partitions[].size] | join(" ")' "98304 98304"
jq '.partitions[1].filesystem = "ufs"' "$product/disk.json" >"$work/disk.json"
mv "$work/disk.json" "$product/disk.json"
expect "a file system that it cannot make is refused" bash -c '! python3 -I "$1" "$2" "$3"' - "$tool" "$product" "$disk"

echo
echo "SUMMARY $passed passed, $failed failed"
[ "$failed" = 0 ]
