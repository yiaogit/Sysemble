#!/usr/bin/env bash
# Static/local checks for the Sysemble macOS VM helper (P1-e3b).
#
#   bash engine/vm/macos/tests/vm_test.sh [--boot] [--plan <plan.json>]
#                                             [--control] [--window] [--image-dir <dir>]
#
# Default mode NEVER starts a VM: it checks the built+ad-hoc-signed binary,
# probe's JSON contract, CLI exit codes, path validation (with synthetic
# image/repo trees), and the entitlement. This is what CI runs, because
# GitHub's macOS runners cannot nest Virtualization.framework.
#
# --boot is an opt-in end-to-end smoke test for a developer Mac that already
# has engine/vm/image/build (E3a). It is skipped when the image is absent.
# --control is an opt-in real-machine test of the serve control channel,
# teardown, extra disks, runner mode, and helper crash detection (M1-K5), and of
# a peer target's further disks and power button (design 0031). It is never run
# by CI.
# --window is the opt-in offscreen window-protocol suite (MV acceptance
# 13-16). It never puts a window on the screen: all children carry
# SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN=1.
set -u
set -o pipefail

DIR=$(cd "$(dirname "$0")/.." && pwd)
REPO=$(cd "$DIR/../../.." && pwd)
BIN="$DIR/.build/release/sysemble-vm"
IMAGE_DIR=${SYSEMBLE_VM_IMAGE_DIR:-${SYsEMBLE_VM_IMAGE_DIR:-"$REPO/engine/vm/image/build"}}

BOOT=0
CONTROL=0
WINDOW=0
PLAN_ARG=""
usage() {
  cat <<'EOF'
Usage: bash engine/vm/macos/tests/vm_test.sh [--boot] [--plan <plan.json>]
                                            [--control] [--window] [--image-dir <dir>]

Default: static checks only (safe on CI runners, never boots a VM).
  --boot         opt-in E2E smoke test; skipped unless engine/vm/image/build
                 contains disk.img/vmlinuz/initrd.img and E3a's guest script.
  --plan FILE    plan.json for --boot (otherwise $SYsEMBLE_VM_PLAN or a plan
                 generated with `cargo run -p sysemble-cli -- plan`).
  --control      opt-in M1-K5 real-machine tests (control channel, teardown,
                 --extra-disk, --mode runner, --no-repo, kill -9, and a peer
                 target's disks and shutdown). Boots VMs; never run by CI.
  --window       opt-in MV acceptance 13-16 window protocol tests. Boots VMs
                 offscreen (SYSEMBLE_VM_TEST_WINDOW_OFFSCREEN=1); never run by CI.
  --image-dir D  image directory for --boot, --control and --window (default:
                 engine/vm/image/build; SYSEMBLE_VM_IMAGE_DIR also works).
  --help         show this help.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --boot)
      BOOT=1
      shift
      ;;
    --control)
      CONTROL=1
      shift
      ;;
    --window)
      WINDOW=1
      shift
      ;;
    --image-dir)
      if [ "$#" -lt 2 ]; then
        echo "error: --image-dir requires a value" >&2
        exit 2
      fi
      IMAGE_DIR=$2
      shift 2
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
expect_rc "recognize without arguments is a usage error" 2 "$BIN" recognize
expect_rc "recognize with two arguments is a usage error" 2 "$BIN" recognize one two
expect_rc "recognize with an unknown option is a usage error" 2 "$BIN" recognize --bogus
if "$BIN" recognize --help >"$TMP/recognize-help.txt" 2>&1 &&
  grep -q '^Usage:' "$TMP/recognize-help.txt"; then
  pass "recognize --help exits 0 and prints usage"
else
  fail "recognize --help did not exit 0 with usage"
fi
expect_rc "recognize with a missing file exits 3" 3 "$BIN" recognize "$TMP/no-such-frame.png"
if [ -s "$TMP/stdout" ]; then
  fail "recognize with a missing file wrote to standard output"
else
  pass "recognize with a missing file writes nothing to standard output"
fi
printf 'this is not a PNG\n' >"$TMP/not-a-frame.png"
expect_rc "recognize with a non-image exits 3" 3 "$BIN" recognize "$TMP/not-a-frame.png"
if [ -s "$TMP/stdout" ]; then
  fail "recognize with a non-image wrote to standard output"
else
  pass "recognize with a non-image writes nothing to standard output"
fi

# The hidden `keymap` command prints the helper's own key table (MV contract
# 2.8 item 35); its entries must be those of the generated data file.
KEYMAP_JSON="$DIR/../../../spec/keymap/us-ascii.json"
if "$BIN" keymap >"$TMP/keymap.json" 2>"$TMP/keymap.err" &&
    python3 - "$TMP/keymap.json" "$KEYMAP_JSON" <<'PY'
import json
import sys

own, data = (json.load(open(path, encoding="utf-8")) for path in sys.argv[1:3])
if own != data or len(own["entries"]) != 97:
    raise SystemExit("the tables differ")
PY
then
  pass "keymap prints the 97 entries of spec/keymap/us-ascii.json"
