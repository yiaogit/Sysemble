#!/usr/bin/env bash
# Build the static Linux binary of sysemble-guest with Docker.
#
#   tools/build-guest.sh [--arch aarch64|x86_64]
#
# The default is aarch64, the guest of an Apple Silicon host. An x86_64 Linux
# host runs x86_64 guests and needs --arch x86_64. Nothing is emulated when the
# host has the same architecture; any other combination needs a container engine
# that can run the foreign platform.
#
# Output (the path the runtime expects, contract K8):
#   target/guest/<arch>/sysemble-guest
#   target/guest/<arch>/sysemble-guest.sha256
#
# The host toolchain lives next to the repository in ../.tools; the sandbox
# cannot add a cross-compilation target there, so the build happens inside an
# rust:1.100 container of the guest's architecture:
#   * the repository is mounted read-only at /src;
#   * the host cargo registry is mounted read-only and copied to a writable
#     CARGO_HOME inside the container so `--offline --locked` can resolve the
#     dependency crates without network access;
#   * the build target directory is /tmp/build inside the container;
#   * only the finished binary is copied back into target/guest/<arch>/.
#
# `docker` may also be podman's stand-in (podman-docker), without root.
#
# The script also verifies the artifact: `file` must report a statically linked
# ELF of the requested architecture, and the binary must run `--version` and a directory diff in
# clean debian:trixie-slim and alpine containers.
#
# The script is safe to re-run: it replaces the previous artifact, leaves no
# build directory in the repository and exits non-zero with a clear message on
# the first failure.

set -euo pipefail

say() { printf 'build-guest: %s\n' "$*"; }
die() { printf 'build-guest: error: %s\n' "$*" >&2; exit 2; }

arch="aarch64"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --arch) [[ $# -ge 2 ]] || die "--arch requires a value (aarch64 or x86_64)"; arch="$2"; shift 2 ;;
        -h | --help) printf 'Usage: tools/build-guest.sh [--arch aarch64|x86_64]\n'; exit 0 ;;
        *) die "unknown argument: $1 (usage: tools/build-guest.sh [--arch aarch64|x86_64])" ;;
    esac
done
case "$arch" in
    aarch64) platform="linux/arm64"; machine_pattern='ARM aarch64|AArch64' ;;
    x86_64) platform="linux/amd64"; machine_pattern='x86-64' ;;
    *) die "--arch must be aarch64 or x86_64, got '$arch'" ;;
esac
rust_target="$arch-unknown-linux-musl"

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out_dir="$repo_root/target/guest/$arch"
binary="$out_dir/sysemble-guest"
image="${SYSEMBLE_GUEST_RUST_IMAGE:-rust:1.100}"
tool_root="${SYSEMBLE_TOOLS:-$repo_root/../.tools}"
cargo_home="${CARGO_HOME:-$tool_root/cargo}"
registry="$cargo_home/registry"

command -v docker >/dev/null 2>&1 || die "Docker is required for the cross build but was not found in PATH"
docker info >/dev/null 2>&1 || die "cannot talk to the Docker daemon (is it running?)"

[[ -f "$repo_root/crates/sysemble-guest/Cargo.toml" ]] \
    || die "crates/sysemble-guest/Cargo.toml not found; run this from the repository"
[[ -d "$registry" ]] \
    || die "cargo registry not found at $registry (set CARGO_HOME or SYSEMBLE_TOOLS)"

# Build into a staging directory and only then rename the finished file into
# place: another process (the runtime, or a real-machine test) may be executing
# target/guest/<arch>/sysemble-guest right now, so that path must never be
# missing or half-written.
mkdir -p "$out_dir"
staging_dir="$(mktemp -d "$repo_root/target/guest/.build.XXXXXX")"
cleanup() { rm -rf "$staging_dir"; }
trap cleanup EXIT
staged="$staging_dir/sysemble-guest"

say "building for $platform in $image (source read-only, registry from $registry)"
docker run --rm --platform "$platform" \
    -v "$repo_root":/src:ro \
    -v "$registry":/registry:ro \
    -v "$staging_dir":/out \
    -e RUST_TARGET="$rust_target" \
    -w /tmp \
    "$image" bash -euc '
        export CARGO_HOME=/tmp/cargo-home
        export CARGO_NET_OFFLINE=true
        mkdir -p "$CARGO_HOME"
        cp -a /registry "$CARGO_HOME/registry"
        if ! rustup target list --installed | grep -qx "$RUST_TARGET"; then
            echo "build-guest: adding the $RUST_TARGET target" >&2
            rustup target add "$RUST_TARGET"
        fi
        cargo build \
            --manifest-path /src/Cargo.toml \
            --package sysemble-guest \
            --release --locked --offline \
            --target "$RUST_TARGET" \
            --target-dir /tmp/build
        install -m 0755 "/tmp/build/$RUST_TARGET/release/sysemble-guest" /out/sysemble-guest
    ' || die "the Docker build failed (see the compiler output above)"

[[ -x "$staged" ]] || die "the build finished but $staged is missing"

say "verifying the artifact"
file_output="$(file "$staged")"
printf '  file: %s\n' "$file_output"
printf '%s\n' "$file_output" | grep -q 'ELF 64-bit' || die "not an ELF file: $file_output"
printf '%s\n' "$file_output" | grep -Eq "$machine_pattern" || die "not an $arch binary: $file_output"
# On x86_64 the toolchain makes a position-independent static binary, which
# file(1) calls "static-pie linked"; it needs no dynamic loader either.
printf '%s\n' "$file_output" | grep -Eq 'statically linked|static-pie linked' || die "not statically linked: $file_output"

if command -v sha256sum >/dev/null 2>&1; then
    hash="$(sha256sum "$staged" | awk '{print $1}')"
else
    hash="$(shasum -a 256 "$staged" | awk '{print $1}')"
fi
say "sha256 $hash (staged copy)"

verify_in_container() {
    local container_image="$1"
    say "verifying in a clean $container_image container"
    docker run --rm --platform "$platform" \
        -v "$staging_dir":/out:ro \
        "$container_image" sh -euc '
            cp /out/sysemble-guest /tmp/sysemble-guest
            chmod 0755 /tmp/sysemble-guest
            version="$(/tmp/sysemble-guest --version)"
            case "$version" in
                "sysemble-guest "*) ;;
                *) echo "unexpected --version output: $version" >&2; exit 1 ;;
            esac
            echo "  version: $version"
            rm -rf /tmp/new-etc
            cp -a /etc /tmp/new-etc
            echo "added by the build check" > /tmp/new-etc/sysemble-build-check
            /tmp/sysemble-guest diff --old /etc --new /tmp/new-etc --json > /tmp/diff.json
            grep -q "\"path\": \"/sysemble-build-check\"" /tmp/diff.json
            echo "  diff: ok"
        ' || die "the artifact does not run correctly in $container_image"
}

verify_in_container "${SYSEMBLE_GUEST_TEST_IMAGE_GLIBC:-debian:trixie-slim}"
verify_in_container "${SYSEMBLE_GUEST_TEST_IMAGE_MUSL:-alpine:3.20}"

# Publish atomically: the old artifact stays usable until this rename.
mv -f "$staged" "$binary"
printf '%s  sysemble-guest\n' "$hash" > "$binary.sha256.tmp"
mv -f "$binary.sha256.tmp" "$binary.sha256"

size="$(wc -c < "$binary" | tr -d ' ')"
say "done: $binary (${size} bytes)"
say "sha256 file: $binary.sha256"
