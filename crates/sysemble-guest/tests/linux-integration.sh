#!/usr/bin/env bash
# Linux integration tests with real distribution root filesystems
# (acceptance rows 3, 4, 5, 6 and 7) plus the privileged loop-device and
# freeze tests (rows 11, 12) in one run.
#
#   crates/sysemble-guest/tests/linux-integration.sh
#
# Requirements on the host:
#   * Docker (arm64 images are used);
#   * Python 3 (to assert on the JSON output);
#   * target/guest/aarch64/sysemble-guest, built with tools/build-guest.sh
#     (or SYSEMBLE_GUEST_BIN pointing at a static aarch64 Linux binary).
#
# The script creates short-lived Docker volumes and containers only; the
# repository is not modified. It needs network access for apt-get/apk inside
# the containers and for pulling the images if they are not cached.
#
# What it does:
#   1. builds "before" and "after" root filesystems by running real
#      debian:trixie-slim and alpine:3.20 containers (and a busybox container
#      for the "no package manager" case) and exporting their filesystems into
#      a Docker volume;
#   2. runs `sysemble-guest diff --json` inside a clean container against the
#      exported trees and asserts on the JSON;
#   3. hands over to tests/linux-privileged.sh for loop-mounted ext4 images,
#      unreplayed journals and freeze/thaw.
#
# Exit code 0 only if every check passed.