else
  fail "keymap differs from spec/keymap/us-ascii.json"
fi
expect_rc "keymap with an argument is a usage error" 2 "$BIN" keymap extra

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

if "$BIN" serve --help 2>&1 | grep -q -- 'sysemble.norepo=1'; then
  pass "serve --help documents the --no-repo cmdline marker"
else
  fail "serve --help does not document sysemble.norepo=1"
fi

for flag in --repo-ro --egress sysemble.repo=ro sysemble.egress=off; do
  if "$BIN" serve --help 2>&1 | grep -q -- "$flag"; then
    pass "serve --help documents $flag"
  else
    fail "serve --help does not document $flag"
  fi
done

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

# MARK: - serve M1-K5 grammar (no VM starts)

for flag in --control-stdin --shutdown-timeout --extra-disk --mode --no-repo; do
  if "$BIN" serve --help 2>&1 | grep -q -- "$flag"; then
    pass "serve --help documents $flag"
  else
    fail "serve --help does not document $flag"
  fi
done
for words in "--data-disk <file>" "--disc <file>" "--usb-disk <file>" \
  "--usb-disk-ro <file>" "shutdown presses the power button"; do
  if "$BIN" serve --help 2>&1 | grep -qF -- "$words"; then
    pass "serve --help documents a peer target's $words"
  else
    fail "serve --help does not document a peer target's $words"
  fi
done

expect_rc "serve --control-stdin with a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --control-stdin=1
expect_rc "serve --no-repo with a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --no-repo=1
expect_rc "serve --shutdown-timeout without a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --shutdown-timeout
expect_rc "serve --shutdown-timeout 0 is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --shutdown-timeout 0
expect_rc "serve --shutdown-timeout abc is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --shutdown-timeout abc
expect_rc "serve --mode without a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mode
expect_rc "serve --mode bogus is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mode bogus
expect_rc "serve --repo and --no-repo are mutually exclusive" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --no-repo

expect_rc "serve --repo-ro requires --repo" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --state-dir "$TMP/serve-state" \
  --name dev --repo-ro
expect_rc "serve --repo-ro and --no-repo are mutually exclusive" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --repo-ro --no-repo
expect_rc "serve --repo-ro with a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --repo-ro=1
expect_rc "serve --egress without a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --egress
expect_rc "serve --egress bogus is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --egress bogus
expect_rc "serve --repo-ro is parsed and reaches the path check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --repo-ro
expect_rc "serve --egress off is parsed and reaches the path check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --egress off

# --display (design 0024): a size that is offered, never with a runner.
expect_rc "serve --display without a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --display
for bad_display in 1281x800 1280x801 638x480 1922x1080 1280x478 1280x1082 abc 1280x x800 1280x800x2; do
  expect_rc "serve --display $bad_display is a usage error" 2 \
    "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
    --state-dir "$TMP/serve-state" --name dev --display "$bad_display"
done
expect_rc "serve --display with --mode runner is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mode runner --display 1280x800
# --sound and --outbound-mac (design 0029): only where they are offered.
expect_rc "serve --sound with --mode runner is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mode runner --sound
expect_rc "serve --sound without --display is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --sound
expect_rc "serve --sound=yes is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --display 1280x800 --sound=yes
expect_rc "serve --outbound-mac without --mode target is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --outbound-mac 02:34:00:00:00:02
# --restore (design 0028): a workspace with a display and a control channel.
expect_rc "serve --restore with --mode runner is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mode runner --control-stdin --restore /x
expect_rc "serve --restore without --display is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --control-stdin --restore /x
expect_rc "serve --restore without --control-stdin is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --display 1280x800 --restore /x
expect_rc "serve --display --sound is parsed and reaches the path check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --display 1280x800 --sound
expect_rc "serve --display 1280x800 is parsed and reaches the path check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --display 1280x800
expect_rc "serve --display 640x480 is parsed and reaches the path check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --display 640x480
expect_rc "serve --display 1920x1080 is parsed and reaches the path check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --display 1920x1080

# --no-repo removes the --repo requirement: parsing proceeds to the image check.
expect_rc "serve --no-repo does not require --repo (reaches the path check)" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" \
  --state-dir "$TMP/serve-state" --name dev --no-repo
expect_rc "serve --mode runner is parsed and reaches the path check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mode runner
expect_rc "serve --mode env is parsed and reaches the image check" 3 \
  "$BIN" serve --image-dir "$FAKE/image-missing" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --mode env

mkdir -p "$FAKE/extra-dir"
dd if=/dev/zero of="$FAKE/extra-disk.img" bs=1024 count=1024 >/dev/null 2>&1

expect_rc "serve --extra-disk without a value is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --extra-disk
expect_rc "serve --extra-disk= (empty) is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --extra-disk=
expect_rc "serve --extra-disk=:ro (empty path) is a usage error" 2 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --extra-disk=:ro
expect_rc "serve --extra-disk with a missing path exits 3" 3 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --extra-disk "$FAKE/missing.img"
expect_rc "serve --extra-disk with a directory exits 3" 3 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --extra-disk "$FAKE/extra-dir"
if mkfifo "$FAKE/extra-fifo" 2>/dev/null; then
  expect_rc "serve --extra-disk with a FIFO exits 3" 3 \
    "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
    --state-dir "$TMP/serve-state" --name dev --extra-disk "$FAKE/extra-fifo"
