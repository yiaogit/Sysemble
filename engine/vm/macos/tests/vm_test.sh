#!/usr/bin/env bash
# Static/local checks for the Sysemble macOS VM helper (P1-e3b).
#
#   bash engine/vm/macos/tests/vm_test.sh [--boot] [--plan <plan.json>]
#
# Default mode NEVER starts a VM: it checks the built+ad-hoc-signed binary,
# probe's JSON contract, CLI exit codes, path validation (with synthetic
# image/repo trees), and the entitlement. This is what CI runs, because
# GitHub's macOS runners cannot nest Virtualization.framework.
#
# --boot is an opt-in end-to-end smoke test for a developer Mac that already
# has engine/vm/image/build (E3a). It is skipped when the image is absent.
set -u
set -o pipefail

DIR=$(cd "$(dirname "$0")/.." && pwd)
REPO=$(cd "$DIR/../../.." && pwd)
BIN="$DIR/.build/release/sysemble-vm"

BOOT=0
PLAN_ARG=""
usage() {
  cat <<'EOF'
Usage: bash engine/vm/macos/tests/vm_test.sh [--boot] [--plan <plan.json>]

Default: static checks only (safe on CI runners, never boots a VM).
  --boot         opt-in E2E smoke test; skipped unless engine/vm/image/build
                 contains disk.img/vmlinuz/initrd.img and E3a's guest script.
  --plan FILE    plan.json for --boot (otherwise $SYsEMBLE_VM_PLAN or a plan
                 generated with `cargo run -p sysemble-cli -- plan`).
  --help         show this help.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --boot)
      BOOT=1
      shift
      ;;
    --plan)
      if [ "$#" -lt 2 ]; then
        echo "error: --plan requires a value" >&2
        exit 2
      fi
      PLAN_ARG=$2
      shift 2
      ;;
    --help | -h)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

PASS=0
FAIL=0
SKIP=0

pass() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s\n' "$1"
}

skip() {
  SKIP=$((SKIP + 1))
  printf 'SKIP: %s\n' "$1"
}

TMP=$(mktemp -d "${TMPDIR:-/tmp}/sysemble-vm-test.XXXXXX") || {
  echo "error: cannot create a temporary directory" >&2
  exit 1
}
trap 'rm -rf "$TMP"' EXIT
# Keep probe's throw-away 1 MiB files inside the test's scratch directory.
export TMPDIR="$TMP/tmp"
mkdir -p "$TMPDIR"

if [ ! -x "$BIN" ]; then
  echo "FAIL: helper not built: $BIN" >&2
  echo "      run: bash engine/vm/macos/build.sh" >&2
  exit 1
fi
if ! command -v jq >/dev/null 2>&1; then
  echo "FAIL: jq is required to validate probe's JSON contract" >&2
  exit 1
fi

# expect_rc <description> <expected> <command...>
expect_rc() {
  local description=$1 expected=$2
  shift 2
  local actual
  "$@" >"$TMP/stdout" 2>"$TMP/stderr"
  actual=$?
  if [ "$actual" -eq "$expected" ]; then
    pass "$description (exit $actual)"
  else
    fail "$description: expected exit $expected, got $actual; stderr: $(head -n 2 "$TMP/stderr" | tr '\n' ' ')"
  fi
}

# MARK: - Build/signature

if codesign --verify "$BIN" >/dev/null 2>"$TMP/codesign.err"; then
  pass "codesign --verify accepts the ad-hoc signature"
else
  fail "codesign --verify failed: $(cat "$TMP/codesign.err")"
fi

ENTITLEMENTS=$(codesign -d --entitlements - "$BIN" 2>&1 || true)
case "$ENTITLEMENTS" in
  *com.apple.security.virtualization*)
    pass "codesign reports com.apple.security.virtualization"
    ;;
  *)
    fail "signature lacks com.apple.security.virtualization (run engine/vm/macos/build.sh)"
    ;;
esac

# MARK: - probe

