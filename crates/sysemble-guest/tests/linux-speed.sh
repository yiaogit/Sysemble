#!/usr/bin/env bash
# Reproducible speed measurement for `sysemble-guest diff` (Docker Linux).
#
#   crates/sysemble-guest/tests/linux-speed.sh
#
# It builds a pair of directory trees on a Docker volume and compares them with
# the static aarch64 binary in a clean arm64 Debian container:
#
#   * base: the root filesystem exported from debian:trixie-slim (~105 MiB,
#     ~2,700 files), plus 27,000 empty files and one 800 MiB file, so the tree
#     is about 0.9 GiB and has 30,243 directory entries -- roughly the S9 base
#     image scale (the task's 1 GiB / 30k files);
#   * the two trees share the unchanged files through hardlinks (`cp -al`), so
#     ctime/mtime of unchanged files are identical and the default path does
#     not read their contents (exactly like a checkpoint disk clone);
#   * four small changes: one file content, one file mode, one deletion and one
#     addition.
#
# It runs the comparison four times in the same container and prints the
# in-program `stats.timings_ms` and the wall clock. This is a hot-cache
# directory-tree reference; see the report for the interpretation.
#
# Requires Docker and target/guest/aarch64/sysemble-guest (tools/build-guest.sh).

set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
binary="${SYSEMBLE_GUEST_BIN:-$repo_root/target/guest/aarch64/sysemble-guest}"
if [[ "$binary" != /* ]]; then
    binary="$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")"
fi
[[ -x "$binary" ]] || { echo "linux-speed: error: $binary is missing; run tools/build-guest.sh" >&2; exit 2; }
command -v docker >/dev/null 2>&1 || { echo "linux-speed: error: Docker is required" >&2; exit 2; }

volume="sysemble-guest-speed-$$"
cleanup() {
    docker rm -f sg-speed-base >/dev/null 2>&1 || true
    docker volume rm -f "$volume" >/dev/null 2>&1 || true
}
trap cleanup EXIT

echo "== preparing a ~0.9 GiB, 30k-entry tree on Docker volume $volume"
docker volume create "$volume" >/dev/null
docker run -d --name sg-speed-base --platform linux/arm64 debian:trixie-slim sleep 120 >/dev/null
# Bounded polling instead of a fixed sleep: wait until the container runs.
for _ in $(seq 1 200); do
    [[ "$(docker inspect -f '{{.State.Running}}' sg-speed-base 2>/dev/null || true)" == "true" ]] && break
    sleep 0.05
done
docker export sg-speed-base \
    | docker run --rm -i --platform linux/arm64 -v "$volume":/data debian:trixie-slim \
        sh -c 'mkdir -p /data/base && tar -C /data/base -xf -'
docker rm -f sg-speed-base >/dev/null

docker run --rm --platform linux/arm64 -v "$volume":/data debian:trixie-slim bash -euc '
    mkdir -p /data/base/var/lib/sysemble-bench
    cd /data/base/var/lib/sysemble-bench
    for i in $(seq 1 27000); do : > "f$i"; done
    dd if=/dev/zero of=large.bin bs=1M count=800 status=none
    cp -al /data/base /data/a
    cp -al /data/base /data/b
    # Four small changes; break the hardlink first where the content changes.
    rm /data/b/etc/debian_version
    cp /data/a/etc/debian_version /data/b/etc/debian_version
    printf "perf-extra\n" >> /data/b/etc/debian_version
    rm /data/b/etc/issue && cp /data/a/etc/issue /data/b/etc/issue && chmod 0600 /data/b/etc/issue
    rm -f /data/b/etc/motd
    printf "perf test\n" > /data/b/etc/sysemble-perf.conf
'

echo "== tree sizes"
docker run --rm --platform linux/arm64 -v "$volume":/data debian:trixie-slim sh -c '
    du -sh /data/a
    echo -n "entries: "; find /data/a | wc -l
    echo -n "regular files: "; find /data/a -type f | wc -l
'

echo "== runs (hot cache, same container)"
docker run --rm --platform linux/arm64 \
    -v "$volume":/data:ro \
    -v "$(dirname "$binary")":/tool:ro \
    debian:trixie-slim bash -euc '
    cp /tool/sysemble-guest /tmp/g && chmod 0755 /tmp/g
    for run in 1 2 3 4; do
        start=$(date +%s%N)
        /tmp/g diff --old /data/a --new /data/b --json > /tmp/out.json
        end=$(date +%s%N)
        total=$(grep -o "\"total\": [0-9.]*" /tmp/out.json | head -1 | cut -d" " -f2)
        entries=$(grep -o "\"old_entries\": [0-9]*" /tmp/out.json | head -1 | cut -d" " -f2)
        digests=$(grep -o "\"digests_computed\": [0-9]*" /tmp/out.json | head -1 | cut -d" " -f2)
        echo "run $run: total=${total} ms, wall=$(( (end-start)/1000000 )) ms, entries=$entries, digests=$digests"
    done
    echo "== text report (head)"
    /tmp/g diff --old /data/a --new /data/b | head -4
'

echo "== measured binary"
if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$binary" | awk '{print $1}'
else
    shasum -a 256 "$binary" | awk '{print $1}'
fi