fi
expect_rc "serve --extra-disk with :ro and a missing path exits 3" 3 \
  "$BIN" serve --image-dir "$FAKE/image" --repo "$FAKE/repo" \
  --state-dir "$TMP/serve-state" --name dev --extra-disk "$FAKE/missing.img:ro"

# M1-2b: compile the pure command-line composer and check the four flag
# combinations exactly. No VM, no image, no server.
CMDLINE_SWIFT="$DIR/Sources/sysemble-vm/ServeCommandLine.swift"
CMDLINE_PROBE="$DIR/tests/cmdline_probe.swift"
if [ ! -f "$CMDLINE_SWIFT" ] || [ ! -f "$CMDLINE_PROBE" ]; then
  fail "ServeCommandLine.swift or tests/cmdline_probe.swift is missing"
elif ! command -v swiftc >/dev/null 2>&1; then
  skip "serve kernel cmdline combinations (swiftc not available)"
else
  mkdir -p "$TMP/swift-module-cache"
  if swiftc -module-cache-path "$TMP/swift-module-cache" \
    -o "$TMP/serve-cmdline" "$CMDLINE_SWIFT" "$CMDLINE_PROBE" \
    >"$TMP/cmdline-build.out" 2>"$TMP/cmdline-build.err"; then
    CMDLINE_BASE='console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target'
    EXPECTED_CMDLINES=$(cat <<EOF
env-repo-on:$CMDLINE_BASE sysemble.mode=env
env-repo-off:$CMDLINE_BASE sysemble.mode=env sysemble.egress=off
env-repo-ro-on:$CMDLINE_BASE sysemble.mode=env sysemble.repo=ro
env-repo-ro-off:$CMDLINE_BASE sysemble.mode=env sysemble.repo=ro sysemble.egress=off
env-norepo-on:$CMDLINE_BASE sysemble.mode=env sysemble.norepo=1
env-norepo-off:$CMDLINE_BASE sysemble.mode=env sysemble.norepo=1 sysemble.egress=off
runner-repo-on:$CMDLINE_BASE sysemble.mode=env sysemble.runner=1
runner-repo-off:$CMDLINE_BASE sysemble.mode=env sysemble.runner=1
runner-repo-ro-on:$CMDLINE_BASE sysemble.mode=env sysemble.repo=ro sysemble.runner=1
runner-repo-ro-off:$CMDLINE_BASE sysemble.mode=env sysemble.repo=ro sysemble.runner=1
runner-norepo-on:$CMDLINE_BASE sysemble.mode=env sysemble.norepo=1 sysemble.runner=1
runner-norepo-off:$CMDLINE_BASE sysemble.mode=env sysemble.norepo=1 sysemble.runner=1
display-env-repo-on:$CMDLINE_BASE sysemble.mode=env sysemble.display=1
display-env-norepo-off:$CMDLINE_BASE sysemble.mode=env sysemble.norepo=1 sysemble.egress=off sysemble.display=1
display-runner-repo-on:$CMDLINE_BASE sysemble.mode=env sysemble.runner=1
EOF
)
    ACTUAL_CMDLINES=$("$TMP/serve-cmdline")
    if [ "$ACTUAL_CMDLINES" = "$EXPECTED_CMDLINES" ]; then
      pass "serve kernel cmdline matches for all 12 repo/mode/egress combinations and the 3 with a display"
    else
      fail "serve kernel cmdline mismatch: $(printf '%s' "$ACTUAL_CMDLINES" | tr '\n' ' ')"
    fi
  else
    fail "cannot compile the ServeCommandLine probe: $(head -n 3 "$TMP/cmdline-build.err" | tr '\n' ' ')"
  fi
fi

# The `frame` command writes where the parent says: only a plain file directly
# in the state directory, never through a link. Compiled alone, no VM.
STATEPATH_SWIFT="$DIR/Sources/sysemble-vm/StatePath.swift"
STATEPATH_PROBE="$DIR/tests/statepath_probe.swift"
if [ ! -f "$STATEPATH_SWIFT" ] || [ ! -f "$STATEPATH_PROBE" ]; then
  fail "StatePath.swift or tests/statepath_probe.swift is missing"
elif ! command -v swiftc >/dev/null 2>&1; then
  skip "paths for the frame command (swiftc not available)"
