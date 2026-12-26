#!/bin/sh
# Build the disk of a very small Linux system, as somebody does who makes one
# from nothing: BusyBox, a few settings, a web page. No package manager was
# there, so nothing on the disk says where it came from; system.yaml does.
#
#   sh checks/examples/new-system/build.sh [careful|careless] [<disk>]
#
# `careful` (the default) makes out/fieldbox.raw. `careless` makes
# out/fieldbox-careless.raw with eight mistakes in it, each of the kind that
# is easily made and that nobody sees when the system starts and works.
#
# Runs inside a workspace, where the repository is /work. Needs mke2fs, sfdisk
# and a static busybox; it takes Debian's `busybox-static` when there is none
# (that needs the network once).
set -eu

out=out
[ ! -d /work ] || out=/work/out
kind=${1:-careful}
case "$kind" in
  careful) disk=${2:-$out/fieldbox.raw} ;;
  careless) disk=${2:-$out/fieldbox-careless.raw} ;;
  *) echo "usage: $0 [careful|careless] [<disk>]" >&2; exit 2 ;;
esac
# The files of the system belong to root, so the disk is made by root.
if [ "$(id -u)" -ne 0 ]; then exec sudo sh "$0" "$kind" "$disk"; fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root="$work/root"
mkdir -p "$root"

static() { [ -x "$1" ] && ldd "$1" 2>&1 | grep -q -e 'not a dynamic' -e 'statically linked'; }
busybox=""
for one in /bin/busybox /usr/bin/busybox; do
  if static "$one"; then busybox=$one; break; fi
done
if [ -z "$busybox" ]; then
  # A new workspace has no lists of packages yet.
  apt-cache policy busybox-static | grep -q 'Candidate: [^(]' || apt-get update >/dev/null
  (cd "$work" && apt-get -o APT::Sandbox::User=root download busybox-static >/dev/null)
  dpkg-deb -x "$work"/busybox-static_*.deb "$work/deb"
  busybox=$(find "$work/deb" -path '*bin/busybox' -type f)
fi

# ---- The system.
mkdir -p "$root/bin" "$root/sbin" "$root/etc" "$root/srv/www" "$root/root" \
  "$root/dev" "$root/proc" "$root/sys" "$root/run" "$root/tmp" "$root/var/log"
chmod 755 "$root" && chmod 700 "$root/root" && chmod 1777 "$root/tmp"
install -m 755 "$busybox" "$root/bin/busybox"
for name in sh cat ls mount umount ip httpd ps kill hostname; do
  ln -s busybox "$root/bin/$name"
done
for name in init getty reboot poweroff; do
  ln -s ../bin/busybox "$root/sbin/$name"
done
cat >"$root/etc/os-release" <<'F'
NAME="Fieldbox"
ID=fieldbox
VERSION_ID=0.3
PRETTY_NAME="Fieldbox 0.3"
F
echo fieldbox >"$root/etc/hostname"
printf 'root:x:0:0:root:/root:/bin/sh\nwww:x:990:990:web server:/srv/www:/bin/false\n' >"$root/etc/passwd"
printf 'root:x:0:\nwww:x:990:\n' >"$root/etc/group"
printf 'root:!:20000:0:99999:7:::\nwww:!:20000:0:99999:7:::\n' >"$root/etc/shadow"
chmod 600 "$root/etc/shadow"
cat >"$root/etc/rc" <<'F'
#!/bin/sh
mount -t proc proc /proc
mount -t sysfs sysfs /sys
hostname -F /etc/hostname
ip link set lo up
F
chmod 755 "$root/etc/rc"
printf '::sysinit:/etc/rc\n::respawn:/bin/httpd -f -p 8080 -u www -h /srv/www\n' >"$root/etc/inittab"
echo '<h1>Fieldbox</h1>' >"$root/srv/www/index.html"

# ---- The mistakes.
if [ "$kind" = careless ]; then
  # A second account with the rights of root, left from a test.
  echo 'svc:x:0:0:service:/root:/bin/sh' >>"$root/etc/passwd"
  echo 'svc:!:20000:0:99999:7:::' >>"$root/etc/shadow"
  # No password for root, to get in quickly.
  sed -i 's/^root:!:/root::/' "$root/etc/shadow"
  # The password file can be read by everyone.
  chmod 644 "$root/etc/shadow"
  # A shell that makes anybody root, where nobody looks.
  mkdir -p "$root/usr/lib/fonts"
  install -m 4755 "$busybox" "$root/usr/lib/fonts/.cache"
  # A way in over the network without a password.
  echo '::respawn:/bin/telnetd -F -l /bin/sh' >>"$root/etc/inittab"
  ln -s busybox "$root/bin/telnetd"
  # What starts at boot can be changed by everyone.
  chmod 777 "$root/etc/inittab"
  # A program whose library was forgotten: it fails when it is needed.
  mkdir -p "$root/usr/bin"
  install -m 755 "$(command -v sfdisk)" "$root/usr/bin/sfdisk"
  # The same private key on every copy of the system.
  mkdir -p "$root/etc/keys"
  printf -- '-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIExampleExampleExampleExampleExampleExampleEx\n-----END PRIVATE KEY-----\n' >"$root/etc/keys/device.pem"
  chmod 600 "$root/etc/keys/device.pem"
fi

# ---- The disk: one partition with an ext4 file system. The same input gives
# the same files; only the file system's own times and numbers differ.
mkdir -p "$(dirname "$disk")"
truncate -s 62M "$work/fs"
mke2fs -q -t ext4 -L fieldbox -d "$root" "$work/fs"
truncate -s 64M "$work/disk"
printf 'label: gpt\nstart=2048, size=126976, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name=root\n' |
  sfdisk --quiet "$work/disk"
dd if="$work/fs" of="$work/disk" bs=1M seek=1 conv=notrunc status=none
cp "$work/disk" "$disk"
[ -z "${SUDO_UID:-}" ] || chown "$SUDO_UID:${SUDO_GID:-0}" "$disk" 2>/dev/null || true
echo "$disk: $kind, $(find "$root" -type f | wc -l) files"
