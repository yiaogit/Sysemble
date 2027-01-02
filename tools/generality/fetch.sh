#!/usr/bin/env bash
# One system of the generality test (docs/plan/generality-test.md) as a raw
# disk: its newest stable official image, downloaded and converted.
#
#   bash tools/generality/fetch.sh <system> <disk.raw>
#   bash tools/generality/fetch.sh --list
#   bash tools/generality/fetch.sh --where <system>
#
# The last one says which version and which address it would take, and what the
# address answers, and downloads nothing: for the day on which it counts.
#
# A system by lot is called lot-<name>-<release>, as by-lot.sh prints it.
#
# Runs inside a workspace, as root or with sudo: it downloads, and for a
# system that only comes as an archive of files it makes a partition and
# unpacks into it. Beside the disk it writes <disk.raw>.json: where it came
# from, which version, the SHA-256 of the download and of the disk.
#
# Nothing here looks into a system. The second group is held back: whoever
# writes rules does not open those disks before the rules are fixed.
set -euo pipefail

WORK="debian ubuntu fedora alpine openwrt"
# Three more that rules may be mended by, for what they do in another way.
MORE="rocky raspios flatcar"
# Two that nobody had looked at when the rules were nearly done: the whole test
# is tried out on them, with the judging, before it is made in earnest.
TRIED="amazon gentoo"
# Two more for after that: whether what was mended by those holds on systems it
# was not mended by.
AFTER="yocto openeuler"
# Two more, each looked at for the first time when all was mended that those
# before it had shown.
LAST="photon ipfire"
# Four at once, for finding what is wrong before the next one is looked at.
PRACTICE="devuan dietpi kali raspios-desktop"
# The ones after these are drawn among systems that nobody had opened
# (by-lot.sh --disks), so that whoever mends does not choose them.
DRAW="anolis armbian centos cirros gardenlinux"
# And among what somebody sells or ships as a product (by-lot.sh --products):
# that is closer to what people build who build a system themselves.
PRODUCTS="webos apertis phytec nerves freedombox turris"
HELD="arch opensuse void haos nixos"
# In no result of the test: the last Ubuntu that ready-made rules are written
# for (ready-made.sh).
OTHER="talos ubuntu-noble"

die() { printf 'fetch: %s\n' "$*" >&2; exit 1; }
[ "${1:-}" = --list ] && { printf 'work: %s %s\ntried: %s\nafter: %s\nlast: %s\npractice: %s\ndraw: %s\nproducts: %s\nheld: %s\nother: %s\n' "$WORK" "$MORE" "$TRIED" "$AFTER" "$LAST" "$PRACTICE" "$DRAW" "$PRODUCTS" "$HELD" "$OTHER"; exit 0; }
[ $# -eq 2 ] || { sed -n 2,23p "$0" >&2; exit 2; }
where=""
if [ "$1" = --where ]; then
  where=yes system=$2 out=${TMPDIR:-/tmp}/where.raw
else
  system=$1 out=$2
  [ ! -e "$out" ] || die "$out is there already"
  if [ "$(id -u)" -ne 0 ]; then exec sudo -E bash "$0" "$system" "$out"; fi
fi

machine=$(uname -m)
case "$machine" in
  aarch64 | arm64) machine=aarch64 deb=arm64 ;;
  x86_64) deb=amd64 ;;
  *) die "no images for $machine" ;;
esac
dir=$(cd "$(dirname "$out")" && pwd)
work=$(mktemp -d "$dir/.fetch.XXXXXX")
mounted=""
loop=""
clean() {
  [ -z "$mounted" ] || umount "$mounted" 2>/dev/null || true
  [ -z "$loop" ] || losetup -d "$loop" 2>/dev/null || true
  rm -rf "$work"
}
trap clean EXIT