else
  mkdir -p "$TMP/swift-module-cache" "$TMP/statepath"
  if swiftc -module-cache-path "$TMP/swift-module-cache" \
    -o "$TMP/statepath-probe" "$STATEPATH_SWIFT" "$STATEPATH_PROBE" \
    >"$TMP/statepath-build.out" 2>"$TMP/statepath-build.err"; then
    EXPECTED_STATEPATH=$(cat <<'EOF'
new-file:yes
existing-file:yes
through-a-link-to-the-directory:yes
link-to-a-file-elsewhere:no
link-to-nothing:no
a-directory:no
in-a-subdirectory:no
through-a-link-out:no
climbing-out:no
climbing-and-back:no
sibling-with-the-same-start:no
the-directory-itself:no
trailing-slash:no
doubled-slash:yes
doubled-slash-into-a-subdirectory:no
dot-part:no
relative:no
empty:no
elsewhere:no
write-new:written
write-taken:refused
write-through-a-link:refused
write-through-a-dangling-link:refused
victim:keep
made-elsewhere:no
EOF
)
    ACTUAL_STATEPATH=$("$TMP/statepath-probe" "$TMP/statepath" 2>&1)
    if [ "$ACTUAL_STATEPATH" = "$EXPECTED_STATEPATH" ]; then
      pass "the frame command's path is a plain file directly in the state directory, and no write goes through a link"
    else
      fail "frame path rules differ: $(printf '%s' "$ACTUAL_STATEPATH" | tr '\n' ' ')"
    fi
  else
    fail "cannot compile the StatePath probe: $(head -n 3 "$TMP/statepath-build.err" | tr '\n' ' ')"
  fi
fi

# Window geometry, state/seq debounce, frame seed, pointer mapping and the
# key-release guard.  Pure Window.swift only: no VM and no application object.
WINDOW_SWIFT="$DIR/Sources/sysemble-vm/Window.swift"
WINDOW_PROBE="$DIR/tests/window_probe.swift"
if [ ! -f "$WINDOW_SWIFT" ] || [ ! -f "$WINDOW_PROBE" ]; then
  fail "Window.swift or tests/window_probe.swift is missing"
elif ! command -v swiftc >/dev/null 2>&1; then
  skip "window geometry/state probe (swiftc not available)"
else
  mkdir -p "$TMP/swift-module-cache"
  if swiftc -module-cache-path "$TMP/swift-module-cache" \
    -o "$TMP/window-probe" "$WINDOW_SWIFT" "$WINDOW_PROBE" \
    >"$TMP/window-build.out" 2>"$TMP/window-build.err"; then
    WINDOW_PROBE_OUT=$("$TMP/window-probe" 2>&1)
    WINDOW_PROBE_RC=$?
    if [ "$WINDOW_PROBE_RC" -eq 0 ] &&
        printf '%s\n' "$WINDOW_PROBE_OUT" | grep -q 'window-probe: [0-9][0-9]* passed, 0 failed'; then
      pass "window probe: geometry table, seq/debounce, frame seed, pointer conversion and key-up guard pass"
    else
      fail "window probe failed: $(printf '%s\n' "$WINDOW_PROBE_OUT" | grep '^FAIL:' | head -n 3 | tr '\n' ' ')"
    fi
  else
    fail "cannot compile the Window probe: $(head -n 3 "$TMP/window-build.err" | tr '\n' ' ')"
  fi
fi

# Typing the clipboard's text: normalisation, checks, confirmation, key events,
# pace, every way to stop, counts and the key table.  Pure Typing.swift only.
TYPING_SWIFT="$DIR/Sources/sysemble-vm/Typing.swift"
TYPING_PROBE="$DIR/tests/typing_probe.swift"
if [ ! -f "$TYPING_SWIFT" ] || [ ! -f "$TYPING_PROBE" ] || [ ! -f "$KEYMAP_JSON" ]; then
  fail "Typing.swift, tests/typing_probe.swift or spec/keymap/us-ascii.json is missing"
elif ! command -v swiftc >/dev/null 2>&1; then
  skip "typing probe (swiftc not available)"
else
  mkdir -p "$TMP/swift-module-cache"
  if swiftc -module-cache-path "$TMP/swift-module-cache" \
    -o "$TMP/typing-probe" "$TYPING_SWIFT" "$TYPING_PROBE" \
    >"$TMP/typing-build.out" 2>"$TMP/typing-build.err"; then
    TYPING_PROBE_OUT=$("$TMP/typing-probe" "$KEYMAP_JSON" 2>&1)
    TYPING_PROBE_RC=$?
    if [ "$TYPING_PROBE_RC" -eq 0 ] &&
        printf '%s\n' "$TYPING_PROBE_OUT" | grep -q 'typing-probe: [0-9][0-9]* passed, 0 failed'; then
      pass "typing probe: text checks, confirmation, key events, pace, cancelling, counts and key table pass"
    else
      fail "typing probe failed: $(printf '%s\n' "$TYPING_PROBE_OUT" | grep '^FAIL:' | head -n 3 | tr '\n' ' ')"
    fi
  else
    fail "cannot compile the typing probe: $(head -n 3 "$TMP/typing-build.err" | tr '\n' ' ')"
  fi
fi

# A peer target's further disks (design 0031): the options, the order of the
# devices, every refusal with its exit code.  Pure TargetStorage.swift, with
# Support.swift for the errors it throws: no framework, no VM.
STORAGE_SWIFT="$DIR/Sources/sysemble-vm/TargetStorage.swift"
SUPPORT_SWIFT="$DIR/Sources/sysemble-vm/Support.swift"
STORAGE_PROBE="$DIR/tests/storage_probe.swift"
if [ ! -f "$STORAGE_SWIFT" ] || [ ! -f "$SUPPORT_SWIFT" ] || [ ! -f "$STORAGE_PROBE" ]; then
  fail "TargetStorage.swift, Support.swift or tests/storage_probe.swift is missing"