if "$BIN" probe --json >"$TMP/probe.json" 2>"$TMP/probe.err"; then
  if jq -e '
      def type_ok:
        type == "object"
        and (.supported | (type == "boolean") or . == "unknown")
        and (.entitled | type == "boolean")
        and (.arch | type == "string" and length > 0)
        and (.macos | type == "string" and test("^[0-9]+\\.[0-9]+"))
        and (.cpus | type == "number" and . >= 1 and . == floor)
        and (.rosetta | type == "string"
             and test("^(installed|notInstalled|notSupported|unknown)$"))
        and (if .rosetta == "unknown" then
               (.rosetta_reason | type == "string" and length > 0)
             else true end)
        and (.reason | type == "string" and length > 0);
      type_ok
    ' "$TMP/probe.json" >/dev/null 2>&1; then
    pass "probe --json has the documented fields and types"
  else
    fail "probe --json does not match the documented schema: $(cat "$TMP/probe.json")"
  fi

  EXPECTED_ARCH=$(uname -m)
  if jq -e --arg arch "$EXPECTED_ARCH" '.arch == $arch' "$TMP/probe.json" >/dev/null 2>&1; then
    pass "probe reports the host architecture ($EXPECTED_ARCH)"
  else
    fail "probe arch does not match uname -m ($EXPECTED_ARCH)"
  fi

  EXPECTED_MACOS=$(sw_vers -productVersion)
  if jq -e --arg version "$EXPECTED_MACOS" '.macos == $version' "$TMP/probe.json" >/dev/null 2>&1; then
    pass "probe reports the host macOS version ($EXPECTED_MACOS)"
  else
    fail "probe macos does not match sw_vers ($EXPECTED_MACOS)"
  fi

  if jq -e '
      if .supported == true then .entitled == true else true end
    ' "$TMP/probe.json" >/dev/null 2>&1; then
    pass "probe is self-consistent (a supported host accepts the signature)"
  else
    fail "probe says supported=true but entitled=false on a capable host"
  fi

  ROSETTA_STATUS=$(jq -r '.rosetta' "$TMP/probe.json")
  case "$ROSETTA_STATUS" in
    installed | notInstalled | notSupported | unknown)
      pass "probe reports the Rosetta for Linux availability ($ROSETTA_STATUS)"
      ;;
    *)
      fail "probe rosetta has an undocumented value: '$ROSETTA_STATUS'"
      ;;
  esac

  for forced in installed notInstalled notSupported unknown; do
    if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY="$forced" \
      "$BIN" probe --json >"$TMP/rosetta-$forced.json" 2>"$TMP/rosetta-$forced.err"; then
      if jq -e --arg status "$forced" '.rosetta == $status' \
        "$TMP/rosetta-$forced.json" >/dev/null 2>&1; then
        pass "probe maps a forced Rosetta availability to $forced"
      else
        fail "probe did not map a forced Rosetta availability to $forced"
      fi
    else
      fail "probe failed with SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=$forced"
    fi
  done

  if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=bogus \
    "$BIN" probe --json >"$TMP/rosetta-bogus.json" 2>"$TMP/rosetta-bogus.err"; then
    if jq -e '
        .rosetta == "unknown"
        and (.rosetta_reason | type == "string" and length > 0)
      ' "$TMP/rosetta-bogus.json" >/dev/null 2>&1; then
      pass "probe maps an invalid Rosetta override to unknown with a reason"
    else
      fail "probe did not report unknown/reason for an invalid Rosetta override"
    fi
  else
    fail "probe failed with an invalid Rosetta override"
  fi

  SUPPORTED=$(jq -r '.supported' "$TMP/probe.json")
  ENTITLED=$(jq -r '.entitled' "$TMP/probe.json")
  if [ "$SUPPORTED" = "true" ]; then
    pass "probe: supported=true entitled=$ENTITLED (host can run a VM)"
  else
    skip "probe: supported=$SUPPORTED (expected on CI/nested-VM runners; VM boot is unavailable)"
  fi
else
  fail "probe --json failed: $(cat "$TMP/probe.err")"
fi

# MARK: - probe build_mode (P1-e5a; no VM starts)

PROBE_MANIFEST_DIR="$TMP/probe-manifest"
mkdir -p "$PROBE_MANIFEST_DIR"
cat >"$PROBE_MANIFEST_DIR/sysemble-vm.json" <<'JSON'
{
  "schema": 1,
  "name": "sysemble-vm",
  "version": "0.2.0",
  "guest": {
    "agent_unit": "sysemble-vm-agent.service",
    "minimal_build": "engine/vm/guest/minimal-build.sh",
    "engine_build": "engine/vm/guest/engine-build.sh",
    "build_mode": "engine-in-vm"
  }
}
JSON