page() { curl -fsSL --retry 3 --retry-delay 2 -m 60 "$1"; }
# Some servers are far away and give each connection little: a large file comes
# in eight parts at once, and each goes on where it was cut off.
whole() { # url file
  local url=$1 file=$2 size part each begin end want have running="" all=()
  size=$(curl -fsSIL --retry 3 -m 60 "$url" | tr -d '\r' | awk '
    tolower($1) == "content-length:" {size = $2}
    tolower($1) == "accept-ranges:" {ranges = $2}
    END {if (ranges == "bytes") print size}') || true
  if [ "${size:-0}" -lt 100000000 ]; then
    curl -fSL --retry 3 --retry-delay 2 -sS -m 3000 -o "$file" "$url"
    return
  fi
  each=$((size / 8 + 1))
  for part in 0 1 2 3 4 5 6 7; do
    begin=$((part * each)) end=$(((part + 1) * each - 1))
    [ "$end" -lt "$size" ] || end=$((size - 1))
    want=$((end - begin + 1))
    all+=("$file.$part")
    (
      : >"$file.$part"
      for _ in 1 2 3 4 5 6; do
        have=$(stat -c %s "$file.$part")
        [ "$have" -lt "$want" ] || break
        curl -fsSL -m 1500 -r "$((begin + have))-$end" "$url" >>"$file.$part" || sleep 2
      done
      [ "$(stat -c %s "$file.$part")" -eq "$want" ]
    ) &
    running="$running $!"
  done
  for part in $running; do wait "$part" || die "a part of $url did not come"; done
  cat "${all[@]}" >"$file"
  rm "${all[@]}"
}
# The last of the names in a directory's page that match.
last() { page "$1" | grep -oE "$2" | sort -uV | tail -1; }
need() { command -v "$1" >/dev/null 2>&1 || { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$2" >/dev/null; }; }

url="" version="" expected="" long="" blake="" kernel=""
case "$system" in
  debian)
    base=https://cloud.debian.org/images/cloud/trixie/latest
    url=$base/debian-13-genericcloud-$deb.qcow2 version=13 ;;
  ubuntu)
    # The newest release with long support, as Ubuntu's own upgrade tool reads it.
    page https://changelogs.ubuntu.com/meta-release-lts >"$work/lts"
    name=$(awk '/^Dist:/{d=$2} END{print d}' "$work/lts")
    version=$(awk '/^Version:/{v=$2} END{print v}' "$work/lts")
    base=https://cloud-images.ubuntu.com/releases/$name/release
    url=$base/$(last "$base/" "ubuntu-[0-9.]+-server-cloudimg-$deb\.img") ;;
  ubuntu-noble)
    base=https://cloud-images.ubuntu.com/releases/noble/release version=24.04
    url=$base/$(last "$base/" "ubuntu-[0-9.]+-server-cloudimg-$deb\.img") ;;
  fedora)
    top=https://dl.fedoraproject.org/pub/fedora/linux/releases
    version=$(last "$top/" 'href="[0-9]+/' | tr -dc 0-9)
    base=$top/$version/Cloud/$machine/images
    url=$base/$(last "$base/" "Fedora-Cloud-Base-Generic-[A-Za-z0-9._-]*\.qcow2") ;;
  alpine)
    base=https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/cloud
    file=$(last "$base/" "alpine-[0-9.]+-$machine-tiny-r[0-9]+\.qcow2")
    version=$(printf '%s' "$file" | sed -E 's/^alpine-([0-9.]+)-.*/\1/')
    url=$base/$file ;;
  rocky)
    # A system for servers that changes little for ten years.
    version=10 url=https://dl.rockylinux.org/pub/rocky/10/images/$machine/Rocky-10-GenericCloud-Base.latest.$machine.qcow2 ;;
  raspios)
    # A small board: an old kind of partition table, and the kernel's line in
    # a file of its own.
    base=https://downloads.raspberrypi.com/raspios_lite_arm64/images
    version=$(last "$base/" 'raspios_lite_arm64-[0-9]{4}-[0-9]{2}-[0-9]{2}')
    url=$base/$version/$(last "$base/$version/" '[0-9]{4}-[0-9]{2}-[0-9]{2}-raspios-[a-z]+-arm64-lite\.img\.xz')
    version=${version#raspios_lite_arm64-} ;;
  flatcar)
    # Two partitions for /usr, of which one is started, and a root that is
    # made when it starts for the first time.
    base=https://stable.release.flatcar-linux.net/$deb-usr/current
    version=$(page "$base/version.txt" | sed -n 's/^FLATCAR_VERSION=//p')
    url=$base/$(last "$base/" 'flatcar_production_qemu_uefi_image\.img(\.bz2)?') ;;
  amazon)
    # One maker's own kernel and settings, over the packages of another.
    base=$(curl -fsSL --retry 3 -m 60 -o "$work/index" -w '%{url_effective}' https://cdn.amazonlinux.com/al2023/os-images/latest/)
    version=$(printf '%s' "$base" | grep -oE '[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+')
    base=${base%/}/kvm; [ "$machine" = x86_64 ] || base=$base-arm64
    read -r expected file < <(page "$base/SHA256SUMS" | grep -E 'kernel-6\.1-.*\.qcow2$' | tail -1)
    url=$base/$file ;;
  gentoo)
    # Built from source on the maker's machine: another kind of list of what is
    # installed, and other ways to start.
    base=https://distfiles.gentoo.org/releases/$deb/autobuilds
    file=$(last "$base/latest-di-$deb-cloudinit.txt" '^[0-9]{8}T[0-9]{6}Z/[A-Za-z0-9._-]+\.qcow2')
    version=${file%%/*} url=$base/$file ;;
  yocto)
    # What somebody gets who builds a system himself: the reference of the
    # project that most of them use, a file system and a kernel beside it.
    top=https://mirrors.kernel.org/yocto/yocto
    version=$(last "$top/" 'yocto-[0-9]+\.[0-9]+(\.[0-9]+)?/' | grep -oE '[0-9.]+[0-9]')
    case "$machine" in aarch64) board=qemuarm64 kernel=Image ;; *) board=qemux86-64 kernel=bzImage-qemux86-64.bin ;; esac
    base=$top/yocto-$version/machines/qemu/$board
    url=$base/core-image-full-cmdline-$board.rootfs.ext4.zst kernel=$base/$kernel
    expected=$(page "$url.sha256sum" | cut -c1-64) ;;
  openeuler)
    # Packages as Red Hat makes them, by other people, with their own kernel.
    top=https://repo.openeuler.org
    version=$(page "$top/" | grep -oE 'openEuler-[0-9.]+-LTS(-SP[0-9]+)?/' | sed -E 's|^openEuler-(.*)/$|\1|' | sort -uV | tail -1)
    url=$top/openEuler-$version/virtual_machine_img/$machine/openEuler-$version-$machine.qcow2.xz
    expected=$(page "$url.sha256sum" | cut -c1-64) ;;
  photon)
    # A small one that is there to carry containers, by yet other people. The
    # SHA-512 stands on its page for downloads, and in no file beside it.
    version=5.0 url=https://packages.vmware.com/photon/5.0/GA/ami/photon-ami-5.0-dde71ec57.$machine.tar.gz
    case "$machine" in
      aarch64) long=038d0932ac231f1c729e9fb3d900a0894b0c7f3cd132a9b22519784dd79a4c1148cb7117a398eb59cf82fcfcf22b7cecf4b77e8824acdc8c16ac7a6f28278e42 ;;
      x86_64) long=73f3e96922d6f6d7c279b99f1842893b89bdf9d2a3a13bea0c2fdb682b3290e54078d3f142b07c8b713a2302b8a76d6400dc32a3d0e5fd2da44b94043d9df152 ;;
    esac ;;
  ipfire)
    # Built from its sources by a few people, and not out of the packages of a
    # distribution: its scripts for the start and its list of what is installed
    # are its own.
    page https://www.ipfire.org/download >"$work/index"
    url=$(grep -oE "https://downloads\.ipfire\.org/releases/ipfire-2\.x/[0-9.]+-core[0-9]+/ipfire-[0-9.]+-core[0-9]+-$machine\.img\.xz" "$work/index" | sort -uV | tail -1)
    version=$(printf '%s' "$url" | grep -oE '[0-9.]+-core[0-9]+' | tail -1)
    blake=$(page "$url.b2" | grep -oE '^[0-9a-f]{128}') ;;
  devuan)
    # Debian's packages with the older way to start, for a small board.
    [ "$machine" = aarch64 ] || die "its makers have no whole disk of this release for $machine: breadth.sh looks at its files"
    base=https://arm-files.devuan.org/RaspberryPi%20Latest%20Builds
    page "$base/" | grep -oE 'href="[^"]+\.zip"' | cut -d'"' -f2 >"$work/index"
    file=$(grep -i excalibur "$work/index" | grep -iE 'rpi[-_]?4' | sort -uV | tail -1)
    version=${file%.zip} url=$base/${file##*/} ;;
  dietpi)
    # Debian's packages, with many scripts of its own around them.
    base=https://dietpi.com/downloads/images
    case "$machine" in
      aarch64) file=$(last "$base/" 'DietPi_RPi[0-9]*-ARMv8-Trixie\.img\.xz') ;;
      *)
        file=$(last "$base/" 'DietPi_VM-UEFI-x86_64-Trixie\.img\.xz')
        expected=$(page "$base/$file.sha256" | grep -oE '^[0-9a-f]{64}') ;;
    esac
    version=Trixie url=$base/$file ;;
  kali)
    # What Debian will be, with the tools of people who look for holes.
    page https://www.kali.org/get-kali/ >"$work/index"
    url=$(grep -oE "https://kali\.download/cloud-images/[a-z0-9.-]+/kali-linux-[0-9.]+[a-z]?-cloud-genericcloud-$deb\.tar\.xz" "$work/index" | sort -uV | tail -1)
    version=$(printf '%s' "$url" | grep -oE '[0-9]{4}\.[0-9]+[a-z]?' | tail -1) ;;
  raspios-desktop)
    # The same small board with everything that people have who sit in front of
    # it: a desktop.
    base=https://downloads.raspberrypi.com/raspios_arm64/images
    version=$(last "$base/" 'raspios_arm64-[0-9]{4}-[0-9]{2}-[0-9]{2}')
    url=$base/$version/$(last "$base/$version/" '[0-9]{4}-[0-9]{2}-[0-9]{2}-raspios-[a-z]+-arm64\.img\.xz')
    version=${version#raspios_arm64-} ;;
  anolis)
    # Packages as Red Hat makes them, by yet other people.
    base=https://mirrors.openanolis.cn/anolis/23/isos/GA/$machine
    file=$(last "$base/" "AnolisOS-[0-9.]+-$machine\.qcow2")
    version=$(printf '%s' "$file" | grep -oE '[0-9]+(\.[0-9]+)+')
    expected=$(page "$base/$file.sha256sum" | grep -oE '^[0-9a-f]{64}') url=$base/$file ;;
  armbian)
    # The packages of Debian, with scripts and settings of their own by people
    # who make small boards start.
    page "https://dl.armbian.com/uefi-$deb/Trixie_cloud_minimal-qcow2.sha" >"$work/sum"
    url=$(curl -fsSLI --retry 3 -m 60 -o /dev/null -w '%{url_effective}' "https://dl.armbian.com/uefi-$deb/Trixie_cloud_minimal-qcow2")
    version=${url##*/} expected=$(grep -oE '^[0-9a-f]{64}' "$work/sum") ;;
  centos)
    # What the next Red Hat is made from.
    base=https://cloud.centos.org/centos/10-stream/$machine/images
    file=$(last "$base/" "CentOS-Stream-GenericCloud-10-[0-9]{8}\.[0-9]+\.$machine\.qcow2")
    version=$(printf '%s' "$file" | grep -oE '[0-9]{8}\.[0-9]+')
    expected=$(page "$base/$file.SHA256SUM" | grep -oE '[0-9a-f]{64}') url=$base/$file ;;
  cirros)
    # The smallest one, for trying out clouds, with a start of its own.
    top=https://download.cirros-cloud.net
    version=$(last "$top/" 'href="[0-9]+\.[0-9]+\.[0-9]+/' | grep -oE '[0-9.]+')
    file=cirros-$version-$machine-disk.img url=$top/$version/$file
    expected=$(page "$top/$version/SHA256SUMS" | awk -v file="$file" '{sub(/^\*/, "", $2)} $2 == file {print $1}') ;;
  gardenlinux)
    # The packages of Debian, put together by a maker of software for its own
    # machines, who also tightened it.
    page https://api.github.com/repos/gardenlinux/gardenlinux/releases/latest >"$work/index"
    version=$(jq -r .tag_name "$work/index")
    read -r url expected < <(jq -r --arg name "^kvm-gardener_prod-$deb-[0-9.]+-[0-9a-f]+\\.tar\\.xz$" '.assets[]
      | select(.name | test($name)) | "\(.browser_download_url) \(.digest // "" | sub("^sha256:"; ""))"' "$work/index" | head -1) || true
    # Only for one cloud, where it is not there for a machine like this one.
    [ -n "$url" ] || read -r url expected < <(jq -r --arg name "^aws-gardener_prod-$deb-[0-9.]+-[0-9a-f]+\\.tar\\.xz$" '.assets[]
      | select(.name | test($name)) | "\(.browser_download_url) \(.digest // "" | sub("^sha256:"; ""))"' "$work/index" | head -1) || true ;;
  webos)
    # For devices with a screen: made by a company with Yocto, for a small board.
    page https://api.github.com/repos/webosose/build-webos/releases >"$work/index"
    [ "$machine" = aarch64 ] || die "no whole disk of webos for $machine"
    read -r version url expected < <(jq -r '[.[] | .tag_name as $tag | .assets[] | select(.name | test("raspberrypi4-64\\.tar\\.bz2$"))
      | "\($tag) \(.browser_download_url) \(.digest // "" | sub("^sha256:"; ""))"] | first' "$work/index") || true ;;
  apertis)
    # For cars and for machines in factories: the packages of Debian put
    # together in another way; the one that only does what it was made for.
    top=https://images.apertis.org/release
    release=$(last "$top/" 'v[0-9]{4}/') release=${release%/}
    version=$(last "$top/$release/" "$release\.[0-9]+/") version=${version%/}
    case "$machine" in aarch64) board=arm64-uboot ;; *) board=amd64-uefi ;; esac
    url=$top/$release/$version/$deb/fixedfunction/apertis_$release-fixedfunction-${board}_$version.img.gz
    expected=$(page "$url.sha256" | grep -oE '^[0-9a-f]{64}') ;;
  phytec)
    # What a maker of boards for industry puts on them: made with Yocto, over
    # the kernel of the maker of the chip.
    [ "$machine" = aarch64 ] || die "no whole disk of phytec for $machine"
    top=https://download.phytec.de/Software/Linux/BSP-Yocto-i.MX8MP
    version=$(last "$top/" 'BSP-Yocto-NXP-i\.MX8MP-PD[0-9]+\.[0-9]+\.[0-9]+')
    base=$top/$version/images/ampliphy-vendor/phyboard-pollux-imx8mp-3
    file=phytec-headless-image-phyboard-pollux-imx8mp-3.rootfs.wic.xz url=$base/$file
    version=${version##*-}
    expected=$(page "$base/sha256.txt" | awk -v file="$file" '{sub(/^[*.\/]+/, "", $2)} $2 == file {print $1}') ;;
  nerves)
    # Its first program is no init: it starts Erlang at once. Made with
    # Buildroot; the root cannot be written, and there are two of it.
    [ "$machine" = aarch64 ] || die "no whole disk of nerves for $machine"
    page https://api.github.com/repos/nerves-livebook/nerves_livebook/releases/latest >"$work/index"
    version=$(jq -r .tag_name "$work/index")
    read -r url expected < <(jq -r '.assets[] | select(.name == "nerves_livebook_rpi4.zip")
      | "\(.browser_download_url) \(.digest // "" | sub("^sha256:"; ""))"' "$work/index") || true ;;
  freedombox)
    # A server for the home: the packages of Debian, many services, and a page
    # to run them by.
    base=https://ftp.freedombox.org/pub/freedombox/hardware/$deb/stable
    file=$(last "$base/" "freedombox-[a-z]+_all-$deb\.img\.xz")
    version=$(printf '%s' "$file" | sed -E 's/^freedombox-([a-z]+)_.*/\1/') url=$base/$file ;;
  turris)
    # A maker of routers that changed OpenWrt for its own ones; only the files.
    [ "$machine" = aarch64 ] || die "no files of turris for $machine"
    base=https://repo.turris.cz/hbs/medkit
    file=$(last "$base/" 'mox-medkit-[0-9]{12}\.tar\.gz')
    version=$(printf '%s' "$file" | grep -oE '[0-9]{12}') url=$base/$file
    expected=$(page "$url.sha256" | grep -oE '^[0-9a-f]{64}') ;;
  openwrt)
    version=$(page https://downloads.openwrt.org/.versions.json | jq -r .stable_version)
    case "$machine" in
      aarch64) url=https://downloads.openwrt.org/releases/$version/targets/armsr/armv8/openwrt-$version-armsr-armv8-generic-squashfs-combined-efi.img.gz ;;
      x86_64) url=https://downloads.openwrt.org/releases/$version/targets/x86/64/openwrt-$version-x86-64-generic-squashfs-combined-efi.img.gz ;;
    esac ;;
  arch)
    case "$machine" in
      aarch64) url=http://os.archlinuxarm.org/os/ArchLinuxARM-aarch64-latest.tar.gz version=latest ;;
      x86_64) url=https://geo.mirror.pkgbuild.com/images/latest/Arch-Linux-x86_64-cloudimg.qcow2 version=latest ;;
    esac ;;
  opensuse)
    top=https://download.opensuse.org/distribution/leap
    version=$(last "$top/" 'href="\./?[0-9]+\.[0-9]+/|href="[0-9]+\.[0-9]+/' | grep -oE '[0-9]+\.[0-9]+' | sort -V | tail -1)
    base=$top/$version/appliances
    url=$base/Leap-$version-Minimal-VM.$machine-Cloud.qcow2 ;;
  void)
    base=https://repo-default.voidlinux.org/live/current
    file=$(last "$base/" "void-$machine-ROOTFS-[0-9]+\.tar\.xz")
    version=$(printf '%s' "$file" | grep -oE '[0-9]{8}')
    url=$base/$file ;;
  haos)
    case "$machine" in aarch64) board=generic-aarch64 ;; *) board=generic-x86-64 ;; esac
    version=$(page https://version.home-assistant.io/stable.json | jq -r --arg board "$board" '.hassos[$board] // .hassos.ova')
    url=https://github.com/home-assistant/operating-system/releases/download/$version/haos_$board-$version.img.xz ;;
  talos)
    version=$(page https://api.github.com/repos/siderolabs/talos/releases/latest | jq -r .tag_name)
    url=https://github.com/siderolabs/talos/releases/download/$version/metal-$deb.raw.zst ;;
  nixos)
    # NixOS is made by its own installer from its own packages: the images it
    # offers for download are for installing, not installed.
    exec bash "$(dirname "$0")/nixos.sh" "$out" ;;
  lot-*-*)
    # Files of a container's image, without a kernel: looked at, not started.
    name=${system#lot-} top=https://images.linuxcontainers.org
    version=${name#*-} name=${name%%-*}
    page "$top/streams/v1/images.json" >"$work/index"
    read -r path expected < <(jq -r --arg product "$name:$version:$deb:default" '.products[$product].versions | to_entries
      | max_by(.key) | .value.items[] | select(.ftype == "root.tar.xz") | "\(.path) \(.sha256)"' "$work/index") || true
    [ -z "${path:-}" ] || url=$top/$path ;;
  *) die "no system $system (--list)" ;;
esac
[ -n "$url" ] && [ "${url##*/}" != "" ] || die "no image was found for $system"
if [ -n "$where" ]; then
  answer=$(curl -fsSIL --retry 2 -m 60 "$url" | tr -d '\r' | awk 'tolower($1) == "content-length:" {size = $2} END {print size}') || die "$system $version: $url does not answer"
  printf '%s %s: %s bytes at %s (%s)\n' "$system" "$version" "${answer:-?}" "$url" "${expected:-${long:-${blake:-no sum beside it}}}"
  exit
fi

file=$work/${url##*/}
printf 'fetch: %s %s: %s\n' "$system" "$version" "$url"
whole "$url" "$file"
download=$(sha256sum "$file" | cut -c1-64)
[ -z "$expected" ] || [ "$download" = "$expected" ] || die "the download is not what the index says it is"
[ -z "$long" ] || [ "$(sha512sum "$file" | cut -c1-128)" = "$long" ] || die "the download is not what its page says it is"
[ -z "$blake" ] || [ "$(b2sum "$file" | cut -c1-128)" = "$blake" ] || die "the download is not what the file beside it says it is"

case "$file" in
  *.qcow2|*.img) qemu-img convert -O raw "$file" "$work/disk" ;;
  *.qcow2.xz) need xz xz-utils; xz -dc "$file" >"$work/packed" && qemu-img convert -O raw "$work/packed" "$work/disk" && rm "$work/packed" ;;
  # The images of routers have something after the packed part; gzip says so
  # with 2 and has unpacked all of it.
  *.img.gz) gzip -dc "$file" >"$work/disk" || [ $? -eq 2 ] ;;
  *.img.xz|*.wic.xz) need xz xz-utils; xz -dc "$file" | dd of="$work/disk" bs=1M iflag=fullblock conv=sparse status=none ;;
  *.zip)
    # The disk, and perhaps something to read.
    python3 -I - "$file" "$work/disk" <<'P'
