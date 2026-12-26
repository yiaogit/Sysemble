#!/usr/bin/env bash
# Start the disk reader in QEMU on one disk, and print what it found.
#
#   try-in-qemu.sh <reader.img> <disk> [<job.json> [<directory>]]
#
# Neither file is written to. Without a job the reader is asked for a look
# with the exam. With a directory, every file of the answer is put there and
# the console beside them. QEMU uses KVM where there is one and emulation
# elsewhere, which is slow: minutes, not seconds.
#
# Needs qemu-system-x86_64 with OVMF, or qemu-system-aarch64 with AAVMF for an
# arm64 image (the manifest beside the image says which it is), and python3.
# QEMU_MEMORY (MiB), QEMU_CPUS and QEMU_LIMIT (seconds) change its size.
set -euo pipefail
usage() { sed -n '2,/^set /{/^set /!s/^# \{0,1\}//p;}' "$0" >&2; exit 2; }
case "$#" in 2 | 3 | 4) ;; *) usage ;; esac
image=$1 disk=$2 job=${3:-} keep=${4:-}
here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

arch=$(uname -m)
if [ -f "$(dirname "$image")/sysemble-reader.json" ]; then
  arch=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["arch"])' \
    "$(dirname "$image")/sysemble-reader.json")
fi
first() { for file in "$@"; do [ ! -f "$file" ] || { echo "$file"; return; }; done; echo "no firmware for $arch" >&2; exit 1; }
accel=(-accel "tcg,thread=multi" -cpu max)
case "$arch" in
  x86_64 | amd64)
    [ ! -w /dev/kvm ] || [ "$(uname -m)" != x86_64 ] || accel=(-accel kvm -cpu host)
    machine=(qemu-system-x86_64 -machine q35)
    code=$(first /usr/share/OVMF/OVMF_CODE_4M.fd /usr/share/OVMF/OVMF_CODE.fd /usr/share/edk2/x64/OVMF_CODE.4m.fd)
    vars=$(first /usr/share/OVMF/OVMF_VARS_4M.fd /usr/share/OVMF/OVMF_VARS.fd /usr/share/edk2/x64/OVMF_VARS.4m.fd)
    ;;
  aarch64 | arm64)
    [ ! -w /dev/kvm ] || [ "$(uname -m)" != aarch64 ] || accel=(-accel kvm -cpu host)
    machine=(qemu-system-aarch64 -machine virt)
    code=$(first /usr/share/AAVMF/AAVMF_CODE.fd /usr/share/edk2/aarch64/QEMU_EFI-pflash.raw)
    vars=$(first /usr/share/AAVMF/AAVMF_VARS.fd /usr/share/edk2/aarch64/vars-template-pflash.raw)
    ;;
  *) echo "no way to start an image for $arch" >&2; exit 1 ;;
esac
cp "$vars" "$work/vars"
python3 "$here/exchange.py" job "$work/exchange" ${job:+"$job"}

started=$SECONDS
ended=0
timeout "${QEMU_LIMIT:-1800}" "${machine[@]}" "${accel[@]}" \
  -m "${QEMU_MEMORY:-1536}" -smp "${QEMU_CPUS:-2}" -nodefaults -no-reboot -display none \
  -drive if=pflash,format=raw,readonly=on,file="$code" -drive if=pflash,format=raw,file="$work/vars" \
  -drive if=none,id=own,format=raw,snapshot=on,file="$image" -device virtio-blk-pci,drive=own,bootindex=1 \
  -drive if=none,id=judged,format=raw,snapshot=on,file="$disk" -device virtio-blk-pci,drive=judged \
  -drive if=none,id=exchange,format=raw,file="$work/exchange" -device virtio-blk-pci,drive=exchange \
  -device virtio-serial-pci -chardev file,id=console,path="$work/console" \
  -device virtconsole,chardev=console >"$work/qemu" 2>&1 || ended=$?
echo "--- the console:"
tr -d '\r' <"$work/console" | sed 's/.*BdsDxe.*//;/^$/d' | tail -n 40
[ "$ended" -eq 0 ] || { echo "--- QEMU ended with $ended:"; cat "$work/qemu"; }
echo "--- the answer, after $((SECONDS - started)) s (${accel[1]%%,*}):"
if [ -n "$keep" ]; then
  mkdir -p "$keep"
  cp "$work/console" "$keep/console.log"
fi
python3 "$here/exchange.py" answer "$work/exchange" ${keep:+"$keep"}