if "$BIN" probe --json --image-dir "$PROBE_MANIFEST_DIR"   >"$TMP/probe-build-mode.json" 2>"$TMP/probe-build-mode.err"; then
  if jq -e '.build_mode == "engine-in-vm"' "$TMP/probe-build-mode.json" >/dev/null 2>&1; then
    pass "probe --image-dir reports guest.build_mode=engine-in-vm"
  else
    fail "probe --image-dir did not report build_mode: $(cat "$TMP/probe-build-mode.json")"
  fi
else
  fail "probe --image-dir failed: $(cat "$TMP/probe-build-mode.err")"
fi

PROBE_V1_DIR="$TMP/probe-manifest-v1"
mkdir -p "$PROBE_V1_DIR"
cat >"$PROBE_V1_DIR/sysemble-vm.json" <<'JSON'
{"schema": 1, "name": "sysemble-vm", "version": "0.1.0", "guest": {}}
JSON
if "$BIN" probe --json --image-dir "$PROBE_V1_DIR"   >"$TMP/probe-build-mode-v1.json" 2>/dev/null; then
  if jq -e '.build_mode == null and (.build_mode_reason | type == "string")'     "$TMP/probe-build-mode-v1.json" >/dev/null 2>&1; then
    pass "probe omits build_mode for a v1 manifest and explains why"
  else
    fail "probe v1 build_mode contract mismatch: $(cat "$TMP/probe-build-mode-v1.json")"
  fi
else
  fail "probe --image-dir with a v1 manifest failed"
fi

expect_rc "probe --image-dir without a value is a usage error" 2 "$BIN" probe --image-dir

if [ -f "$REPO/engine/vm/image/build/sysemble-vm.json" ]; then
  if "$BIN" probe --json --image-dir "$REPO/engine/vm/image/build"     >"$TMP/probe-real-image.json" 2>/dev/null &&
    jq -e '.build_mode == "engine-in-vm"' "$TMP/probe-real-image.json" >/dev/null 2>&1; then
    pass "probe reads the built v2 image manifest (build_mode=engine-in-vm)"
  else
    fail "probe did not read the built v2 image manifest: $(cat "$TMP/probe-real-image.json" 2>/dev/null)"
  fi
else
  skip "probe reads the built v2 image manifest (engine/vm/image/build absent)"
fi

expect_rc "probe exits 0 (a diagnostic, not a gate)" 0 "$BIN" probe
if "$BIN" probe >"$TMP/probe-h.txt" 2>&1; then
  if grep -q '^  supported:' "$TMP/probe-h.txt" &&
      grep -q '^  entitled:' "$TMP/probe-h.txt" &&
      grep -q '^  rosetta:' "$TMP/probe-h.txt" &&
      grep -q '^  reason:' "$TMP/probe-h.txt"; then
    pass "probe human output lists supported/entitled/rosetta/reason"
  else
    fail "probe human output is missing fields"
  fi
else
  fail "probe (human mode) failed"
fi

# MARK: - CLI grammar (exit 2)

if "$BIN" --help >"$TMP/help.txt" 2>&1 && grep -q '^Usage:' "$TMP/help.txt"; then
  pass "--help exits 0 and prints usage"
else
  fail "--help did not exit 0 with usage"
fi

if "$BIN" run --help >"$TMP/run-help.txt" 2>&1 && grep -q '^Usage:' "$TMP/run-help.txt"; then
  pass "run --help exits 0 and prints usage"
else
  fail "run --help did not exit 0 with usage"
fi

expect_rc "unknown command is a usage error" 2 "$BIN" frobnicate
expect_rc "unknown probe option is a usage error" 2 "$BIN" probe --bogus
expect_rc "run without required arguments is a usage error" 2 "$BIN" run
expect_rc "run with a missing option value is a usage error" 2 "$BIN" run --cpus

# MARK: - Synthetic fixtures (never boot a VM)

