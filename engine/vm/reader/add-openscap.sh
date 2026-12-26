#!/usr/bin/env bash
# Put OpenSCAP and the rules of the SCAP Security Guide into the root of the
# disk reader; called by in-container-build.sh --with-openscap.
#
#   add-openscap.sh --root <dir> --downloads <dir> --work <dir> --describe <file>
#
# The scanner is built here from its release: **without its engine for script
# checks**, so that no rule can start a program, and in a version that reads
# the package list of a system that is not running (1.3 crashes on it). The
# rules are the release's own files, unchanged. Both archives are pinned by
# their SHA-256 and kept in --downloads; one that is there is not fetched.
# <file> gets what the manifest says of them.
set -Eeuo pipefail

OSCAP_VERSION=1.4.6
OSCAP_URL=https://github.com/OpenSCAP/openscap/releases/download/$OSCAP_VERSION/openscap-$OSCAP_VERSION.tar.gz
OSCAP_SHA256=7c6064ea52bc0002a21ba8d49e33bb25f55c388a06ba60b3c5ba02783b8acf8e
GUIDE_VERSION=0.1.83
GUIDE_URL=https://github.com/ComplianceAsCode/content/releases/download/v$GUIDE_VERSION/scap-security-guide-$GUIDE_VERSION.zip
GUIDE_SHA256=9537dee6d6a8e64d4869a5d6b3acb2ed0a2748230ac671c9800bc9304621fd03
# The files that are taken, and the systems each is written for: the ID of an
# os-release, and its VERSION_ID or the part before the first dot. One without
# a profile (Ubuntu 26.04 in this release) is left out by itself.
GUIDE_FILES="
debian12:debian=12
debian13:debian=13
ubuntu2204:ubuntu=22.04
ubuntu2404:ubuntu=24.04
ubuntu2604:ubuntu=26.04
rhel9:rhel=9
rhel10:rhel=10
fedora:fedora
opensuse:opensuse-leap=15,opensuse-tumbleweed
opensuse16:opensuse-leap=16
openembedded:nodistro,poky,petalinux,harden
"

log() { printf 'reader-image: %s\n' "$*"; }
die() { printf 'reader-image: error: %s\n' "$*" >&2; exit 1; }
trap 'die "unexpected failure at line $LINENO: $BASH_COMMAND"' ERR

ROOT="" DOWNLOADS="" WORK="" DESCRIBE=""
while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || die "$1 needs a value"
  case "$1" in
    --root) ROOT=$2 ;;
    --downloads) DOWNLOADS=$2 ;;
    --work) WORK=$2 ;;
    --describe) DESCRIBE=$2 ;;
    *) die "unknown argument: $1" ;;
  esac
  shift 2
done
for directory in "$ROOT" "$DOWNLOADS" "$WORK"; do
  [ -d "$directory" ] || die "not a directory: $directory"
done
case "$(uname -m)" in
  aarch64 | arm64) TRIPLET=aarch64-linux-gnu LOADER=/lib/ld-linux-aarch64.so.1 ;;
  x86_64) TRIPLET=x86_64-linux-gnu LOADER=/lib64/ld-linux-x86-64.so.2 ;;
  *) die "arm64 and x86_64 only" ;;
esac

log "installing what OpenSCAP is built with"
export DEBIAN_FRONTEND=noninteractive
apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev \
  cmake ninja-build pkgconf libacl1-dev libblkid-dev libbz2-dev libcap-dev \
  libcurl4-gnutls-dev libdbus-1-dev libgcrypt20-dev libpcre2-dev librpm-dev \
  libselinux1-dev libssl-dev libxml2-dev libxmlsec1-dev libxslt1-dev \
  libyaml-dev rpm-common >/dev/null || die "apt-get install failed (network required)"

