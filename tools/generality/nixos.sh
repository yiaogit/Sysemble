#!/usr/bin/env bash
# A NixOS as its own installer makes it, on a raw disk. Called by fetch.sh, as
# root inside a workspace; follows "Installing from another Linux
# distribution" in the NixOS manual. The configuration is the one that
# nixos-generate-config writes, with a boot loader and an SSH server.
set -euo pipefail
out=$1
[ "$(id -u)" -eq 0 ] || { echo "nixos: run by fetch.sh, as root" >&2; exit 1; }
release=$(git ls-remote --heads https://github.com/NixOS/nixpkgs 'refs/heads/nixos-[0-9][0-9].[0-9][0-9]' | sed 's#.*/##' | sort -V | tail -1)
[ -n "$release" ] || { echo "nixos: no release was found" >&2; exit 1; }
command -v nix-env >/dev/null 2>&1 || { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq nix-bin nix-setup-systemd >/dev/null; }
export HOME=/root NIX_PATH="nixpkgs=https://nixos.org/channels/$release/nixexprs.tar.xz"
tools=$(nix-build --no-out-link '<nixpkgs>' -A nixos-install-tools)
export PATH="$tools/bin:$PATH"

work=$(mktemp -d "$(dirname "$out")/.nixos.XXXXXX")
loop=""
clean() {
  umount -R "$work/root" 2>/dev/null || true
  [ -z "$loop" ] || losetup -d "$loop" 2>/dev/null || true
  rm -rf "$work"
}
trap clean EXIT
truncate -s 8G "$work/disk"
printf 'label: gpt\nsize=512M, type=uefi, name=ESP\nname=nixos\n' | sfdisk --quiet "$work/disk"
loop=$(losetup --find --show --partscan "$work/disk")
udevadm settle 2>/dev/null || sleep 1
mkfs.fat -F 32 -n BOOT "${loop}p1" >/dev/null
mkfs.ext4 -q -L nixos "${loop}p2"
mkdir "$work/root"
mount "${loop}p2" "$work/root"
mkdir -p "$work/root/boot"
mount -o umask=0077 "${loop}p1" "$work/root/boot"
nixos-generate-config --root "$work/root"
cat >"$work/root/etc/nixos/more.nix" <<'N'
{ ... }: {
  boot.loader.systemd-boot.enable = true;
  boot.loader.efi.canTouchEfiVariables = false;
  boot.loader.grub.enable = false;
  services.openssh.enable = true;
}
N
sed -i 's#^\( *\)\./hardware-configuration.nix#\1./hardware-configuration.nix ./more.nix#' "$work/root/etc/nixos/configuration.nix"
grep -q 'more.nix' "$work/root/etc/nixos/configuration.nix" || sed -i 's#\[ \(.*\)hardware-configuration.nix#[ ./more.nix \1hardware-configuration.nix#' "$work/root/etc/nixos/configuration.nix"
nixos-install --root "$work/root" --no-root-passwd --no-channel-copy
umount -R "$work/root"
losetup -d "$loop" && loop=""
mv "$work/disk" "$out"
jq -n --arg version "$release" --arg disk "$(sha256sum "$out" | cut -c1-64)" --argjson bytes "$(stat -c %s "$out")" --arg arch "$(uname -m)" \
  '{system: "nixos", version: $version, arch: $arch, url: ("https://nixos.org/channels/" + $version), download_sha256: null, disk_sha256: $disk, disk_bytes: $bytes}' >"$out.json"
[ -z "${SUDO_UID:-}" ] || chown "$SUDO_UID:${SUDO_GID:-0}" "$out" "$out.json"
cat "$out.json"
