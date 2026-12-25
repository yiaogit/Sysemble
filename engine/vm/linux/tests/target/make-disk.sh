#!/usr/bin/env bash
# make-disk.sh IMAGE-DIR OUT [plain]: a raw disk that boots through UEFI, out of
# the workspace image (kernel, initial RAM disk, root file system) and the
# host's systemd-boot. Nothing is downloaded and nothing needs root.
# `plain`: without the test program, its consoles as an installed system has
# them, for the peer targets of tools/e2e/runtime_real.sh
# (SYSEMBLE_E2E_PEER_DISK).
set -euo pipefail
image=$1 out=$2 kind=${3:-test} here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "$(dirname "$out")/make-disk.XXXXXX")
trap 'rm -rf "$work"' EXIT
export MTOOLS_SKIP_CHECK=1
root=$work/root.img esp=$work/esp.img

cp --reflink=auto --sparse=always "$image/disk.img" "$root"
# What makes the image a workspace has no place in either.
masked="systemd.mask=sysemble-bootstrap.service systemd.mask=sysemble-vm-agent.service"
if [ "$kind" = plain ]; then
  options="console=tty0 console=hvc0 $masked"
  # In a workspace sshd is the bootstrap's to start, and only there.
  debugfs -w "$root" >/dev/null 2>&1 <<COMMANDS
rm /etc/systemd/system/ssh.service.d/sysemble-env.conf
COMMANDS
else
  # No console=hvc0 and no login there: the serial port belongs to the test
  # program alone.
  options="console=tty0 systemd.unit=multi-user.target $masked systemd.mask=serial-getty@hvc0.service"
  debugfs -w "$root" >/dev/null 2>&1 <<COMMANDS
mkdir /usr/local/lib/sysemble-target
write "$here/guest.py" /usr/local/lib/sysemble-target/guest.py
write "$here/target.service" /etc/systemd/system/target-test.service
symlink /etc/systemd/system/multi-user.target.wants/target-test.service /etc/systemd/system/target-test.service
COMMANDS
  debugfs -R "stat /usr/local/lib/sysemble-target/guest.py" "$root" 2>/dev/null | grep -q '^Inode' \
    || { echo "make-disk: the test program did not get into the image" >&2; exit 1; }
fi

truncate -s 256M "$esp"
mkfs.fat -F 32 "$esp" >/dev/null
mmd -i "$esp" ::EFI ::EFI/BOOT ::loader ::loader/entries
mcopy -i "$esp" /usr/lib/systemd/boot/efi/systemd-bootx64.efi ::EFI/BOOT/BOOTX64.EFI
mcopy -i "$esp" "$image/vmlinuz" ::vmlinuz
mcopy -i "$esp" "$image/initrd.img" ::initrd.img
cat >"$work/entry.conf" <<ENTRY
title Sysemble target $kind
linux /vmlinuz
initrd /initrd.img
options root=/dev/vda2 rw rootfstype=ext4 $options
ENTRY
printf 'timeout 1\ndefault entry.conf\n' >"$work/loader.conf"
mcopy -i "$esp" "$work/loader.conf" ::loader/loader.conf
mcopy -i "$esp" "$work/entry.conf" ::loader/entries/entry.conf

bytes=$(stat -c %s "$root")
rm -f "$out"
truncate -s $((bytes + 300 * 1048576)) "$out"
printf 'label: gpt\nstart=2048, size=524288, type=U\nstart=526336, size=%s, type=L\n' $((bytes / 512)) | sfdisk -q "$out"
dd if="$esp" of="$out" bs=1M seek=1 conv=notrunc,sparse status=none
dd if="$root" of="$out" bs=1M seek=257 conv=notrunc,sparse status=none
