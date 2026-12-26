#!/usr/bin/env bash
# The images of the two machines that the runtime starts for work of its own:
# the checker, for verdicts that are sealed off, and the reader, for the look
# at a system's disk. engine/vm/checker and engine/vm/reader make them, and an
# app finds them in its Resources, each in a directory with its version.
#
#   own-images.sh --put <Resources> <arm64|amd64>      copy them there
#   own-images.sh --verify <Resources> <arm64|amd64>   check those that are there
#
# An app without them starts and works until somebody asks for one of these two
# things, so no package is made without them. The reader goes in without
# OpenSCAP: that is one to be made for oneself.
#
# Exit codes: 0 success, 1 an image is missing or another one, 2 usage error.
set -euo pipefail

VM=$(cd "$(dirname "$0")/.." && pwd -P)
die() { printf 'own-images: error: %s\n' "$*" >&2; exit 1; }
case "${1:-} ${3:-}" in
  "--put arm64" | "--put amd64" | "--verify arm64" | "--verify amd64") ;;
  *) sed -n '7,8s/^# *//p' "$0" >&2; exit 2 ;;
esac
[ $# -eq 3 ] && [ -d "$2" ] || die "no directory $2"

# For which processor, and what else it names that no package has.
is_for_a_package() { # manifest processor
  python3 - "$1" "$2" <<'PY'
import json
import sys
with open(sys.argv[1], encoding="utf-8") as file:
    manifest = json.load(file)
if manifest.get("arch") != sys.argv[2]:
    sys.exit("own-images: error: %s is for %s, not for %s" % (sys.argv[1], manifest.get("arch"), sys.argv[2]))
if "openscap" in manifest:
    sys.exit("own-images: error: %s has OpenSCAP in it, and packages are made without" % sys.argv[1])
PY
}

for kind in checker reader; do
  version=$(tr -d '[:space:]' <"$VM/$kind/version")
  there=$2/images/sysemble-$kind-$version
  if [ "$1" = --put ]; then
    from=$VM/$kind/build
    bash "$VM/$kind/build-$kind.sh" --verify "$from" >&2 ||
      die "there is no whole image of the $kind in $from: make it with bash engine/vm/$kind/build-$kind.sh"
    mkdir -p "$there"
    cp "$from/sysemble-$kind.json" "$from/$kind.img" "$there/"
  fi
  bash "$VM/$kind/build-$kind.sh" --verify "$there" >&2 || die "$there is not the image of the $kind that this version uses"
  is_for_a_package "$there/sysemble-$kind.json" "$3" || exit 1
done
