# What the pre-push hook and tools/e2e/nightly.sh share: where the pass
# records are, what they mean, and how one is written and read. Sourced;
# needs REPO (the checkout) and PREFIX (the start of every line said).
#
# Two records, both under <git dir>/sysemble:
#   e2e-pass       the fingerprint of the inputs the smoke tier last passed on
#   e2e-full-pass  one line "<epoch seconds> <commit>" for each pass of the
#                  full suite, the newest last

log() {
  printf '%s %s\n' "$PREFIX" "$*"
}

prefix_lines() {
  sed "s/^/$PREFIX /"
}

# The development machine keeps the Rust toolchain outside the checkout in
# ../.tools (the same layout tests/acceptance/run.sh uses). Use it when cargo is
# not already on PATH so a build works from a stock shell.
if ! command -v cargo >/dev/null 2>&1; then
  project_cargo_home="$REPO/../.tools/cargo"
  project_rustup_home="$REPO/../.tools/rustup"
  if [ -x "$project_cargo_home/bin/cargo" ] && [ -d "$project_rustup_home" ]; then
    export CARGO_HOME="$project_cargo_home"
    export RUSTUP_HOME="$project_rustup_home"
    PATH="$project_cargo_home/bin:$PATH"
    export PATH
  fi
fi

# Inputs to the fingerprint. Everything is read from the commit except the
# image manifest, whose disk.sha256 is read from the worktree (the build output
# directory is gitignored).
FP_PATHS=(
  "crates/"
  "engine/vm/macos/"
  "engine/vm/guest/"
  "engine/vm/image/"
  "spec/env.schema.json"
  "tools/e2e/"
  "examples/env-basic/"
  "Cargo.toml"
  "Cargo.lock"
)

sha256_stream() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 | awk '{print $1}'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum | awk '{print $1}'
  else
    openssl dgst -sha256 | awk '{print $NF}'
  fi
}

image_disk_sha() {
  manifest="$REPO/engine/vm/image/build/sysemble-vm.json"
  if [ ! -f "$manifest" ]; then
    printf 'no-image\n'
    return 0
  fi

  value=""
  if command -v jq >/dev/null 2>&1; then
    value=$(jq -r '(.disk.sha256 // empty)' "$manifest" 2>/dev/null) || value=""
  elif command -v python3 >/dev/null 2>&1; then
    value=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); v=d.get("disk", {}).get("sha256"); print(v if isinstance(v, str) else "")' "$manifest" 2>/dev/null) || value=""
  else
    value=$(sed -n 's/.*"sha256"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$manifest" 2>/dev/null | head -n 1)
  fi

  if [ -z "$value" ]; then
    printf 'no-image\n'
  else
    printf '%s\n' "$value"
  fi
}

fingerprint() { # commit
  tree=$(git -C "$REPO" ls-tree -r "$1" -- "${FP_PATHS[@]}" 2>/dev/null) || {
    printf '%s ERROR: cannot read %s with git ls-tree\n' "$PREFIX" "$1" >&2
    return 1
  }
  {
    printf '%s\n' "$tree"
    printf 'image-disk-sha256 %s\n' "$(image_disk_sha)"
  } | sha256_stream
}

inputs_dirty() { # does the worktree differ from HEAD in the fingerprinted paths?
  [ -n "$(git -C "$REPO" status --porcelain -uall -- "${FP_PATHS[@]}" 2>/dev/null)" ]
}