FAKE="$TMP/fake"
mkdir -p "$FAKE/image" "$FAKE/repo/builders/debian" "$FAKE/repo/engine/vm/guest"
# 1 MiB zero disk: >0 and a multiple of 512.
dd if=/dev/zero of="$FAKE/image/disk.img" bs=1024 count=1024 >/dev/null 2>&1
printf 'kernel' >"$FAKE/image/vmlinuz"
printf 'initrd' >"$FAKE/image/initrd.img"
printf '#!/usr/bin/env bash\nexit 0\n' >"$FAKE/repo/builders/debian/build.sh"
printf '#!/usr/bin/env bash\nexit 0\n' >"$FAKE/repo/engine/vm/guest/minimal-build.sh"
printf '{}\n' >"$FAKE/plan.json"
chmod +x "$FAKE/repo/builders/debian/build.sh" "$FAKE/repo/engine/vm/guest/minimal-build.sh"

# Fixtures without a guest script / plan.
mkdir -p "$FAKE/repo-incomplete/builders/debian"
cp "$FAKE/repo/builders/debian/build.sh" "$FAKE/repo-incomplete/builders/debian/build.sh"

# MARK: - serve (P2-a2; static checks only, never boots a VM)
#
# `serve` writes state under --state-dir, so a success case would start a VM.
# These checks cover the grammar, the usage/path exit codes, and the frozen
# device set (repo/control tags, env cmdline, no vsock).

if "$BIN" serve --help >"$TMP/serve-help.txt" 2>&1 &&
    grep -q '^Usage:' "$TMP/serve-help.txt" &&
    grep -q 'sysemble.mode=env' "$TMP/serve-help.txt"; then
  pass "serve --help exits 0 and documents the env mode cmdline"
else
  fail "serve --help did not document the env mode cmdline"
fi

if "$BIN" serve --help 2>&1 | grep -q -- '--mac'; then
  pass "serve --help documents --mac"
else
  fail "serve --help does not document --mac"
fi

expect_rc "serve without required arguments is a usage error" 2 "$BIN" serve
expect_rc "serve with a missing option value is a usage error" 2 "$BIN" serve --name

# M0-L4: --mac is parsed before any path/VM work; an invalid address is a
# usage error (2), while a valid one proceeds to the path checks (3).
expect_rc "serve --mac with an invalid address is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mac not-a-mac
expect_rc "serve --mac with a five-octet address is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mac 02:11:22:33:44
expect_rc "serve --mac is parsed before touching the image path" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mac 02:11:22:33:44:55
expect_rc "serve --cpus 0 is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --cpus 0
expect_rc "serve --state-dir / is refused as a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir / --name dev
expect_rc "serve with a missing image directory exits 3" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev
expect_rc "serve with a missing repository exits 3" 3 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo-missing" \
  --state-dir "$TMP/serve-state" --name dev
expect_rc "serve with an incomplete image exits 3" 3 \
  "$BIN" serve --image-dir "$FAKE/image-incomplete" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev

SERVE_SWIFT="$DIR/Sources/sysemble-vm/Serve.swift"
if [ -f "$SERVE_SWIFT" ]; then
  pass "Serve.swift exists"
else
  fail "Serve.swift is missing"
fi

if ! grep -rq 'VZVirtioSocketDevice' "$DIR/Sources/sysemble-vm/"; then
  pass "serve path has no vsock device (host reaches the guest over VZ NAT)"
else
  fail "a VZVirtioSocketDevice is configured in Sources/sysemble-vm"
fi

if grep -q 'sysemble.mode=env' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'controlTag = "sysemble-control"' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'repoTag = "sysemble-repo"' "$DIR/Sources/sysemble-vm/VZVM.swift"; then
  pass "VZVM defines the env cmdline fragment and the repo/control virtiofs tags"
else
  fail "VZVM is missing the env cmdline fragment or the virtiofs tags"
fi

if grep -q 'VZMACAddress' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'network.macAddress' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q -- '--mac' "$DIR/Sources/sysemble-vm/CLI.swift"; then
  pass "serve parses --mac and applies a VZMACAddress to the virtio-net device"
else
  fail "serve is missing the --mac/VZMACAddress wiring"
fi

