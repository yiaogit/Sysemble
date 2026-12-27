#!/usr/bin/env bash
# Start a system of the generality test in an emulator and write down from
# inside what is there (docs/plan/generality-test.md, section 3, step 7).
#
#   sudo bash from-inside.sh <system> <disk.raw> <disk.json> <directory> [<seconds>]
#
# Runs inside a workspace, as root. The disk itself is not changed: the
# emulator writes elsewhere. How our script gets in differs:
#
#   systemd   as a unit in the machine's own description (SMBIOS), which
#             systemd takes from there since version 256; nothing on the disk
#             is another. An older one gets the unit as a file in a copy
#   inittab   as one more line of it, in a copy
#   OpenRC    as a file in /etc/local.d of a copy
#   OpenWrt   typed at its console, which asks for no password
#
# One that asks a person for something at its first start does not get up here
# by itself. It is started as after that: `first` below says what is left out.
#
# A disk without a partition for the firmware has no boot loader: its kernel,
# when it has one, is handed over by the emulator, and so it is where the boot
# loader ends in the firmware (DIRECT=1 does so in any case). One that its maker
# keeps outside is beside the disk, as fetch.sh puts it: <disk.raw>.kernel.
#
# <disk.json> is what a look says of the disk. LOOK names a static build of
# the example `look`: it goes in too. What came out is in <directory>; it ends
# with 1 when the system did not start in time (default: 900 seconds).
set -euo pipefail
[ $# -ge 4 ] || { sed -n 2,24p "$0" >&2; exit 2; }
system=$1 disk=$2 about=$3 keep=$4 seconds=${5:-900}
here=$(cd "$(dirname "$0")" && pwd -P)
mkdir -p "$keep"
keep=$(cd "$keep" && pwd -P)
# Nothing of an earlier start: it would be taken for what this one told.
rm -rf "$keep/answers" "$keep/console.txt" "$keep/emulator.txt"
# Not beside the disk: that lies with the repository on the host, and there the
# empty part of a copy takes as much room as the rest.
work=$(mktemp -d /var/tmp/inside.XXXXXX)
emulator=""
clean() {
  [ -z "$emulator" ] || kill "$emulator" 2>/dev/null || true
  rm -rf "$work"
}
trap clean EXIT

# ---- What goes in and what comes out are disks without a file system: a
# system that is there for one purpose may know none of ours.
mkdir "$work/in"
cp "$here/inside.sh" "$work/in/"
[ -z "${LOOK:-}" ] || install -m 755 "$LOOK" "$work/in/look"
tar -cf "$work/in.raw" -C "$work/in" .
truncate -s %1M "$work/in.raw"
truncate -s 96M "$work/out.raw"
# One line for any shell. The disks are found by their serial numbers. A system
# without tar (openEuler's image for clouds) has cpio, which reads and writes the
# same.
enter='sleep 20; for d in /sys/block/*; do case "$(cat $d/serial 2>/dev/null)" in inside-in) i=/dev/${d##*/};; inside-out) o=/dev/${d##*/};; esac; done; mkdir -p /run/inside; cd /run/inside && { tar -xf $i || cpio -id -H ustar <$i; } && sh inside.sh /run/inside/answers; cd /run/inside; tar -cf $o answers || find answers | cpio -o -H ustar >$o; sync; poweroff -f || poweroff'

machine=$(uname -m)
case "$machine" in
  aarch64)
    code=/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd vars=/usr/share/AAVMF/AAVMF_VARS.fd
    # Some are built for processors since Armv8.2 only, and their first program
    # ends at once on an older one.
    set -- qemu-system-aarch64 -machine virt -cpu neoverse-n1 ;;
  x86_64)
    code=/usr/share/OVMF/OVMF_CODE_4M.fd vars=/usr/share/OVMF/OVMF_VARS_4M.fd
    set -- qemu-system-x86_64 -machine q35 -cpu max ;;
  *) echo "from-inside: no emulator for $machine" >&2; exit 2 ;;