elif ! command -v swiftc >/dev/null 2>&1; then
  skip "storage probe (swiftc not available)"
else
  mkdir -p "$TMP/swift-module-cache" "$TMP/storage"
  if swiftc -module-cache-path "$TMP/swift-module-cache" \
    -o "$TMP/storage-probe" "$STORAGE_SWIFT" "$SUPPORT_SWIFT" "$STORAGE_PROBE" \
    >"$TMP/storage-build.out" 2>"$TMP/storage-build.err"; then
    STORAGE_PROBE_OUT=$("$TMP/storage-probe" "$TMP/storage" 2>&1)
    STORAGE_PROBE_RC=$?
    if [ "$STORAGE_PROBE_RC" -eq 0 ] &&
        printf '%s\n' "$STORAGE_PROBE_OUT" | grep -q 'storage-probe: [0-9][0-9]* passed, 0 failed'; then
      pass "storage probe: the four options, the order of the devices and every refusal pass"
    else
      fail "storage probe failed: $(printf '%s\n' "$STORAGE_PROBE_OUT" | grep '^FAIL:' | head -n 3 | tr '\n' ' ')"
    fi
  else
    fail "cannot compile the storage probe: $(head -n 3 "$TMP/storage-build.err" | tr '\n' ' ')"
  fi
fi

if grep -q 'sysemble.runner=1' "$DIR/Sources/sysemble-vm/ServeCommandLine.swift" &&
    grep -q 'sysemble.norepo=1' "$DIR/Sources/sysemble-vm/ServeCommandLine.swift" &&
    grep -q 'sysemble.repo=ro' "$DIR/Sources/sysemble-vm/ServeCommandLine.swift" &&
    grep -q 'sysemble.egress=off' "$DIR/Sources/sysemble-vm/ServeCommandLine.swift" &&
    grep -q 'repoRO: repo != nil && repoReadOnly' \
      "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'egressOff: egress == .off' "$DIR/Sources/sysemble-vm/VZVM.swift"; then
  pass "the cmdline composer has repo-ro/egress markers and VZVM derives them"
else
  fail "the repo-ro/egress cmdline wiring is incomplete"
fi

# The display's devices are added in one place, and only when asked for.
# A window can now be shown by a window command.  The checker scans every
# Swift source for all screen/key/main/activation/run-mode/full-screen/
# deminiaturize spellings, requires each in its allowlisted function, and
# checks that presentOnScreen is reachable only through the control-channel
# open request (contract 2.4 item 17; acceptance 14).
if [ "$(grep -c 'VZVirtioGraphicsDeviceConfiguration()' "$DIR/Sources/sysemble-vm/VZVM.swift")" = 1 ] &&
    grep -q 'display: DisplaySize? = nil' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'orderOut' "$DIR/Sources/sysemble-vm/Display.swift" &&
    python3 "$DIR/tests/window_source_assert.py" "$DIR/Sources/sysemble-vm" >/dev/null; then
  pass "VZVM adds display devices only when asked; all screen/activation/fullscreen APIs and the control-open route pass the all-source assertion"
else
  fail "the display wiring is incomplete, or a screen/activation call is outside the open path"
fi

if grep -q 'readOnly: repoReadOnly' "$DIR/Sources/sysemble-vm/VZVM.swift"; then
  pass "VZVM enforces --repo-ro with a read-only directory share"
else
  fail "VZVM does not use a read-only repository share"
fi

if grep -q 'extraDisks' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'readOnly: extra.readOnly' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'storageDevices.append' "$DIR/Sources/sysemble-vm/VZVM.swift"; then
  pass "VZVM attaches --extra-disk images in order with a read-only option"
else
  fail "VZVM is missing the --extra-disk block-device wiring"
fi

# Every disk a guest boots with is attached cached: with the default
# caching mode a Linux guest under the host's memory pressure reads zeros
# (S34). (The probe's only validates a configuration; nothing boots it.)
attachments=$(cat "$DIR/Sources/sysemble-vm/VZVM.swift" "$DIR/Sources/sysemble-vm/Target.swift" \
  "$DIR/Sources/sysemble-vm/TargetStorageDevices.swift" |
  grep -c 'try VZDiskImageStorageDeviceAttachment(')
cached=$(cat "$DIR/Sources/sysemble-vm/VZVM.swift" "$DIR/Sources/sysemble-vm/Target.swift" \
  "$DIR/Sources/sysemble-vm/TargetStorageDevices.swift" |
  grep -c 'cachingMode: .cached,')
if [ "$attachments" -ge 5 ] && [ "$attachments" = "$cached" ] &&
    grep -q 'cachingMode: .cached,' "$DIR/Sources/sysemble-vm/Target.swift" &&
    grep -q 'cachingMode: .cached,' "$DIR/Sources/sysemble-vm/TargetStorageDevices.swift"; then
  pass "every disk attachment ($attachments) is cached, a peer target's too"
