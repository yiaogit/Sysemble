#!/bin/bash
# make-disk.sh IMAGE-DIR OUT: a raw disk that starts through EFI, from the
# workspace image's own kernel, initial RAM disk and root file system and the
# host's systemd-boot. Needs no root. OUT gets disk.img.
set -euo pipefail
image=$1 out=$2 here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"; cd "$out"
cp --reflink=auto --sparse=always "$image/disk.img" root.img
debugfs -w root.img >/dev/null 2>&1 <<CMD
mkdir /usr/local/lib/lx15
write $here/guest.py /usr/local/lib/lx15/guest.py
write $here/lx15.service /etc/systemd/system/lx15.service
symlink /etc/systemd/system/multi-user.target.wants/lx15.service /etc/systemd/system/lx15.service
CMD
debugfs -R "stat /usr/local/lib/lx15/guest.py" root.img 2>/dev/null | head -1
truncate -s 256M esp.img; mkfs.fat -F 32 -n LX15 esp.img >/dev/null
export MTOOLS_SKIP_CHECK=1
mmd -i esp.img ::EFI ::EFI/BOOT ::loader ::loader/entries
mcopy -i esp.img /usr/lib/systemd/boot/efi/systemd-bootx64.efi ::EFI/BOOT/BOOTX64.EFI
mcopy -i esp.img "$image/vmlinuz" ::vmlinuz
mcopy -i esp.img "$image/initrd.img" ::initrd.img
printf 'timeout 1\ndefault a.conf\n' >loader.conf; mcopy -i esp.img loader.conf ::loader/loader.conf
printf 'title LX15\nlinux /vmlinuz\ninitrd /initrd.img\noptions root=/dev/vda2 rw rootfstype=ext4 console=hvc0 console=tty0 systemd.unit=multi-user.target systemd.mask=sysemble-bootstrap.service systemd.mask=sysemble-vm-agent.service\n' >a.conf
mcopy -i esp.img a.conf ::loader/entries/a.conf
bytes=$(stat -c %s root.img); rm -f disk.img
truncate -s $((bytes + 300 * 1048576)) disk.img
printf 'label: gpt\nstart=2048, size=524288, type=U\nstart=526336, size=%s, type=L\n' $((bytes / 512)) | sfdisk -q disk.img
dd if=esp.img of=disk.img bs=1M seek=1 conv=notrunc,sparse status=none
dd if=root.img of=disk.img bs=1M seek=257 conv=notrunc,sparse status=none
rm -f root.img esp.img loader.conf a.conf
sfdisk -l disk.img | tail -3; du -sh disk.img