if grep -q 'control' "$SERVE_SWIFT" &&
    grep -q 'state.json' "$SERVE_SWIFT" &&
    grep -q 'vm-disk.img' "$SERVE_SWIFT" &&
    grep -q 'ip.txt' "$SERVE_SWIFT" &&
    grep -q 'host_ed25519.pub' "$SERVE_SWIFT"; then
  pass "Serve.swift owns control/, state.json, vm-disk.img, ip.txt, and host_ed25519.pub"
else
  fail "Serve.swift is missing part of the serve contract"
fi

if grep -q 'serve' "$DIR/README.md"; then
  pass "README documents the serve subcommand"
else
  fail "README does not document serve"
fi

expect_rc "run with a missing --image-dir exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json"

mkdir -p "$FAKE/image-incomplete"
cp "$FAKE/image/vmlinuz" "$FAKE/image/initrd.img" "$FAKE/image-incomplete/"
expect_rc "run with an incomplete image (no disk.img) exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image-incomplete" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json"

expect_rc "run without engine/vm/guest/minimal-build.sh exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo-incomplete" \
  --out "$FAKE/out" --plan "$FAKE/plan.json"

expect_rc "run with a missing plan exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan-missing.json"

# A bad disk size must be rejected before a VM is constructed.
mkdir -p "$FAKE/image-badsize"
cp "$FAKE/image/vmlinuz" "$FAKE/image/initrd.img" "$FAKE/image-badsize/"
dd if=/dev/zero of="$FAKE/image-badsize/disk.img" bs=1000 count=1 >/dev/null 2>&1
expect_rc "run with a disk.img size that is not a multiple of 512 exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image-badsize" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json"

# --out exists but is a file: fail while preparing output, still no VM.
printf 'not a directory\n' >"$FAKE/out-file"
expect_rc "run with --out pointing at a file exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$FAKE/out-file" --plan "$FAKE/plan.json"

expect_rc "run --cpus 0 exits 2 before touching paths" 2 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json" --cpus 0

expect_rc "run --out / is refused as a usage error" 2 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out / --plan "$FAKE/plan.json"

# --json must keep stdout machine-readable even for a path error.
"$BIN" run --json --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --out "$TMP/json-out" --plan "$FAKE/plan.json" \
  >"$TMP/run-error.json" 2>"$TMP/run-error.err"
RC=$?
if [ "$RC" -eq 3 ] && jq -e '
    .rc == 3
    and .ready == false
    and .done == false
    and (.elapsed_seconds | type == "number")
    and (.log_path | type == "string")
    and (.serial_log | type == "string")
    and (.work_dir | type == "string")
    and (.error | type == "string" and length > 0)
  ' "$TMP/run-error.json" >/dev/null 2>&1; then
  pass "run --json emits the documented error object with rc=3"
else
  fail "run --json error contract mismatch (exit $RC): $(cat "$TMP/run-error.json")"
fi

# MARK: - --rosetta availability gate (no VM starts)

if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=notInstalled \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/rosetta-out" --plan "$FAKE/plan.json" \
  --rosetta --dry-run >"$TMP/rosetta-notinstalled.out" 2>"$TMP/rosetta-notinstalled.err"; then
  fail "run --rosetta accepted a notInstalled host"
else
  RC=$?
  if [ "$RC" -eq 3 ] &&
      grep -q 'softwareupdate --install-rosetta' "$TMP/rosetta-notinstalled.err"; then
    pass "run --rosetta exits 3 with the softwareupdate hint when not installed"
  else
    fail "run --rosetta notInstalled branch mismatch (exit $RC): $(cat "$TMP/rosetta-notinstalled.err")"
  fi
fi

if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=notSupported \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/rosetta-out" --plan "$FAKE/plan.json" \
  --rosetta --dry-run >"$TMP/rosetta-notsupported.out" 2>"$TMP/rosetta-notsupported.err"; then
  fail "run --rosetta accepted a notSupported host"
else
  RC=$?
  if [ "$RC" -eq 3 ] && grep -qi 'not supported' "$TMP/rosetta-notsupported.err"; then
    pass "run --rosetta exits 3 when the host does not support Rosetta"
  else
    fail "run --rosetta notSupported branch mismatch (exit $RC): $(cat "$TMP/rosetta-notsupported.err")"
  fi
fi