esac
cp "$vars" "$work/vars.fd"
start=$disk snapshot=on typed=""
# Which systemd it is stands in the name of its own library. Where that is not
# in one of the usual places it is taken for a new one.
# shellcheck disable=SC2016 # ROOT is for the command, not for here
of_systemd=$(bash "$here/mounted.sh" "$disk" "$about" bash -c '
  for one in "$ROOT"/usr/lib/systemd "$ROOT"/usr/lib64/systemd "$ROOT"/lib/systemd "$ROOT"/usr/lib/*-linux-*/systemd; do
    for one in "$one"/libsystemd-shared-*.so; do
      [ ! -e "$one" ] || { one=${one##*-shared-}; echo "${one%%[!0-9]*}"; exit; }
    done
  done
  [ ! -f "$ROOT/etc/inittab" ] || echo 0')
in_a_copy() { # a command that changes it, and its words
  start=$work/copy.raw snapshot=off
  cp --sparse=always --reflink=auto "$disk" "$start"
  WRITABLE=1 bash "$here/mounted.sh" "$start" "$about" bash -c "$@"
}
first=""
if [ "$system" = ipfire ]; then
  # The first start gives its partition the whole disk, starts again, and then
  # waits at the screen for names, passwords and network cards.
  # shellcheck disable=SC2016 # ROOT is for the command, not for here
  first='rm -f "$ROOT/.partresize"; : >"$ROOT/var/ipfire/main/firstsetup_ok"; '
fi
case "$system" in
  openwrt) typed=1 ;;
  alpine)
    # shellcheck disable=SC2016 # ROOT is for the command, not for here
    in_a_copy '
      printf "#!/bin/sh\n(%s) &\n" "$1" >"$ROOT/etc/local.d/inside.start"
      chmod 755 "$ROOT/etc/local.d/inside.start"
      ln -sf /etc/init.d/local "$ROOT/etc/runlevels/default/local"' - "$enter" ;;
  *)
    unit=$(printf '[Unit]\nDescription=What is there\nAfter=multi-user.target cloud-final.service\n[Service]\nType=oneshot\nExecStart=/bin/sh -c '\''%s'\''\n' "${enter//\$/\$\$}" | base64 -w0)
    if [ "$of_systemd" = 0 ]; then
      # shellcheck disable=SC2016 # ROOT is for the command, not for here
      in_a_copy "$first"'
        printf "#!/bin/sh\n%s\n" "$1" >"$ROOT/etc/what-is-there"
        chmod 755 "$ROOT/etc/what-is-there"
        # BusyBox has nothing in the first two fields.
        if grep -q "^::" "$ROOT/etc/inittab"; then line="::once:"; else line="wt:2345:once:"; fi
        echo "$line/bin/sh /etc/what-is-there" >>"$ROOT/etc/inittab"' - "$enter"
    elif [ "${of_systemd:-256}" -lt 256 ]; then
      # With the label that its own units have, where files have one.
      # shellcheck disable=SC2016 # ROOT is for the command, not for here
      in_a_copy '
        at=$ROOT/etc/systemd/system
        mkdir -p "$at/multi-user.target.wants"
        printf "%s" "$1" | base64 -d >"$at/what-is-there.service"
        ln -s ../what-is-there.service "$at/multi-user.target.wants/what-is-there.service"
        own=$(getfattr -h -n security.selinux --only-values "$ROOT/usr/lib/systemd/system/multi-user.target" 2>/dev/null | tr -d "\\0")
        [ -z "$own" ] || setfattr -h -n security.selinux -v "$own" "$at/what-is-there.service"' - "$unit"
    else
      wants=$(printf '[Unit]\nWants=what-is-there.service\n' | base64 -w0)
      set -- "$@" -smbios "type=11,value=io.systemd.credential.binary:systemd.extra-unit.what-is-there.service=$unit" \
        -smbios "type=11,value=io.systemd.credential.binary:systemd.unit-dropin.multi-user.target=$wants"
    fi ;;
esac
firmware='.partitiontable.partitions[] | select((.type | ascii_upcase) | . == "C12A7328-F81F-11D2-BA4B-00A0C93EC93B" or . == "EF")'
# The firmware also starts from a partition of another type when its file system
# is a FAT with a boot loader where it looks: OpenWrt's disks for PCs are so.
# shellcheck disable=SC2016 # BESIDE is for the command, not for here
has_loader() {
  sfdisk --json "$disk" 2>/dev/null | jq -e "$firmware" >/dev/null && return 0
  bash "$here/mounted.sh" "$disk" "$about" bash -c '
    shopt -s nullglob nocaseglob
    for one in "$BESIDE"/*/efi/boot/boot*.efi; do exit 0; done
    exit 1'
}
ours=""
if [ -n "${DIRECT:-}" ] || ! has_loader; then
  [ ! -s "$disk.kernel" ] || cp "$disk.kernel" "$work/kernel"
  # shellcheck disable=SC2016 # ROOT is for the command, not for here
  bash "$here/mounted.sh" "$disk" "$about" bash -c '
    cd "$ROOT/boot" 2>/dev/null || exit 0
    [ ! -s "$1/kernel" ] || exit 0
    for one in vmlinuz* Image vmlinux* kernel-*; do
      [ -f "$one" ] || continue
      cp "$one" "$1/kernel"
      [ ! -f "config-${one#*-}" ] || cp "config-${one#*-}" "$1/config"
      break
    done
    for one in initramfs*.img initrd*; do
      case "$one" in *fallback*) continue ;; esac
      [ ! -f "$one" ] || { cp "$one" "$1/first-files"; break; }
    done' - "$work"
  [ -s "$work/kernel" ] || { echo "from-inside: $system has neither a boot loader nor a kernel, so it does not start"; exit 1; }
  # A kernel for one kind of board only: no use to wait for it.
  if [ -s "$work/config" ] && ! grep -qE '^CONFIG_VIRTIO_BLK=[ym]$' "$work/config"; then
    echo "from-inside: the kernel of $system has no driver for the disks of this emulator, so it was not started"
    exit 1
  fi
  number=$(jq -r '.root // ""' "$about")
  # No boot loader says anything to it: compare.py has to know that this is ours.
  ours="root=/dev/vda${number#0} rw console=tty0 console=ttyS0 console=ttyAMA0"
  set -- "$@" -kernel "$work/kernel" -append "$ours"
  [ ! -s "$work/first-files" ] || set -- "$@" -initrd "$work/first-files"
  # The emulator can start one for this processor by itself. With the firmware
  # in between that of the reference of OpenEmbedded says nothing at all.
  [ "$machine" != aarch64 ] || code=""
fi
if [ -n "$code" ]; then
  set -- "$@" -drive "if=pflash,format=raw,unit=0,readonly=on,file=$code" -drive "if=pflash,format=raw,unit=1,file=$work/vars.fd"
fi
"$@" -smp 2 -m 2048 -display none -no-reboot -monitor none \
  -drive "if=none,id=root,format=raw,snapshot=$snapshot,file=$start" -device virtio-blk-pci,drive=root,bootindex=1 \
  -drive "if=none,id=in,format=raw,readonly=on,file=$work/in.raw" -device virtio-blk-pci,drive=in,serial=inside-in \
  -drive "if=none,id=out,format=raw,file=$work/out.raw" -device virtio-blk-pci,drive=out,serial=inside-out \
  -nic user,model=virtio-net-pci,restrict=on \
  -chardev "socket,id=console,path=$work/console,server=on,wait=off,logfile=$keep/console.txt" -serial chardev:console \
  >"$keep/emulator.txt" 2>&1 &
emulator=$!
if [ -n "$typed" ]; then
  python3 -I - "$work/console" "$keep/console.txt" "$enter" <<'P' &
import socket, sys, threading, time
place, log, line = sys.argv[1:]
for _ in range(50):
    try:
        console = socket.socket(socket.AF_UNIX)
        console.connect(place)
        break
    except OSError:
        time.sleep(0.2)
# Nobody else reads there, and a console that is not read stands still.
def read():
    while console.recv(4096):
        pass
threading.Thread(target=read, daemon=True).start()
# Until it says that a key gives a shell; then give the start some time.
while "activate this console" not in open(log, errors="replace").read():
    time.sleep(2)
time.sleep(40)
console.sendall(b"\n")
time.sleep(3)
# A console takes no long line at once.
for at in range(0, len(line), 32):
    console.sendall(line[at:at + 32].encode())
    time.sleep(0.3)
console.sendall(b"\n")
time.sleep(3600)
P
  typist=$!
fi
waited=0 stands=""
while [ -z "$stands" ] && kill -0 "$emulator" 2>/dev/null && [ "$waited" -lt "$seconds" ]; do
  sleep 5
  waited=$((waited + 5))
  # New firmware runs nothing in memory that was asked for as data, which boot
  # loaders of some years ago do. It says so and stands still.
  if [ -z "$ours" ] && grep -aqE '^(Synchronous Exception at|!!!! X64 Exception Type)' "$keep/console.txt" 2>/dev/null; then
    stands=1
  fi
done
[ -z "$typed" ] || kill "$typist" 2>/dev/null || true
kill "$emulator" 2>/dev/null || true
wait "$emulator" 2>/dev/null || true
emulator=""
if [ -n "$stands" ]; then
  echo "from-inside: the boot loader of $system ends in the firmware of this emulator, so its kernel is started without the two"
  clean
  trap - EXIT
  exec env DIRECT=1 bash "$here/from-inside.sh" "$system" "$disk" "$about" "$keep" "$seconds"
fi
if tar -tf "$work/out.raw" >/dev/null 2>&1 && tar -xf "$work/out.raw" -C "$keep" --no-same-owner && [ -s "$keep/answers/finished" ]; then
  [ -z "$ours" ] || printf '%s\n' "$ours" >"$keep/answers/our-line"
  echo "from-inside: $system told what is there after $waited s: $(wc -l <"$keep/answers/processes") processes"
else
  echo "from-inside: $system did not tell what is there in $waited s; the end of its console:"
  tail -c 600 "$keep/console.txt" 2>/dev/null | tr -d '\r' || true
  exit 1
fi