fetch() { # url sha256
  local file=$DOWNLOADS/${1##*/}
  if [ ! -f "$file" ]; then
    log "fetching ${1##*/}"
    curl -fsSL --retry 3 -o "$file.part" "$1" || die "$1 cannot be fetched"
    mv "$file.part" "$file"
  fi
  printf '%s  %s\n' "$2" "$file" | sha256sum --check --status \
    || die "$file is not the archive this build is made for (SHA-256 $2): remove it"
}
fetch "$OSCAP_URL" "$OSCAP_SHA256"
fetch "$GUIDE_URL" "$GUIDE_SHA256"

log "building OpenSCAP $OSCAP_VERSION"
mkdir -p "$WORK/openscap"
tar -xzf "$DOWNLOADS/${OSCAP_URL##*/}" -C "$WORK/openscap" --strip-components=1
no=""
for part in SCE TESTS PYTHON3 PERL DOCS OSCAP_UTIL_DOCKER OSCAP_UTIL_AS_RPM OSCAP_UTIL_SSH \
  OSCAP_UTIL_VM OSCAP_UTIL_PODMAN OSCAP_UTIL_IM OSCAP_UTIL_CHROOT OSCAP_UTIL_AUTOTAILOR; do
  no="$no -DENABLE_$part=OFF"
done
# The directory of this build must not get into the program: the same inputs
# give the same bytes.
# shellcheck disable=SC2086 # a list of words
if ! { cmake -G Ninja -S "$WORK/openscap" -B "$WORK/openscap-build" -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX=/usr -DCMAKE_SKIP_RPATH=ON -DCMAKE_C_FLAGS="-ffile-prefix-map=$WORK=." $no \
  && DESTDIR="$WORK/openscap-made" ninja -C "$WORK/openscap-build" install/strip; } >"$WORK/openscap.log" 2>&1; then
  tail -n 40 "$WORK/openscap.log" >&2
  die "OpenSCAP does not build"
fi
made="$WORK/openscap-made/usr"

LIBDIR="$ROOT/usr/lib/$TRIPLET"
mkdir -p "$ROOT/usr/bin" "$LIBDIR" "$ROOT/usr/share/openscap"
install -m 0755 "$made/bin/oscap" "$ROOT/usr/bin/oscap"
cp -a "$made/share/openscap/cpe" "$ROOT/usr/share/openscap/"
# Without its settings librpm reads no database of packages, and every rule
# that asks for one is left without an answer.
mkdir -p "$ROOT/usr/lib/rpm"
cp -a /usr/lib/rpm/rpmrc /usr/lib/rpm/macros "$ROOT/usr/lib/rpm/"
# The libraries it names, and those they name, under the names they are asked
# for by.
needed_of() { readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(.*\)\].*/\1/p'; }
library() { # name
  local directory
  for directory in "$made/lib/$TRIPLET" "$made/lib" "/usr/lib/$TRIPLET" "/lib/$TRIPLET"; do
    if [ -e "$directory/$1" ]; then printf '%s\n' "$directory/$1"; return; fi
  done
  die "the library $1 is not there"
}
queue=$(needed_of "$ROOT/usr/bin/oscap")
while [ -n "${queue//[[:space:]]/}" ]; do
  next=""
  for name in $queue; do
    [ -e "$LIBDIR/$name" ] && continue
    from=$(library "$name")
    install -m 0755 "$from" "$LIBDIR/$name"
    next="$next $(needed_of "$from")"
  done
  queue=$next
done
[ -e "$LIBDIR/${LOADER##*/}" ] || install -m 0755 "$(library "${LOADER##*/}")" "$LIBDIR/"
mkdir -p "$ROOT${LOADER%/*}"
ln -s "/usr/lib/$TRIPLET/${LOADER##*/}" "$ROOT$LOADER"
# The loader looks for libraries in the directory of the architecture only
# when it was built to, as Debian's is; ask it.
said=$(chroot "$ROOT" /usr/bin/oscap --version) || die "oscap does not run on what was put with it"
case "$said" in
  *"(oscap) $OSCAP_VERSION"*"No plugins"*) log "oscap $OSCAP_VERSION, $(find "$LIBDIR" -type f | wc -l) libraries" ;;
  *) die "oscap is not as it should be: $said" ;;
esac

log "the rules of the SCAP Security Guide $GUIDE_VERSION"
content="$ROOT/usr/share/sysemble-reader/content"
mkdir -p "$content"
python3 - "$DOWNLOADS/${GUIDE_URL##*/}" "$GUIDE_VERSION" "$content" "$GUIDE_FILES" "$OSCAP_VERSION" "$DESCRIBE" <<'PY'
import hashlib, json, os, sys, zipfile
import xml.etree.ElementTree as tree
archive, version, content, files, oscap, describe = sys.argv[1:7]
XCCDF = "{http://checklists.nist.gov/xccdf/1.2}"
PREFIX = "xccdf_org.ssgproject.content_profile_"
taken = []
with zipfile.ZipFile(archive) as packed:
    top = "scap-security-guide-%s/" % version
    for line in files.split():
        product, systems = line.split(":")
        name = "ssg-%s-ds.xml" % product
        data = packed.read(top + name)
        profiles = {}
        for profile in tree.fromstring(data).iter(XCCDF + "Profile"):
            title = " ".join((profile.findtext(XCCDF + "title") or "").split())
            profiles[profile.get("id").removeprefix(PREFIX)] = title
        if not profiles:
            print("reader-image: %s has no profile: it is left out" % name)
            continue
        with open(os.path.join(content, name), "wb") as file:
            file.write(data)
        taken.append({
            "name": name,
            "sha256": hashlib.sha256(data).hexdigest(),
            "for": [dict(zip(("id", "version_id"), system.split("=") + [None]))
                    for system in systems.split(",")],
            "profiles": profiles,
        })
    with open(os.path.join(content, "LICENSE"), "wb") as file:
        file.write(packed.read(top + "LICENSE"))
index = {"name": "scap-security-guide", "version": version, "files": taken}
with open(os.path.join(content, "index.json"), "w", encoding="utf-8") as file:
    json.dump(index, file, indent=1)
with open(describe, "w", encoding="utf-8") as file:
    json.dump({"openscap": oscap, "content": index}, file)
PY
install -m 0644 "$WORK/openscap/COPYING" "$ROOT/usr/share/openscap/COPYING"
log "$(find "$content" -name '*.xml' | wc -l) files of rules"