if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=bogus \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/rosetta-out" --plan "$FAKE/plan.json" \
  --rosetta --dry-run >"$TMP/rosetta-unknown.out" 2>"$TMP/rosetta-unknown.err"; then
  fail "run --rosetta accepted an unknown Rosetta status"
else
  RC=$?
  if [ "$RC" -eq 3 ] && grep -q 'could not be determined' "$TMP/rosetta-unknown.err"; then
    pass "run --rosetta exits 3 when availability is unknown"
  else
    fail "run --rosetta unknown branch mismatch (exit $RC): $(cat "$TMP/rosetta-unknown.err")"
  fi
fi

if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=installed \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/rosetta-out" --plan "$FAKE/plan.json" \
  --rosetta --dry-run --json >"$TMP/rosetta-installed.json" 2>"$TMP/rosetta-installed.err"; then
  if jq -e '.dry_run == true and .rosetta == true and .rc == 0' \
    "$TMP/rosetta-installed.json" >/dev/null 2>&1; then
    pass "run --rosetta proceeds when availability is installed"
  else
    fail "run --rosetta installed branch returned an unexpected JSON object"
  fi
else
  fail "run --rosetta failed with availability installed: $(cat "$TMP/rosetta-installed.err")"
fi

if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=notInstalled \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/rosetta-default-out" --plan "$FAKE/plan.json" \
  --dry-run >/dev/null 2>"$TMP/rosetta-default.err"; then
  pass "run without --rosetta does not consult Rosetta availability"
else
  fail "run without --rosetta failed under a notInstalled override: $(cat "$TMP/rosetta-default.err")"
fi

# MARK: - --job override (no VM starts)

expect_rc "run --job with a slash is a usage error" 2 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json" --job sub/evil.sh --dry-run

expect_rc "run --job .. is a usage error" 2 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json" --job .. --dry-run

expect_rc "run --job= (empty) is a usage error" 2 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json" --job= --dry-run

expect_rc "run --job pointing at a missing out file exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$FAKE/out" --plan "$FAKE/plan.json" --job missing.sh --dry-run

JOB_OUT="$TMP/job-out"
mkdir -p "$JOB_OUT/dir.sh"
printf '#!/usr/bin/env bash\necho hello\n' >"$JOB_OUT/hello.sh"
chmod +x "$JOB_OUT/hello.sh"

expect_rc "run --job pointing at a directory exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$JOB_OUT" --plan "$FAKE/plan.json" --job dir.sh --dry-run

if "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$JOB_OUT" --plan "$FAKE/plan.json" --job hello.sh --dry-run \
  >"$TMP/job-stdout.txt" 2>"$TMP/job-stderr.txt"; then
  JOB_CONTENT=$(cat "$JOB_OUT/.sysemble-vm/job.sh")
  JOB_STDOUT=$(cat "$TMP/job-stdout.txt")
  if [ "$JOB_CONTENT" = "bash /export/hello.sh" ] &&
      [ "$JOB_STDOUT" = "bash /export/hello.sh" ]; then
    pass "run --job publishes and prints bash /export/<name>"
  else
    fail "run --job published '$JOB_CONTENT' and printed '$JOB_STDOUT'"
  fi
else
  fail "run --job hello.sh --dry-run failed: $(cat "$TMP/job-stderr.txt")"
fi

if "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$JOB_OUT" --plan "$FAKE/plan.json" --job hello.sh --dry-run --json \
  >"$TMP/job.json" 2>"$TMP/job-json.err"; then
  if jq -e '
      .dry_run == true
      and .rc == 0
      and .job == "hello.sh"
      and (.job_path | type == "string" and endswith("/.sysemble-vm/job.sh"))
    ' "$TMP/job.json" >/dev/null 2>&1; then
    pass "run --job --json records the override"
  else
    fail "run --job --json object mismatch: $(cat "$TMP/job.json")"
  fi
else
  fail "run --job --dry-run --json failed: $(cat "$TMP/job-json.err")"
fi