else
  fail "a disk attachment is not cached ($cached of $attachments)"
fi

if grep -q 'isRegularFileStrict' "$DIR/Sources/sysemble-vm/Serve.swift"; then
  pass "serve rejects non-regular --extra-disk files (FIFOs, devices)"
else
  fail "serve does not check that --extra-disk is a regular file"
fi

if grep -q 'SYSEMBLE_VM_TEST_EXTRA_CMDLINE' \
      "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'SYSEMBLE_VM_TEST_SERIAL_INPUT' \
      "$DIR/Sources/sysemble-vm/Serve.swift" &&
    grep -q 'SYSEMBLE_VM_TEST_EXTRA_CMDLINE' "$DIR/README.md"; then
  pass "the test-only cmdline/serial hooks are present and documented"
else
  fail "the test-only cmdline/serial hooks are missing or undocumented"
fi

if [ -f "$DIR/Sources/sysemble-vm/Control.swift" ] &&
    grep -q 'ControlChannel' "$DIR/Sources/sysemble-vm/Serve.swift"; then
  pass "Serve.swift uses the Control.swift stdin channel"
else
  fail "the serve control channel is missing (Control.swift / Serve.swift)"
fi

if grep -q 'shutdown_graceful' "$DIR/Sources/sysemble-vm/Serve.swift" &&
    grep -q 'shutdown_ms' "$DIR/Sources/sysemble-vm/Serve.swift" &&
    grep -q 'stop_reason' "$DIR/Sources/sysemble-vm/Serve.swift" &&
    grep -q '"paused"' "$DIR/Sources/sysemble-vm/Serve.swift"; then
  pass "Serve.swift writes the K2 teardown/pause fields to state.json"
else
  fail "Serve.swift is missing part of the K2 state.json field set"
fi

if grep -q 'sysemble-vm serve --image-dir' "$DIR/README.md" 2>/dev/null &&
    grep -q -- '--control-stdin' "$DIR/README.md" 2>/dev/null; then
  pass "README documents the K5 serve options"
else
  fail "README does not document the K5 serve options"
fi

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

if grep -q 'sysemble.mode=env' "$DIR/Sources/sysemble-vm/ServeCommandLine.swift" &&
    grep -q 'controlTag = "sysemble-control"' "$DIR/Sources/sysemble-vm/VZVM.swift" &&
    grep -q 'repoTag = "sysemble-repo"' "$DIR/Sources/sysemble-vm/VZVM.swift"; then
  pass "ServeCommandLine defines the env cmdline and VZVM the repo/control virtiofs tags"
else
  fail "the env cmdline fragment or the virtiofs tags are missing"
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
  PLAN=$PLAN_ARG
  if [ -z "$PLAN" ] && [ -n "${SYsEMBLE_VM_PLAN:-}" ]; then
    PLAN=$SYsEMBLE_VM_PLAN
  fi

  if [ ! -f "$IMAGE_DIR/disk.img" ] || [ ! -f "$IMAGE_DIR/vmlinuz" ] ||
      [ ! -f "$IMAGE_DIR/initrd.img" ]; then
    skip "boot: no E3a image under $IMAGE_DIR (build it or set SYSEMBLE_VM_IMAGE_DIR)"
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

# MARK: - Optional real-machine K5 tests (explicit --control only)

if [ "$CONTROL" -eq 1 ]; then
  if [ ! -f "$IMAGE_DIR/disk.img" ] || [ ! -f "$IMAGE_DIR/vmlinuz" ] ||
      [ ! -f "$IMAGE_DIR/initrd.img" ]; then
    skip "control: no image under $IMAGE_DIR (build it or set SYSEMBLE_VM_IMAGE_DIR)"
  elif ! command -v python3 >/dev/null 2>&1; then
    skip "control: python3 is required for the control-channel test driver"
  elif ! command -v ssh >/dev/null 2>&1; then
    skip "control: ssh is required for the guest checks"
  else
    CONTROL_ROOT=$TMP/control
    mkdir -p "$CONTROL_ROOT"
    echo
    echo "== M1-K5 real-machine tests (1 VM at a time, 2048 MiB) =="
    SYSEMBLE_VM_HELPER="$BIN" \
      SYSEMBLE_VM_IMAGE_DIR="$IMAGE_DIR" \
      SYSEMBLE_VM_REPO="$REPO" \
      SYSEMBLE_VM_TEST_TMP="$CONTROL_ROOT" \
      python3 "$DIR/tests/control_test.py" 2>&1 | tee "$TMP/control.out"
    CONTROL_RC=${PIPESTATUS[0]}
    while IFS= read -r line; do
      case "$line" in
        PASS:*) PASS=$((PASS + 1)) ;;
        FAIL:*) FAIL=$((FAIL + 1)) ;;
        SKIP:*) SKIP=$((SKIP + 1)) ;;
      esac
    done <"$TMP/control.out"
    if [ "$CONTROL_RC" -ne 0 ] && ! grep -q '^FAIL:' "$TMP/control.out"; then
      fail "control: the K5 test driver exited $CONTROL_RC without a FAIL line"
    fi
  fi