import shutil, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    name = max(z.infolist(), key=lambda one: one.file_size).filename
    with z.open(name) as one, open(sys.argv[2], "wb") as out:
        shutil.copyfileobj(one, out, 1 << 20)
P
    ;;
  *.img.bz2) need bzip2 bzip2; bzip2 -dc "$file" >"$work/packed" && qemu-img convert -O raw "$work/packed" "$work/disk" && rm "$work/packed" ;;
  *.raw.zst|*.ext4.zst) need zstd zstd; zstd -q -d "$file" -o "$work/disk" ;;
  */photon-ami-*.tar.gz)
    # The disk itself, packed.
    tar --wildcards -xzOf "$file" '*.raw' | dd of="$work/disk" bs=1M iflag=fullblock conv=sparse status=none ;;
  */*-gardener_prod-*.tar.xz | */kali-linux-*-cloud-*.tar.xz)
    need xz xz-utils
    tar --wildcards -xJOf "$file" '*.raw' | dd of="$work/disk" bs=1M iflag=fullblock conv=sparse status=none ;;
  */webos-ose-*.tar.bz2)
    # A disk among other files, packed once more or not.
    need bzip2 bzip2
    inside=$(tar -tjf "$file" | grep -E '\.(wic|rpi-sdimg|img)(\.(bz2|gz|xz))?$' | head -1)
    case "$inside" in
      "") die "no disk is in ${file##*/}" ;;
      *.bz2) tar -xjOf "$file" "$inside" | bzip2 -dc ;;
      *.gz) tar -xjOf "$file" "$inside" | gzip -dc ;;
      *.xz) need xz xz-utils; tar -xjOf "$file" "$inside" | xz -dc ;;
      *) tar -xjOf "$file" "$inside" ;;
    esac | dd of="$work/disk" bs=1M iflag=fullblock conv=sparse status=none ;;
  *.tar.gz|*.tar.xz)
    # Only the files: a partition of their own, unpacked with owners, rights,
    # capabilities and ACLs, as its maker's instructions for a disk say.
    need xz xz-utils
    truncate -s 6G "$work/disk"
    printf 'label: gpt\nstart=2048, name=root\n' | sfdisk --quiet "$work/disk"
    loop=$(losetup --find --show --partscan "$work/disk")
    udevadm settle 2>/dev/null || sleep 1
    mkfs.ext4 -q -L root "${loop}p1"
    mounted=$work/root
    mkdir "$mounted"
    mount "${loop}p1" "$mounted"
    tar --numeric-owner --xattrs --xattrs-include='*' --acls -xpf "$file" -C "$mounted" 2>"$work/tar.log" || { tail -3 "$work/tar.log" >&2; die "the archive could not be unpacked"; }
    umount "$mounted" && mounted=""
    losetup -d "$loop" && loop="" ;;
  *) die "what is ${file##*/}?" ;;
esac
# A disk has whole sectors, and not every maker fills the last one.
truncate -s %512 "$work/disk"
# A kernel that its maker keeps outside: from-inside.sh starts the disk with it.
[ -z "$kernel" ] || curl -fSL --retry 3 -sS -m 600 -o "$out.kernel" "$kernel"
mv "$work/disk" "$out"
jq -n --arg system "$system" --arg version "$version" --arg url "$url" --arg download "$download" \
  --arg disk "$(sha256sum "$out" | cut -c1-64)" --argjson bytes "$(stat -c %s "$out")" --arg arch "$machine" \
  '{system: $system, version: $version, arch: $arch, url: $url, download_sha256: $download, disk_sha256: $disk, disk_bytes: $bytes}' >"$out.json"
[ -z "${SUDO_UID:-}" ] || chown "$SUDO_UID:${SUDO_GID:-0}" "$out" "$out.json"
cat "$out.json"
