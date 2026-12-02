#!/usr/bin/env bash
# Run the workspace checks for this crate inside arm64 Linux, without changing
# the host toolchain (the host's ../.tools directory is not writable):
#
#   crates/sysemble-guest/tests/linux-cargo-test.sh
#
# It starts rust:1.100 in an arm64 container, mounts the repository read-only,
# copies the host cargo registry into a writable CARGO_HOME inside the container
# and runs:
#
#   cargo fmt --all -- --check
#   cargo fmt --all -- --check
#   cargo clippy --workspace --all-targets -- -D warnings
#   cargo test --workspace
#
# The build directory is /tmp/sysemble-guest-cargo-target on the host (outside
# the repository), so re-runs reuse compiled dependencies.
#
# The workspace contains crates owned by other sessions; if a workspace-wide
# command fails in a crate that is not sysemble-guest, the output shows which
# package caused it. For the crate-local checks use the -p filter above.

set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
tool_root="${SYSEMBLE_TOOLS:-$repo_root/../.tools}"
cargo_home="${CARGO_HOME:-$tool_root/cargo}"
registry="$cargo_home/registry"
image="${SYSEMBLE_GUEST_RUST_IMAGE:-rust:1.100}"
target_dir="${SYSEMBLE_GUEST_LINUX_TARGET_DIR:-/tmp/sysemble-guest-cargo-target}"

die() { printf 'linux-cargo-test: error: %s\n' "$*" >&2; exit 2; }

command -v docker >/dev/null 2>&1 || die "Docker is required"
docker info >/dev/null 2>&1 || die "cannot talk to the Docker daemon"
[[ -d "$registry" ]] || die "cargo registry not found at $registry"
mkdir -p "$target_dir"

echo "linux-cargo-test: running fmt/clippy/test in $image (arm64)"
docker run --rm --platform linux/arm64 \
    -v "$repo_root":/src:ro \
    -v "$registry":/registry:ro \
    -v "$target_dir":/target \
    -w /src \
    "$image" bash -euc '
        export CARGO_HOME=/tmp/cargo-home
        export CARGO_TARGET_DIR=/target
        export CARGO_NET_OFFLINE=true
        mkdir -p "$CARGO_HOME"
        cp -a /registry "$CARGO_HOME/registry"
        # The official rust image does not ship rustfmt/clippy by default.
        if ! rustup component list --installed | grep -qx rustfmt; then
            rustup component add rustfmt
        fi
        if ! rustup component list --installed | grep -qx clippy; then
            rustup component add clippy
        fi
        # The crate-local checks are strict: they must pass on every run.
        echo "== cargo fmt -p sysemble-guest -- --check"
        cargo fmt -p sysemble-guest -- --check
        echo "== cargo clippy -p sysemble-guest --all-targets -- -D warnings"
        cargo clippy -p sysemble-guest --all-targets --locked -- -D warnings
        echo "== cargo test -p sysemble-guest"
        cargo test -p sysemble-guest --locked

        # The workspace checks include crates owned by other sessions that may
        # be mid-edit; record their result without hiding it.
        workspace_status=0
        echo "== cargo fmt --all -- --check (workspace)"
        if ! cargo fmt --all -- --check; then
            echo "WORKSPACE-CHECK-FAILED: cargo fmt --all -- --check"
            workspace_status=1
        fi
        echo "== cargo clippy --workspace --all-targets -- -D warnings"
        if ! cargo clippy --workspace --all-targets --locked -- -D warnings; then
            echo "WORKSPACE-CHECK-FAILED: cargo clippy --workspace --all-targets"
            workspace_status=1
        fi
        echo "== cargo test --workspace"
        if ! cargo test --workspace --locked; then
            echo "WORKSPACE-CHECK-FAILED: cargo test --workspace"
            workspace_status=1
        fi
        echo "WORKSPACE-CHECK-STATUS=$workspace_status"
        exit "$workspace_status"
    '
echo "linux-cargo-test: all checks passed"
