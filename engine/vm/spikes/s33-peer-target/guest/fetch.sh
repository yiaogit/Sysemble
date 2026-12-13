#!/bin/sh
# S33: download a distribution's arm64 cloud image inside this temporary
# machine and convert it to a raw disk in the shared directory. Runs as root
# while the machine is up with init=/bin/bash and a network; the host itself
# downloads nothing.
#   fetch.sh <generic|genericcloud> <out-dir>
set -u
F=$1
OUT=$2
BASE=https://cloud.debian.org/images/cloud/trixie/latest
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
mkdir -p "$OUT"
cd "$OUT" || exit 3
case "$F" in generic | genericcloud) ;; *) echo "unknown flavor $F"; exit 2 ;; esac
date -u
T0=$(date +%s)
curl -fsSL --retry 3 -o SHA512SUMS "$BASE/SHA512SUMS"
echo "sums_rc=$?"
NAME=$(awk -v f="$F" '$2 ~ ("-" f "-arm64\\.qcow2$") { print $2; exit }' SHA512SUMS)
if [ -z "$NAME" ]; then
  echo "no $F arm64 qcow2 image is named in SHA512SUMS; it names:"
  awk '{ print $2 }' SHA512SUMS | head -60
  exit 4
fi
WANT=$(awk -v n="$NAME" '$2 == n { print $1; exit }' SHA512SUMS)
echo "name=$NAME"
curl -fsSL --retry 3 -o "$F.qcow2" "$BASE/$NAME"
echo "image_rc=$?"
T1=$(date +%s)
GOT=$(sha512sum "$F.qcow2" | awk '{ print $1 }')
if [ "$GOT" != "$WANT" ]; then
  echo "digest mismatch: got $GOT want $WANT"
  rm -f "$F.qcow2"
  exit 5
fi
QCOW_BYTES=$(stat -c %s "$F.qcow2")
qemu-img info "$F.qcow2" > "$F.info.txt" 2>&1
qemu-img convert -O raw "$F.qcow2" "$F.raw"
RC=$?
echo "convert_rc=$RC"
T2=$(date +%s)
rm -f "$F.qcow2"
[ "$RC" = 0 ] || exit 6
{
  echo "url=$BASE/$NAME"
  echo "sha512=$GOT"
  echo "qcow2_bytes=$QCOW_BYTES"
  echo "raw_bytes=$(stat -c %s "$F.raw")"
  echo "download_s=$((T1 - T0))"
  echo "convert_s=$((T2 - T1))"
  echo "fetched=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
} > "$F.fetch.txt"
cat "$F.fetch.txt"