fi


# MARK: - Optional offscreen window tests (explicit --window only)

if [ "$WINDOW" -eq 1 ]; then
  if [ ! -f "$IMAGE_DIR/disk.img" ] || [ ! -f "$IMAGE_DIR/vmlinuz" ] ||
      [ ! -f "$IMAGE_DIR/initrd.img" ]; then
    skip "window: no image under $IMAGE_DIR (build it or set SYSEMBLE_VM_IMAGE_DIR)"
  elif ! command -v python3 >/dev/null 2>&1; then
    skip "window: python3 is required for the window-protocol test driver"
  else
    echo
    echo "== MV window protocol tests, offscreen only (1 VM at a time, 2048 MiB) =="
    SYSEMBLE_VM_HELPER="$BIN" \
      SYSEMBLE_VM_IMAGE_DIR="$IMAGE_DIR" \
      SYSEMBLE_VM_REPO="$REPO" \
      SYSEMBLE_VM_TEST_TMP="$TMP/window" \
      python3 "$DIR/tests/window_test.py" 2>&1 | tee "$TMP/window.out"
    WINDOW_RC=${PIPESTATUS[0]}
    while IFS= read -r line; do
      case "$line" in
        PASS:*) PASS=$((PASS + 1)) ;;
        FAIL:*) FAIL=$((FAIL + 1)) ;;
        SKIP:*) SKIP=$((SKIP + 1)) ;;
      esac
    done <"$TMP/window.out"
    if [ "$WINDOW_RC" -ne 0 ] && ! grep -q '^FAIL:' "$TMP/window.out"; then
      fail "window: the MV window test driver exited $WINDOW_RC without a FAIL line"
    fi
  fi
fi


# MARK: - P1a peer target mode: options that do not belong there
PEER_T="${TMP}/peer-target"
check_peer_bad() {
  label=$1; want=$2; shift 2
  out=$("$BIN" serve --mode target --state-dir "$PEER_T" --name t --disk "$PEER_T/d.img" --control-stdin "$@" 2>&1)
  rc=$?
  if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF -- "$want"; then
    pass "serve --mode target: $label is a usage error (exit 2)"
  else
    fail "serve --mode target: $label (exit $rc): $out"
  fi
}
check_peer_bad "--repo" "--repo is not available with --mode target" --repo "$REPO"
# P1b: a network card is --net-fd with --mac, both or neither; the
# descriptor must be a datagram socket.
check_peer_bad "--mac alone" "--net-fd and --mac go together" --mac 02:33:00:00:00:02
check_peer_bad "--net-fd alone" "--net-fd and --mac go together" --net-fd 3
check_peer_bad "--net-fd 1" "descriptor number above 2" --net-fd 1 --mac 02:33:00:00:00:02
check_peer_bad "a closed --net-fd" "is not a datagram socket" --net-fd 9 --mac 02:33:00:00:00:02
check_peer_bad "a bad --mac" "--mac must be six" --net-fd 3 --mac 02:33:00:00:00
check_peer_bad "a bad --outbound-mac" "--outbound-mac must be six" --outbound-mac 02:34:00:00:00
check_peer_bad "an empty --outbound-mac" "--outbound-mac requires a non-empty value" --outbound-mac=
check_peer_bad "--egress" "--egress is not available" --egress off
# Further disks (design 0031 section 7): what the command line alone tells is
# a usage error.
check_peer_bad "--extra-disk" "--extra-disk is not available" --extra-disk "$PEER_T/e.img"
check_peer_bad "two installation discs" "--disc may be given only once" --disc /a.iso --disc /b.iso
for disk_option in --disc --data-disk --usb-disk --usb-disk-ro; do
  check_peer_bad "$disk_option= (empty)" "$disk_option requires a non-empty value" "$disk_option="
  check_peer_bad "$disk_option without a value" "$disk_option requires a value" "$disk_option"
  for other_mode in env runner; do
    out=$("$BIN" serve --mode "$other_mode" --image-dir "$IMAGE_DIR" --state-dir "$PEER_T" --name t --no-repo "$disk_option" "$PEER_T/d.img" 2>&1); rc=$?
    if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF -- "$disk_option is only for --mode target"; then pass "serve --mode $other_mode with $disk_option is a usage error (exit 2)"; else fail "serve --mode $other_mode with $disk_option (exit $rc): $out"; fi
  done
done
# The files are looked at before anything is made: the state directory stays
# empty. Standard input is at its end, so that a file wrongly taken would not
# leave a machine running.
PEER_D="${TMP}/peer-disks"
mkdir -p "$PEER_D/state" "$PEER_D/directory"
for disk_file in main data disc; do
  dd if=/dev/zero of="$PEER_D/$disk_file.img" bs=1024 count=1024 >/dev/null 2>&1
