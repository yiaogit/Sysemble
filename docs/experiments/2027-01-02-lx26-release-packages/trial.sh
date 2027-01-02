#!/bin/bash
# trial.sh deb|ubuntu|arch PACKAGES: one of the packages in the directory PACKAGES, in a clean container on a
# computer with KVM: installed, used and taken off again (clean.sh). STATE is where the user's files of the trial
# go, on a filesystem that can share blocks. It starts a machine: nothing else should do so at the same time.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P); which=$1 packages=$(cd "$2" && pwd -P); state=${STATE:?where the files of the trial go}
case $which in
  deb) image=debian:trixie package=$(basename "$packages"/*.deb) ;;
  ubuntu) image=ubuntu:26.04 package=$(basename "$packages"/*.deb) ;;
  arch) image=archlinux package=$(basename "$packages"/*.pkg.tar.zst) ;;
esac
kit=$(mktemp -d); trap 'rm -rf "$kit"' EXIT
root=$(git -C "$here" rev-parse --show-toplevel)
mkdir -p "$state" "$kit/repo"; cp "$here/clean.sh" "$here/use.py" "$kit/"
git -C "$root" archive HEAD checks | tar -x -C "$kit/repo"
chmod -R a+rX "$kit"
docker run --rm --init --device /dev/kvm -v "$packages:/packages:ro" -v "$kit:/kit:ro" -v "$state:/state" \
  "$image" bash /kit/clean.sh "/packages/$package" /state