DEFAULT_JOB='bash /work/engine/vm/guest/minimal-build.sh --plan /export/plan.json --out /out --export /export'
DRY_OUT="$TMP/dry-default"
mkdir -p "$DRY_OUT"
if "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$DRY_OUT" --plan "$FAKE/plan.json" --dry-run \
  >"$TMP/default-job-stdout.txt" 2>"$TMP/default-job.err"; then
  DEFAULT_CONTENT=$(cat "$DRY_OUT/.sysemble-vm/job.sh")
  DEFAULT_STDOUT=$(cat "$TMP/default-job-stdout.txt")
  if [ "$DEFAULT_CONTENT" = "$DEFAULT_JOB" ] &&
      [ "$DEFAULT_STDOUT" = "$DEFAULT_JOB" ] &&
      [ ! -e "$DRY_OUT/vm-disk.img" ]; then
    pass "run --dry-run keeps the frozen default job.sh and does not clone a disk"
  else
    fail "default job mismatch: file '$DEFAULT_CONTENT' stdout '$DEFAULT_STDOUT'"
  fi
else
  fail "run --dry-run with the default job failed: $(cat "$TMP/default-job.err")"
fi

# MARK: - --engine-image (P1-e5; no VM starts)

expect_rc "run --engine-image with a missing tar exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/engine-out" --plan "$FAKE/plan.json" \
  --engine-image "$FAKE/missing-engine.tar" --dry-run

: >"$FAKE/empty-engine.tar"
expect_rc "run --engine-image with an empty tar exits 3" 3 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/engine-out" --plan "$FAKE/plan.json" \
  --engine-image "$FAKE/empty-engine.tar" --dry-run

expect_rc "run --engine-image missing its value is a usage error" 2 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/engine-out" --plan "$FAKE/plan.json" --engine-image

expect_rc "run --engine-image= (empty) is a usage error" 2 \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$TMP/engine-out" --plan "$FAKE/plan.json" --engine-image= --dry-run

ENGINE_OUT="$TMP/engine-out"
mkdir -p "$ENGINE_OUT"
# mktemp can preserve a trailing slash from TMPDIR (".../T//sysemble...");
# the helper prints Foundation's standardized path, so compare with the
# normalized archive path.
ENGINE_TAR=$(printf '%s\n' "$ENGINE_OUT/engine-image.tar" | sed 's#//*#/#g')
printf 'not a real docker archive, but non-empty\n' >"$ENGINE_TAR"
printf '#!/usr/bin/env bash\nexit 0\n' >"$ENGINE_OUT/engine-job.sh"

if SYSEMBLE_VM_TEST_ROSETTA_AVAILABILITY=installed \
  "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$ENGINE_OUT" --plan "$FAKE/plan.json" --rosetta \
  --engine-image "$ENGINE_TAR" --job engine-job.sh \
  --dry-run --json >"$TMP/engine.json" 2>"$TMP/engine.err"; then
  if jq -e --arg tar "$ENGINE_TAR" '
      .dry_run == true
      and .rc == 0
      and .rosetta == true
      and .job == "engine-job.sh"
      and .engine_image == $tar
    ' "$TMP/engine.json" >/dev/null 2>&1; then
    pass "run --engine-image combines with --rosetta/--job and records the archive"
  else
    fail "run --engine-image JSON object mismatch: $(cat "$TMP/engine.json")"
  fi
  if [ "$(cat "$ENGINE_OUT/.sysemble-vm/job.sh")" = "bash /export/engine-job.sh" ]; then
    pass "run --engine-image keeps the --job command"
  else
    fail "run --engine-image changed the --job command: $(cat "$ENGINE_OUT/.sysemble-vm/job.sh")"
  fi
else
  fail "run --engine-image --dry-run failed: $(cat "$TMP/engine.err")"
fi

ENGINE_DEFAULT_OUT="$TMP/engine-default-out"
mkdir -p "$ENGINE_DEFAULT_OUT"
if "$BIN" run --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --out "$ENGINE_DEFAULT_OUT" --plan "$FAKE/plan.json" \
  --engine-image "$ENGINE_TAR" --dry-run \
  >"$TMP/engine-default.out" 2>"$TMP/engine-default.err"; then
  if [ "$(cat "$ENGINE_DEFAULT_OUT/.sysemble-vm/job.sh")" = "$DEFAULT_JOB" ] &&
    [ "$(cat "$TMP/engine-default.out")" = "$DEFAULT_JOB" ]; then
    pass "run --engine-image without --job keeps the frozen default job"
  else
    fail "run --engine-image changed the default job: $(cat "$ENGINE_DEFAULT_OUT/.sysemble-vm/job.sh")"
  fi
