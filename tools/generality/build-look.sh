#!/usr/bin/env bash
# The example `look` of sysemble-audit as a static program for a workspace,
# for the checks of same-answers.sh there.
#
#   bash tools/generality/build-look.sh <directory> [aarch64|x86_64]
#
# As tools/build-guest.sh does it: in a container, from the crates that are
# already on this computer, without the network but for Rust's own target.
set -euo pipefail
[ $# -ge 1 ] || { sed -n 2,8p "$0" >&2; exit 2; }
arch=${2:-aarch64}
case "$arch" in
  aarch64) platform=linux/arm64 ;;
  x86_64) platform=linux/amd64 ;;
  *) echo "build-look: aarch64 or x86_64, not $arch" >&2; exit 2 ;;
esac
repo=$(cd "$(dirname "$0")/../.." && pwd -P)
mkdir -p "$1"
out=$(cd "$1" && pwd -P)
registry=${CARGO_HOME:-${SYSEMBLE_TOOLS:-$repo/../.tools}/cargo}/registry
[ -d "$registry" ] || { echo "build-look: no cargo registry at $registry (set CARGO_HOME)" >&2; exit 2; }
docker run --rm --platform "$platform" -v "$repo":/src:ro -v "$registry":/registry:ro -v "$out":/out \
  -e TARGET="$arch-unknown-linux-musl" "${SYSEMBLE_GUEST_RUST_IMAGE:-rust:1.100}" bash -euc '
    export CARGO_HOME=/tmp/cargo-home CARGO_NET_OFFLINE=true
    mkdir -p "$CARGO_HOME"
    cp -a /registry "$CARGO_HOME/registry"
    rustup target list --installed | grep -qx "$TARGET" || rustup target add "$TARGET"
    cargo build --manifest-path /src/Cargo.toml --package sysemble-audit --example look --release --locked --offline \
      --target "$TARGET" --target-dir /tmp/build
    install -m 755 "/tmp/build/$TARGET/release/examples/look" /out/look'
echo "build-look: $out/look"
