#!/bin/sh
# Build what the M3 key-value checks boot, from the sources next to this
# script: a key pair, the two configuration disks, and a copy of the cloud
# image. Run in the directory that holds the check and target definitions
# (the repository root, or one step's source directory during a bisection):
#
#   sh tools/e2e/fixtures/m3/build.sh <path of the cloud image>
#
# Everything goes under out/, at the paths the target definitions name.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cloud=${1:?give the path of the cloud image}
mkdir -p out/keys
[ -f out/keys/id_ed25519 ] || ssh-keygen -q -t ed25519 -N '' -C kv -f out/keys/id_ed25519
sh "$here/make-seed.sh" server 10.80.0.2/24 52:54:00:80:00:02 out/keys/id_ed25519.pub "$here/kv" out/server-seed.img
sh "$here/make-seed.sh" client 10.80.0.3/24 52:54:00:80:00:03 out/keys/id_ed25519.pub "$here/kv" out/client-seed.img 10.80.0.2
# A plain copy: the inputs of a verdict must have a single name each (M2 L8).
[ -f out/cloud.qcow2 ] || cp "$cloud" out/cloud.qcow2
