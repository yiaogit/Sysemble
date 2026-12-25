#!/bin/sh
# Make the installer disc of the checks of design 0031, inside a workspace:
# Debian's own small disc for the workspace's processor, with the answers in it
# (preseed.cfg) and a menu that waits for nobody. The host downloads nothing.
#
# make-disc.sh <this directory> <output directory>
set -eu
here=$1
out=$2
arch=$(dpkg --print-architecture)
case "$arch" in
  arm64) installer=install.a64 ;;
  amd64) installer=install.amd ;;
  *) echo "no installer disc is made for $arch" >&2; exit 2 ;;
esac
base=https://cdimage.debian.org/debian-cd/current/$arch/iso-cd
work=$(mktemp -d /var/tmp/disc.XXXXXX)
trap 'rm -rf "$work"' EXIT
command -v xorriso >/dev/null 2>&1 && command -v cpio >/dev/null 2>&1 || {
  sudo -n apt-get update -q >/dev/null
  sudo -n apt-get install -q -y --no-install-recommends xorriso cpio >/dev/null
}
curl -fsSL --retry 3 -o "$work/SHA512SUMS" "$base/SHA512SUMS"
name=$(awk -v wanted="^debian-[0-9.]+-$arch-netinst[.]iso\$" '$2 ~ wanted { print $2; exit }' "$work/SHA512SUMS")
want=$(awk -v name="$name" '$2 == name { print $1 }' "$work/SHA512SUMS")
[ -n "$want" ] || { echo "no disc is listed at $base" >&2; exit 4; }
curl -fsSL --retry 3 -o "$work/disc.iso" "$base/$name"
got=$(sha512sum "$work/disc.iso" | awk '{ print $1 }')
[ "$got" = "$want" ] || { echo "the disc has another digest than listed" >&2; exit 5; }

xorriso -osirrox on -indev "$work/disc.iso" \
  -extract "/$installer/initrd.gz" "$work/initrd.gz" \
  -extract /boot/grub/grub.cfg "$work/grub.old" >/dev/null 2>&1
chmod u+w "$work/initrd.gz"
gzip -d "$work/initrd.gz"
cp "$here/preseed.cfg" "$here/installed.sh" "$work/"
(cd "$work" && printf 'preseed.cfg\ninstalled.sh\n' | cpio -o -A -H newc -F initrd --quiet)
gzip -9n "$work/initrd"
cat >"$work/grub.cfg" <<MENU
set default=0
set timeout=1
menuentry 'Install without a question' {
  linux /$installer/vmlinuz auto=true priority=critical --- console=tty0 console=hvc0
  initrd /$installer/initrd.gz
}
MENU
xorriso -indev "$work/disc.iso" -outdev "$work/out.iso" -boot_image any replay \
  -map "$work/initrd.gz" "/$installer/initrd.gz" \
  -map "$work/grub.cfg" /boot/grub/grub.cfg >"$work/xorriso.log" 2>&1 \
  || { tail -20 "$work/xorriso.log" >&2; exit 6; }
cp "$work/out.iso" "$out/disc.iso.partial"
mv "$out/disc.iso.partial" "$out/disc.iso"
echo "disc from $name sha512=$got"