GIT_DIR=$(git -C "$REPO" rev-parse --git-dir 2>/dev/null) || {
  log "ERROR: not a git work tree: $REPO"
  exit 1
}
case "$GIT_DIR" in
  /*) ;;
  *) GIT_DIR="$REPO/$GIT_DIR" ;;
esac
STATE_DIR="$GIT_DIR/sysemble"
PASS_FILE="$STATE_DIR/e2e-pass"
FULL_PASS_FILE="$STATE_DIR/e2e-full-pass"

host_unsuitable() { # why this host cannot run the suite; empty when it can
  if [ "$(uname -s)" != "Darwin" ]; then
    printf 'host is %s, not macOS' "$(uname -s)"
  elif [ "$(uname -m)" != "arm64" ]; then
    printf 'host is %s, not Apple Silicon' "$(uname -m)"
  elif ! command -v cargo >/dev/null 2>&1; then
    printf 'cargo was not found on PATH'
  elif ! command -v swift >/dev/null 2>&1; then
    printf 'swift was not found on PATH'
  fi
}

# On macOS, keep the machine awake while the caller runs: caffeinate follows
# the caller's pid (-w $$) and leaves with it. Elsewhere, or without
# caffeinate, do nothing. SYSEMBLE_E2E_CAFFEINATE names a stand-in; an empty
# value disables it. The caller ends it with stop_awake.
CAFFEINATE_PID=""
keep_awake() {
  CAFFEINATE="${SYSEMBLE_E2E_CAFFEINATE-caffeinate}"
  if [ -n "$CAFFEINATE" ] && [ "$(uname -s)" = "Darwin" ] && command -v "$CAFFEINATE" >/dev/null 2>&1; then
    "$CAFFEINATE" -is -w $$ &
    CAFFEINATE_PID=$!
    log "keeping the machine awake while the build and the real-VM test run: $CAFFEINATE -is -w $$"
  fi
}
stop_awake() {
  if [ -n "${CAFFEINATE_PID:-}" ]; then
    kill "$CAFFEINATE_PID" 2>/dev/null || true
    wait "$CAFFEINATE_PID" 2>/dev/null || true
  fi
}

build_inputs() { # log file
  if [ -n "${SYSEMBLE_E2E_BUILD_CMD:-}" ]; then
    ( cd "$REPO" && bash -c "$SYSEMBLE_E2E_BUILD_CMD" ) >"$1" 2>&1
  else
    ( cd "$REPO" && cargo build -p sysemble-cli && bash engine/vm/macos/build.sh ) >"$1" 2>&1
  fi
}

write_smoke_pass() { # fingerprint
  mkdir -p "$STATE_DIR" 2>/dev/null || return 1
  if printf '%s\n' "$1" >"$PASS_FILE.tmp.$$" 2>/dev/null && mv "$PASS_FILE.tmp.$$" "$PASS_FILE" 2>/dev/null; then
    return 0
  fi
  rm -f "$PASS_FILE.tmp.$$" 2>/dev/null
  return 1
}

write_full_pass() { # commit; the last 20 passes are kept
  mkdir -p "$STATE_DIR" 2>/dev/null || return 1
  if { [ ! -f "$FULL_PASS_FILE" ] || tail -n 19 "$FULL_PASS_FILE"
       printf '%s %s\n' "$(date +%s)" "$1"; } >"$FULL_PASS_FILE.tmp.$$" 2>/dev/null \
    && mv "$FULL_PASS_FILE.tmp.$$" "$FULL_PASS_FILE" 2>/dev/null; then
    return 0
  fi
  rm -f "$FULL_PASS_FILE.tmp.$$" 2>/dev/null
  return 1
}

# How many hours a pass of the full suite counts: SYSEMBLE_E2E_FULL_MAX_HOURS,
# a whole number from 1 to 9999, else 24.
full_max_hours() {
  case "${SYSEMBLE_E2E_FULL_MAX_HOURS:-24}" in
    0* | *[!0-9]* | ?????*)
      log "WARNING: SYSEMBLE_E2E_FULL_MAX_HOURS=$SYSEMBLE_E2E_FULL_MAX_HOURS is not a whole number from 1 to 9999; using 24" >&2
      printf '24\n'
      ;;
    *) printf '%s\n' "${SYSEMBLE_E2E_FULL_MAX_HOURS:-24}" ;;
  esac
}

# Why no recorded full pass covers the commit; empty when one does: not older
# than the limit (nor from the future), for the commit or an ancestor of it.
full_pass_missing() { # commit hours
  if [ ! -s "$FULL_PASS_FILE" ]; then
    printf 'no pass of the full suite is recorded'
    return 0
  fi
  now=$(date +%s)
  why=""
  while read -r at commit; do
    case "$at" in '' | 0* | *[!0-9]*) continue ;; esac
    case "$commit" in '' | *[!0-9a-f]*) continue ;; esac
    age=$((now - at))
    if [ "$age" -lt 0 ] || [ "$age" -gt $(($2 * 3600)) ]; then
      why="the full suite last passed $((age / 3600)) h ago on $(printf '%.12s' "$commit"), the limit is $2 h"
    elif git -C "$REPO" merge-base --is-ancestor "$commit" "$1" 2>/dev/null; then
      return 0
    else
      why="the full suite passed on $(printf '%.12s' "$commit"), which is not an ancestor of $(printf '%.12s' "$1")"
    fi
  done <"$FULL_PASS_FILE"
  printf '%s' "${why:-no pass of the full suite is recorded}"
}