set -uo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
binary="${SYSEMBLE_GUEST_BIN:-$repo_root/target/guest/aarch64/sysemble-guest}"
if [[ "$binary" != /* ]]; then
    binary="$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")"
fi
bin_dir="$(dirname "$binary")"

PASS=0
FAIL=0
pass() { printf 'PASS  %s\n' "$*"; PASS=$((PASS + 1)); }
fail() { printf 'FAIL  %s\n' "$*"; FAIL=$((FAIL + 1)); }
note() { printf 'note  %s\n' "$*"; }
die() { printf 'linux-integration: error: %s\n' "$*" >&2; exit 2; }

[[ -x "$binary" ]] || die "$binary is missing; run tools/build-guest.sh first"
command -v docker >/dev/null 2>&1 || die "Docker is required"
command -v python3 >/dev/null 2>&1 || die "python3 is required (JSON assertions)"
docker info >/dev/null 2>&1 || die "cannot talk to the Docker daemon"
file "$binary" | grep -q 'statically linked' \
    || note "warning: $binary does not look statically linked; clean-container checks may fail"

VOLUME="sysemble-guest-itest-$$"
CONTAINERS=()
TMPDIR_CHECK="$(mktemp -d "${TMPDIR:-/tmp}/sysemble-guest-itest.XXXXXX")"
RUN_IMAGE="debian:trixie-slim"
TAR_IMAGE="debian:trixie-slim"

cleanup() {
    for container in "${CONTAINERS[@]:-}"; do
        [[ -n "$container" ]] && docker rm -f "$container" >/dev/null 2>&1
    done
    docker volume rm -f "$VOLUME" >/dev/null 2>&1
    rm -rf "$TMPDIR_CHECK"
}
trap cleanup EXIT

docker volume create "$VOLUME" >/dev/null || die "cannot create a Docker volume"

start_container() {
    local name=$1 image=$2
    shift 2
    docker run -d --name "$name" --platform linux/arm64 "$image" "$@" >/dev/null || return 1
    CONTAINERS+=("$name")
}

# Wait (bounded) for a container to exit; prints its exit code.
wait_for_container() {
    local name=$1 deadline=${2:-900}
    local end=$((SECONDS + deadline))
    while ((SECONDS < end)); do
        local state
        state="$(docker inspect -f '{{.State.Status}}' "$name" 2>/dev/null || true)"
        if [[ "$state" == "exited" ]]; then
            docker inspect -f '{{.State.ExitCode}}' "$name"
            return 0
        fi
        if [[ -z "$state" ]]; then
            return 1
        fi
        sleep 0.2
    done
    return 1
}

check_container() {
    local name=$1 label=$2
    if ! wait_for_container "$name" 900; then
        fail "$label: $name did not finish"
        return 1
    fi
    local code
    code="$(docker inspect -f '{{.State.ExitCode}}' "$name")"
    if [[ "$code" != "0" ]]; then
        fail "$label: $name exited $code: $(docker logs "$name" 2>&1 | tail -5)"
        return 1
    fi
}

# Export a stopped container's root filesystem into the volume at /data/<name>.
export_rootfs() {
    local name=$1 container=$2
    docker export "$container" \
        | docker run --rm -i --platform linux/arm64 -v "$VOLUME":/data "$TAR_IMAGE" \
            sh -c "rm -rf /data/$name && mkdir -p /data/$name && tar -C /data/$name -xf -" \
        || return 1
}

# Run the binary in a clean container against two exported trees.
diff_exported() {
    local old=$1 new=$2 output=$3
    docker run --rm --platform linux/arm64 \
        -e OLD="/data/$old" -e NEW="/data/$new" \
        -v "$VOLUME":/data:ro \
        -v "$bin_dir":/tool:ro \
        "$RUN_IMAGE" \
        sh -c 'cp /tool/sysemble-guest /tmp/g && chmod 0755 /tmp/g && exec /tmp/g diff --old "$OLD" --new "$NEW" --json' \
        >"$output" 2>"$TMPDIR_CHECK/diff.err"
}

run_assertions() {
    local label=$1 mode=$2 json=$3
    if python3 - "$mode" "$json" <<'PY'
import json
import sys

mode, path = sys.argv[1], sys.argv[2]
with open(path) as handle:
    data = json.load(handle)

failed = []

def check(condition, message):
    if condition:
        print("PASS  " + message)
    else:
        print("FAIL  " + message)
        failed.append(message)

def names(section, key, field="name"):
    return [item[field] for item in data[section][key]]

def paths(key):
    return [entry["path"] for entry in data["files"][key]]

def all_paths():
    return paths("added") + paths("removed") + paths("modified")

def find(section, key, field, value):
    for item in data[section][key]:
        if item[field] == value:
            return item
    return None

def skipped_text():
    return "\n".join(data["skipped"])

if mode == "debian":
    check(data["packages"]["manager"] == "dpkg", "debian: packages.manager is dpkg")
    check("bzip2" in names("packages", "installed"), "debian: bzip2 is reported as installed")
    check("tree" in names("packages", "removed"), "debian: tree is reported as removed")
    dummy = find("packages", "changed", "name", "sysemble-dummy")
    check(dummy is not None and dummy["from"] == "1.0" and dummy["to"] == "2.0",
          "debian: sysemble-dummy is reported as upgraded 1.0 -> 2.0")
    check("/etc/sysemble-test.conf" in paths("added"),
          "debian: /etc/sysemble-test.conf is an added file")
    mode_change = find("files", "modified", "path", "/etc/debian_version")
    check(mode_change is not None and "mode" in mode_change["reasons"],
          "debian: /etc/debian_version is modified (mode)")
    covered = ["/usr/bin/bzip2", "/usr/bin/tree", "/usr/share/doc/bzip2"]
    check(not any(path.startswith(tuple(covered)) for path in all_paths()),
          "debian: files owned by the installed/removed packages are not in files")
    check(data["services"]["manager"] == "systemd", "debian: services.manager is systemd")
    enabled = data["services"]["enabled"]
    check(any(item["unit"] == "apt-daily.timer" for item in enabled),
          "debian: the enabled apt-daily.timer service is reported")
    check("s9user" in names("accounts", "users_added"),
          "debian: s9user is reported as an added user")
    check("secret" not in json.dumps(data), "debian: no password hashes leaked")
    check(data["stats"]["files_folded"] >= 3, "debian: file changes were folded into packages")

elif mode == "alpine":
    check(data["packages"]["manager"] == "apk", "alpine: packages.manager is apk")
    check("bzip2" in names("packages", "installed"), "alpine: bzip2 is reported as installed")
    check("nano" in names("packages", "removed"), "alpine: nano is reported as removed")
    tree = find("packages", "changed", "name", "tree")
    check(tree is not None and tree["from"] == "2.1.1-r0" and tree["to"] == "2.3.2-r0",
          "alpine: tree is reported as upgraded 2.1.1-r0 -> 2.3.2-r0")
    check("/etc/sysemble-alpine.conf" in paths("added"),
          "alpine: /etc/sysemble-alpine.conf is an added file")
    mode_change = find("files", "modified", "path", "/etc/alpine-release")
    check(mode_change is not None and "mode" in mode_change["reasons"],
          "alpine: /etc/alpine-release is modified (mode)")
    check(not any(path.startswith(("/usr/bin/bzip2", "/usr/bin/nano", "/usr/bin/tree"))
                  for path in all_paths()),
          "alpine: files owned by changed packages are not in files")
    check(data["services"]["manager"] == "openrc", "alpine: services.manager is openrc")
    enabled = data["services"]["enabled"]
    check(any(item["scope"] == "default" and item["unit"] == "s9dummy" for item in enabled),
          "alpine: the enabled OpenRC service is reported")
    check("s9user" in names("accounts", "users_added"),
          "alpine: s9user is reported as an added user")

elif mode == "busybox":
    check(data["packages"]["manager"] is None, "busybox: packages.manager is null")
    check("no package database recognised" in skipped_text(),
          "busybox: skipped explains the missing package database")
    check("/etc/sysemble-busybox.conf" in paths("added"),
          "busybox: the added file is still reported")
    check("/etc/motd" in paths("modified"),
          "busybox: the modified file is still reported")
    check(data["services"]["manager"] is None, "busybox: services.manager is null")
    check("services: no systemd" in skipped_text(),
          "busybox: skipped explains the missing service manager")
else:
    raise SystemExit("unknown mode " + mode)

if failed:
    print("FAIL  %s: %d assertion(s) failed" % (mode, len(failed)), file=sys.stderr)
    raise SystemExit(1)
PY
    then
        pass "$label"
    else
        fail "$label (see the assertion output above and $TMPDIR_CHECK/diff.err)"
    fi
}

rootfs_group() {
    local label=$1 mode=$2 old_container=$3 new_container=$4
    echo "== $label"
    if ! export_rootfs "$mode-old" "$old_container"; then
        fail "$label: exporting the old root filesystem"
        return
    fi
    if ! export_rootfs "$mode-new" "$new_container"; then
        fail "$label: exporting the new root filesystem"
        return
    fi
    if ! diff_exported "$mode-old" "$mode-new" "$TMPDIR_CHECK/$mode.json"; then
        fail "$label: sysemble-guest diff failed"
        cat "$TMPDIR_CHECK/diff.err" >&2
        return
    fi
    run_assertions "$label" "$mode" "$TMPDIR_CHECK/$mode.json"
}

# ---------------------------------------------------------------------------
# Debian: install one package (bzip2), remove one (tree), upgrade one
# (sysemble-dummy 1.0 -> 2.0), enable a service, add a user, change a file.
# ---------------------------------------------------------------------------
echo "== preparing debian:trixie-slim trees (needs network for apt)"
start_container sg-debian-old debian:trixie-slim sh -c '
    set -e
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends tree
    mkdir -p /tmp/pkg/DEBIAN /tmp/pkg/usr/share/sysemble-dummy
    printf "Package: sysemble-dummy\nVersion: 1.0\nArchitecture: all\nMaintainer: test <test@example.com>\nDescription: test package\n" > /tmp/pkg/DEBIAN/control
    printf "1\n" > /tmp/pkg/usr/share/sysemble-dummy/version
    dpkg-deb --build /tmp/pkg /tmp/sysemble-dummy_1.0_all.deb >/dev/null
    dpkg -i /tmp/sysemble-dummy_1.0_all.deb >/dev/null
    rm -rf /tmp/pkg /tmp/sysemble-dummy_1.0_all.deb
' || fail "starting the debian old container"
start_container sg-debian-new debian:trixie-slim sh -c '
    set -e
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends tree bzip2
    DEBIAN_FRONTEND=noninteractive apt-get remove -y -qq --purge tree
    mkdir -p /tmp/pkg/DEBIAN /tmp/pkg/usr/share/sysemble-dummy
    printf "Package: sysemble-dummy\nVersion: 1.0\nArchitecture: all\nMaintainer: test <test@example.com>\nDescription: test package\n" > /tmp/pkg/DEBIAN/control
    printf "1\n" > /tmp/pkg/usr/share/sysemble-dummy/version
    dpkg-deb --build /tmp/pkg /tmp/sysemble-dummy_1.0_all.deb >/dev/null
    dpkg -i /tmp/sysemble-dummy_1.0_all.deb >/dev/null
    printf "Package: sysemble-dummy\nVersion: 2.0\nArchitecture: all\nMaintainer: test <test@example.com>\nDescription: test package\n" > /tmp/pkg/DEBIAN/control
    printf "2\n" > /tmp/pkg/usr/share/sysemble-dummy/version
    dpkg-deb --build /tmp/pkg /tmp/sysemble-dummy_2.0_all.deb >/dev/null
    dpkg -i /tmp/sysemble-dummy_2.0_all.deb >/dev/null
    mkdir -p /etc/systemd/system/multi-user.target.wants
    ln -sf /usr/lib/systemd/system/apt-daily.timer /etc/systemd/system/multi-user.target.wants/apt-daily.timer
    useradd -M -u 1500 -s /bin/sh s9user
    printf "s9 test config\n" > /etc/sysemble-test.conf
    # Docker bind-mounts /etc/hostname, so its mode is not part of the exported
    # root filesystem; use a normal file for the mode change instead.
    chmod 0600 /etc/debian_version
    rm -rf /tmp/pkg /tmp/sysemble-dummy_1.0_all.deb /tmp/sysemble-dummy_2.0_all.deb
' || fail "starting the debian new container"

check_container sg-debian-old "row 3/6/7: debian setup"
check_container sg-debian-new "row 3/6/7: debian setup"
rootfs_group "row 3/6/7: debian:trixie-slim (dpkg + systemd + accounts)" debian sg-debian-old sg-debian-new

# ---------------------------------------------------------------------------
# Alpine: install bzip2, remove nano, upgrade tree from 3.20 to edge, enable an
# OpenRC service, add a user.
# ---------------------------------------------------------------------------
echo "== preparing alpine:3.20 trees (needs network for apk)"
start_container sg-alpine-old alpine:3.20 sh -c '
    set -e
    apk update >/dev/null
    apk add --no-cache tree nano >/dev/null
    mkdir -p /etc/init.d /etc/runlevels/boot /etc/runlevels/default
    printf "#!/sbin/openrc-run\n" > /etc/init.d/s9dummy
    chmod 0755 /etc/init.d/s9dummy
' || fail "starting the alpine old container"
start_container sg-alpine-new alpine:3.20 sh -c '
    set -e
    apk update >/dev/null
    apk add --no-cache tree nano bzip2 >/dev/null
    apk del nano >/dev/null
    wget -q -O /tmp/tree-edge.apk https://dl-cdn.alpinelinux.org/alpine/edge/main/aarch64/tree-2.3.2-r0.apk
    apk add --no-cache /tmp/tree-edge.apk >/dev/null
    mkdir -p /etc/runlevels/default /etc/init.d
    printf "#!/sbin/openrc-run\n" > /etc/init.d/s9dummy
    chmod 0755 /etc/init.d/s9dummy
    ln -sf /etc/init.d/s9dummy /etc/runlevels/default/s9dummy
    adduser -D -u 1500 -s /bin/sh s9user
    printf "s9 alpine\n" > /etc/sysemble-alpine.conf
    chmod 0600 /etc/alpine-release
    rm -f /tmp/tree-edge.apk
' || fail "starting the alpine new container"
check_container sg-alpine-old "row 4/6/7: alpine setup"
check_container sg-alpine-new "row 4/6/7: alpine setup"
rootfs_group "row 4/6/7: alpine:3.20 (apk + OpenRC + accounts)" alpine sg-alpine-old sg-alpine-new

# ---------------------------------------------------------------------------
# Busybox: no package manager and no service manager (row 5).
# ---------------------------------------------------------------------------
echo "== preparing busybox trees"
start_container sg-busybox-old busybox sh -c '
    printf "old motd\n" > /etc/motd
' || fail "starting the busybox old container"
start_container sg-busybox-new busybox sh -c '
    printf "new motd\n" > /etc/motd
    printf "added\n" > /etc/sysemble-busybox.conf
' || fail "starting the busybox new container"
check_container sg-busybox-old "row 5: busybox setup"
check_container sg-busybox-new "row 5: busybox setup"
rootfs_group "row 5: busybox (no package/service manager)" busybox sg-busybox-old sg-busybox-new

# ---------------------------------------------------------------------------
# Privileged part: loop-mounted ext4 images and freeze (rows 11 and 12).
# ---------------------------------------------------------------------------
if [[ "${SYSEMBLE_GUEST_SKIP_PRIVILEGED:-0}" == "1" ]]; then
    note "skipping the privileged tests (SYSEMBLE_GUEST_SKIP_PRIVILEGED=1)"
else
    echo "== handing over to the privileged tests"
    if "$repo_root/crates/sysemble-guest/tests/linux-privileged.sh"; then
        pass "rows 11/12: privileged loop-device and freeze tests"
    else
        fail "rows 11/12: privileged loop-device and freeze tests"
    fi
fi

echo "== result"
printf 'rootfs/privileged groups: PASS %d, FAIL %d\n' "$PASS" "$FAIL"
if [[ $FAIL -ne 0 ]]; then
    exit 1
fi