done
dd if=/dev/zero of="$PEER_D/odd.img" bs=1000 count=1 >/dev/null 2>&1
: >"$PEER_D/empty.img"
ln -s "$PEER_D/disc.img" "$PEER_D/disc-link.iso"
ln "$PEER_D/data.img" "$PEER_D/data-again.img"
check_peer_disks() {
  label=$1; code=$2; want=$3; shift 3
  out=$("$BIN" serve --mode target --state-dir "$PEER_D/state" --name t --disk "$PEER_D/main.img" --control-stdin "$@" 2>&1 </dev/null)
  rc=$?
  made=$(ls -A "$PEER_D/state")
  if [ "$rc" -eq "$code" ] && [ -z "$made" ] && printf '%s' "$out" | grep -qF -- "$want"; then
    pass "serve --mode target: $label is refused before anything is made (exit $code)"
  else
    fail "serve --mode target: $label (exit $rc, made: $made): $out"
  fi
}
check_peer_disks "a --disc that is not there" 3 "--disc is not a regular file" --disc "$PEER_D/missing.iso"
check_peer_disks "a directory as --data-disk" 3 "--data-disk is not a regular file" --data-disk "$PEER_D/directory"
if mkfifo "$PEER_D/fifo" 2>/dev/null; then
  check_peer_disks "a FIFO as --usb-disk" 3 "--usb-disk is not a regular file" --usb-disk "$PEER_D/fifo"
fi
check_peer_disks "an empty --usb-disk-ro" 3 "positive multiple of 512" --usb-disk-ro "$PEER_D/empty.img"
check_peer_disks "a --usb-disk of 1000 bytes" 3 "positive multiple of 512" --usb-disk "$PEER_D/odd.img"
check_peer_disks "one file given twice" 2 "is given already, as --data-disk" --data-disk "$PEER_D/data.img" --usb-disk-ro "$PEER_D/data.img"
check_peer_disks "one file under two names" 2 "is given already, as --data-disk" --data-disk "$PEER_D/data.img" --usb-disk "$PEER_D/data-again.img"
check_peer_disks "a link to the disc's file" 2 "is given already, as --disc" --disc "$PEER_D/disc.img" --usb-disk-ro "$PEER_D/disc-link.iso"
check_peer_disks "the main disk's file again" 2 "is given already, as --disk" --data-disk "$PEER_D/main.img"
out=$("$BIN" serve --mode target --state-dir "$PEER_T" --name t --disk "$PEER_T/d.img" --control-stdin --net-fd 3 --mac 02:33:00:00:00:02 3<"$0" 2>&1); rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF 'is not a datagram socket'; then pass "serve --mode target: a file as --net-fd is a usage error (exit 2)"; else fail "serve --mode target: a file as --net-fd (exit $rc): $out"; fi
check_peer_bad "--image-dir" "--image-dir is not available" --image-dir "$IMAGE_DIR"
out=$("$BIN" serve --mode target --state-dir "$PEER_T" --name t --disk "$PEER_T/d.img" 2>&1); rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF 'needs --control-stdin'; then pass "serve --mode target without --control-stdin is a usage error (exit 2)"; else fail "serve --mode target without --control-stdin (exit $rc): $out"; fi
out=$("$BIN" serve --mode target --state-dir "$PEER_T" --name t --control-stdin 2>&1); rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF 'missing required option --disk'; then pass "serve --mode target without --disk is a usage error (exit 2)"; else fail "serve --mode target without --disk (exit $rc): $out"; fi
out=$("$BIN" serve --image-dir "$IMAGE_DIR" --state-dir "$PEER_T" --name t --no-repo --disk "$PEER_T/d.img" 2>&1); rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF -- '--disk is only for --mode target'; then pass "serve env mode with --disk is a usage error (exit 2)"; else fail "serve env mode with --disk (exit $rc): $out"; fi
out=$("$BIN" serve --image-dir "$IMAGE_DIR" --state-dir "$PEER_T" --name t --no-repo --net-fd 3 2>&1); rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF -- '--net-fd is only for --mode target and --mode runner'; then pass "serve env mode with --net-fd is a usage error (exit 2)"; else fail "serve env mode with --net-fd (exit $rc): $out"; fi
out=$("$BIN" serve --mode runner --image-dir "$IMAGE_DIR" --state-dir "$PEER_T" --name t --no-repo --net-fd 3 2>&1); rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF -- '--net-fd and --mac go together'; then pass "serve --mode runner: --net-fd alone"; else fail "serve --mode runner: --net-fd alone: rc=$rc $out"; fi
out=$("$BIN" serve --mode runner --image-dir "$IMAGE_DIR" --state-dir "$PEER_T" --name t --no-repo --net-fd 9 --mac 02:33:00:00:00:02 2>&1); rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -qF 'is not a datagram socket'; then pass "serve --mode runner: a closed --net-fd"; else fail "serve --mode runner: a closed --net-fd: rc=$rc $out"; fi


# MARK: - Summary

printf '\nVM helper tests: %d passed, %d failed, %d skipped\n' "$PASS" "$FAIL" "$SKIP"
if [ "$FAIL" -ne 0 ]; then
  exit 1
fi
exit 0
