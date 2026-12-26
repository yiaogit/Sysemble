#!/usr/bin/env bash
# Make a distribution's package from the tree of package-linux.sh (design
# 0037 §6.4). A package adds the license and what it needs from the
# distribution, and nothing else.
#
#   deb    Debian 13 and later, Ubuntu 26.04 and later; made with dpkg-deb
#   arch   Arch Linux and those that take its packages; made with makepkg
#
# The programs run where the C library is not older than the one they were
# built with, so those of a `deb` are to be built on the older system.
#
# Exit codes: 0 success, 1 failure, 2 usage error.
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd -P)
REPO_ROOT=$(cd "$SCRIPT_DIR/../../.." && pwd -P)
NAME=sysemble
WHAT="Machines for building and testing Linux systems"
HOMEPAGE=https://github.com/yiaogit/Sysemble
# For the distributions' own numbering of the same version.
RELEASE=1

usage() {
  cat <<TEXT
Usage: bash engine/vm/bundle/pack-linux.sh deb|arch TREE OUT

Make a package from a tree of package-linux.sh. OUT is a directory; the name
of the package is printed.

Exit codes: 0 success, 1 failure, 2 usage error.
TEXT
}
die() { printf 'pack-linux: error: %s\n' "$*" >&2; exit 1; }

case "${1:-}" in -h | --help) usage; exit 0 ;; esac
[ $# -eq 3 ] || { usage >&2; exit 2; }
KIND=$1
case "$KIND" in deb | arch) ;; *) usage >&2; exit 2 ;; esac
TREE=$(cd "$2" 2>/dev/null && pwd -P) || die "no directory $2"
mkdir -p "$3"
OUT=$(cd "$3" && pwd -P)

bash "$SCRIPT_DIR/package-linux.sh" --verify "$TREE"
[ -d "$TREE/usr/lib/sysemble/Resources/engine-vm" ] || printf 'pack-linux: no payload: whoever installs this has to bring an image\n' >&2
VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$REPO_ROOT/Cargo.toml")
[ -n "$VERSION" ] || die "no version in Cargo.toml"
# Files bear the time of the commit, so the same tree gives the same package.
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$REPO_ROOT" log -1 --format=%ct 2>/dev/null || date +%s)}
export SOURCE_DATE_EPOCH

# Always the same place: makepkg writes into the package where it was made (and
# what is installed there, so a package for others is made on a clean system).
WORK=/tmp/sysemble-pack
mkdir -m 700 "$WORK" 2>/dev/null || die "$WORK is there: another one is being made, or was cut off"
trap 'rm -rf "$WORK"' EXIT
umask 022

pack_deb() {
  local root=$WORK/root libc made
  mkdir -m 755 "$root"
  cp -a --reflink=auto "$TREE/usr" "$root/usr"
  install -D -m 644 "$REPO_ROOT/LICENSE" "$root/usr/share/doc/$NAME/copyright"
  # The oldest C library that has everything the programs ask for.
  libc=$(for program in "$root"/usr/lib/sysemble/bin/* "$root"/usr/lib/sysemble/Helpers/*; do objdump -T "$program"; done |
    sed -n 's/.*(\{0,1\}GLIBC_\([0-9][0-9.]*\)).*/\1/p' | sort -V | tail -n 1)
  [ -n "$libc" ] || die "cannot tell which C library the programs need"
  mkdir "$root/DEBIAN"
  cat > "$root/DEBIAN/control" <<TEXT
Package: $NAME
Version: $VERSION-$RELEASE
Architecture: amd64
Section: devel
Priority: optional
Maintainer: Sysemble <$HOMEPAGE/issues>
Homepage: $HOMEPAGE
Installed-Size: $(du -sk --apparent-size "$root/usr" | cut -f1)
Depends: libc6 (>= $libc), libgcc-s1, libdbus-1-3, libglib2.0-0t64, libgtk-3-0t64, libwebkit2gtk-4.1-0, openssh-client, qemu-system-x86, qemu-utils, virtiofsd (>= 1.13), passt, ovmf
Recommends: polkitd
Description: $WHAT
 Sysemble starts virtual machines for people and for coding agents to build
 Linux systems in and to test them, keeps their states, and shows what was
 done. It comes with a desktop app and a command line.
TEXT
  (cd "$root" && find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum) > "$root/DEBIAN/md5sums"
  chmod 644 "$root/DEBIAN/"*
  made=${NAME}_${VERSION}-${RELEASE}_amd64.deb
  dpkg-deb --root-owner-group -Zxz --build "$root" "$WORK/$made" >&2
  mv "$WORK/$made" "$OUT/$made"
  printf '%s\n' "$OUT/$made"
}

pack_arch() {
  local made
  cat > "$WORK/PKGBUILD" <<TEXT
pkgname=$NAME
pkgver=$VERSION
pkgrel=$RELEASE
pkgdesc='$WHAT'
arch=(x86_64)
url=$HOMEPAGE
license=(MIT)
depends=(glibc gcc-libs dbus glib2 gtk3 webkit2gtk-4.1 openssh qemu-system-x86 qemu-img 'virtiofsd>=1.13' passt edk2-ovmf)
optdepends=('polkit: confirm the decisions that need you with your password')
options=(!strip !debug)
package() {
  cp -a --reflink=auto '$TREE/usr' "\$pkgdir/usr"
  install -D -m 644 '$REPO_ROOT/LICENSE' "\$pkgdir/usr/share/licenses/$NAME/LICENSE"
}
TEXT
  # Nothing is fetched and nothing is compiled: what the package depends on
  # need not be here.
  (cd "$WORK" && env -u MAKEFLAGS PKGDEST="$WORK/made" PACKAGER=Sysemble PKGEXT=.pkg.tar.zst makepkg --nodeps --force) >&2
  made=$NAME-$VERSION-$RELEASE-x86_64.pkg.tar.zst
  mv "$WORK/made/$made" "$OUT/$made"
  printf '%s\n' "$OUT/$made"
}

"pack_$KIND"