else
  fail "run --engine-image default-job --dry-run failed: $(cat "$TMP/engine-default.err")"
fi

if grep -q 'engineTag = "sysemble-engine"' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
  grep -q 'engineImage.deletingLastPathComponent()' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
  grep -q 'readOnly: true' "$DIR/Sources/sysemble-vm/VZVM.swift"; then
  pass "VZVM shares the engine archive directory read-only with tag sysemble-engine"
else
  fail "VZVM is missing the sysemble-engine read-only share"
fi

if "$BIN" run --help 2>&1 | grep -q -- '--engine-image'; then
  pass "run --help documents --engine-image"
else
  fail "run --help does not document --engine-image"
fi

# MARK: - Shell syntax

for script in "$DIR/build.sh" "$DIR/tests/vm_test.sh" \
  "$REPO/engine/vm/spikes/rosetta-spike.sh"; do
  if [ ! -f "$script" ]; then
    skip "bash -n $(basename "$script") (file absent)"
    continue
  fi
  if bash -n "$script" 2>"$TMP/bash-n.err"; then
    pass "bash -n $(basename "$script")"
  else
    fail "bash -n $(basename "$script"): $(cat "$TMP/bash-n.err")"
  fi
done

# MARK: - Optional E2E (explicit --boot only)

if [ "$BOOT" -eq 1 ]; then
  IMAGE_DIR=${SYsEMBLE_VM_IMAGE_DIR:-"$REPO/engine/vm/image/build"}
  PLAN=$PLAN_ARG
  if [ -z "$PLAN" ] && [ -n "${SYsEMBLE_VM_PLAN:-}" ]; then
    PLAN=$SYsEMBLE_VM_PLAN
  fi

  if [ ! -f "$IMAGE_DIR/disk.img" ] || [ ! -f "$IMAGE_DIR/vmlinuz" ] ||
      [ ! -f "$IMAGE_DIR/initrd.img" ]; then
    skip "boot: no E3a image under $IMAGE_DIR (build it or set SYsEMBLE_VM_IMAGE_DIR)"
  elif [ ! -f "$REPO/engine/vm/guest/minimal-build.sh" ]; then
    skip "boot: E3a guest script engine/vm/guest/minimal-build.sh is not present"
  else
    if [ -z "$PLAN" ] && command -v cargo >/dev/null 2>&1; then
      if (cd "$REPO" && cargo run -q -p sysemble-cli -- plan \
        examples/minimal-debian.yaml) >"$TMP/boot-plan.json" 2>"$TMP/boot-plan.err"; then
        PLAN=$TMP/boot-plan.json
      fi
    fi
    if [ -z "$PLAN" ] || [ ! -f "$PLAN" ]; then
      skip "boot: no plan (pass --plan or set SYsEMBLE_VM_PLAN)"
    else
      mkdir -p "$TMP/boot"
      if "$BIN" run --image-dir "$IMAGE_DIR" --repo "$REPO" --out "$TMP/boot" \
        --plan "$PLAN" --memory-mb 2048 --ready-timeout 180 --timeout 600 --json \
        >"$TMP/boot.json" 2>"$TMP/boot.err"; then
        if jq -e '.rc == 0 and .ready == true and .done == true' \
          "$TMP/boot.json" >/dev/null 2>&1; then
          pass "boot: VM reached ready, ran the job, and returned rc=0"
          for artifact in rootfs.tar.gz artifact-vm.json; do
            if [ -s "$TMP/boot/$artifact" ]; then
              pass "boot: exported $artifact"
            else
              fail "boot: missing or empty $TMP/boot/$artifact"
            fi
          done
        else
          fail "boot: JSON protocol result was not successful: $(cat "$TMP/boot.json")"
        fi
      else
        fail "boot: sysemble-vm run failed: $(tail -n 5 "$TMP/boot.err" | tr '\n' ' ')"
      fi
    fi
  fi
fi

# MARK: - Summary

printf '\nVM helper tests: %d passed, %d failed, %d skipped\n' "$PASS" "$FAIL" "$SKIP"
if [ "$FAIL" -ne 0 ]; then
  exit 1
fi
exit 0
