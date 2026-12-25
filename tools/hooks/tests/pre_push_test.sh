#!/usr/bin/env bash
# Tests for tools/hooks/pre-push and tools/hooks/install.sh.
#
# Builds throw-away repositories under /tmp, installs the hook there, pushes to
# a local bare remote and replaces the build/e2e commands with fake scripts.
# It never starts a virtual machine and never touches the real repository's git
# configuration or hooks directory.

set -u
set -o pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd -P) || exit 2
SRC=$(cd "$SCRIPT_DIR/../../.." && pwd -P) || exit 2
TEST_ROOT=$(mktemp -d /tmp/sysemble-pre-push-test.XXXXXX) || exit 2
WORK="$TEST_ROOT/work"
REMOTE="$TEST_ROOT/remote.git"
COUNTERS="$TEST_ROOT/counters"
PUSH_LOG="$TEST_ROOT/push.log"
INSTALL_LOG="$TEST_ROOT/install.log"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf 'PASS  %s\n' "$*"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL  %s\n' "$*"
}

expect_eq() { # description expected actual
  if [ "$2" = "$3" ]; then
    pass "$1"
  else
    fail "$1 (expected [$2], got [$3])"
  fi
}

expect_ne() { # description unexpected actual
  if [ "$2" != "$3" ]; then
    pass "$1"
  else
    fail "$1 (both [$2])"
  fi
}

expect_ok() { # description command...
  desc=$1
  shift
  if "$@"; then
    pass "$desc"
  else
    fail "$desc"
  fi
}

cleanup() {
  rc=$?
  trap - EXIT
  if [ "$FAIL" -eq 0 ]; then
    rm -rf "$TEST_ROOT"
  else
    printf '\nkept test tree for inspection: %s\n' "$TEST_ROOT"
  fi
  exit "$rc"
}
trap cleanup EXIT

for file in pre-push install.sh; do
  if [ ! -f "$SRC/tools/hooks/$file" ]; then
    printf 'ERROR: missing %s\n' "$SRC/tools/hooks/$file" >&2
    exit 2
  fi
done

if ! command -v git >/dev/null 2>&1; then
  printf 'ERROR: git is required\n' >&2
  exit 2
fi

mkdir -p "$COUNTERS"
: >"$COUNTERS/build.calls"
: >"$COUNTERS/e2e.calls"
BUILD_CALLS="$COUNTERS/build.calls"
E2E_CALLS="$COUNTERS/e2e.calls"

# The hook refuses to run without cargo/swift. The test never invokes them
# (both commands are overridden), so put harmless stubs first on PATH.
mkdir -p "$TEST_ROOT/bin"
printf '#!/bin/sh\nexit 0\n' >"$TEST_ROOT/bin/cargo"
printf '#!/bin/sh\nexit 0\n' >"$TEST_ROOT/bin/swift"
chmod +x "$TEST_ROOT/bin/cargo" "$TEST_ROOT/bin/swift"
export PATH="$TEST_ROOT/bin:$PATH"

FAKE_BUILD="$TEST_ROOT/fake-build.sh"
FAKE_E2E="$TEST_ROOT/fake-e2e.sh"
cat >"$FAKE_BUILD" <<'EOF'
#!/usr/bin/env bash
if [ "${FAKE_BUILD_WAITS_FOR_CAFFEINATE:-0}" = 1 ]; then
  n=0
  while [ "$n" -lt 500 ]; do
    if [ -s "$FAKE_CAFFEINATE_CALLS" ] && [ -s "$FAKE_CAFFEINATE_PID_FILE" ] && [ -s "$FAKE_CAFFEINATE_PPID_FILE" ]; then
      break
    fi
    sleep 0.01
    n=$((n + 1))
  done
fi
printf 'build\n' >>"$FAKE_COUNTER_DIR/build.calls"
case "${FAKE_BUILD_MODE:-pass}" in
  fail)
    printf 'fake build: forced failure\n' >&2
    exit 1
    ;;
  *)
    printf 'fake build: ok\n'
    exit 0
    ;;
esac
EOF
cat >"$FAKE_E2E" <<'EOF'
#!/usr/bin/env bash
printf 'e2e\n' >>"$FAKE_COUNTER_DIR/e2e.calls"
case "${FAKE_E2E_MODE:-pass}" in
  fail)
    printf 'fake e2e: forced failure\n' >&2
    exit 1
    ;;
  skip)
    printf 'SKIP fake host cannot run Virtualization.framework\n'
    exit 0
    ;;
  *)
    printf 'fake e2e: ok\n'
    exit 0
    ;;
esac
EOF
chmod +x "$FAKE_BUILD" "$FAKE_E2E"

calls() {
  wc -l <"$1" | tr -d ' '
}

put() {
  path=$1
  content=${2:-placeholder}
  mkdir -p "$(dirname "$WORK/$path")"
  printf '%s\n' "$content" >"$WORK/$path"
}

commit_file() {
  path=$1
  content=$2
  mkdir -p "$(dirname "$WORK/$path")"
  printf '%s\n' "$content" >>"$WORK/$path"
  git -C "$WORK" add -A
  git -C "$WORK" commit -qm "test: $path"
}

run_git_push() {
  : >"$PUSH_LOG"
  ( cd "$WORK" && git push "$@" ) >>"$PUSH_LOG" 2>&1
}

remote_main() {
  git --git-dir="$REMOTE" rev-parse --verify refs/heads/main 2>/dev/null || printf 'none\n'
}

local_head() {
  git -C "$WORK" rev-parse HEAD
}

record_file() {
  printf '%s/.git/sysemble/e2e-pass' "$WORK"
}

record_value() {
  if [ -f "$(record_file)" ]; then
    cat "$(record_file)"
  fi
}

# ---------------------------------------------------------------------------
# Temporary repository, remote and fake tooling
# ---------------------------------------------------------------------------

git init -q "$WORK" || exit 2
git -C "$WORK" symbolic-ref HEAD refs/heads/main
git -C "$WORK" config user.name "Sysemble Hook Test"
git -C "$WORK" config user.email "hook-test@example.invalid"
git init -q --bare "$REMOTE" || exit 2
git -C "$WORK" remote add origin "$REMOTE"

for path in \
  crates/placeholder.txt \
  engine/vm/macos/placeholder.txt \
  engine/vm/guest/placeholder.txt \
  engine/vm/image/placeholder.txt \
  spec/env.schema.json \
  tools/e2e/placeholder.txt \
  examples/env-basic/placeholder.txt \
  Cargo.toml \
  Cargo.lock \
  docs/x.md \
  .gitignore; do
  case "$path" in
    .gitignore) put "$path" "/engine/vm/image/build/" ;;
    Cargo.toml) put "$path" "# placeholder" ;;
    Cargo.lock) put "$path" "# placeholder" ;;
    *) put "$path" "placeholder" ;;
  esac
done

mkdir -p "$WORK/tools/hooks"
cp "$SRC/tools/hooks/pre-push" "$WORK/tools/hooks/pre-push"
cp "$SRC/tools/hooks/install.sh" "$WORK/tools/hooks/install.sh"
cp "$SRC/tools/hooks/e2e_common.sh" "$WORK/tools/hooks/e2e_common.sh"
cp "$SRC/tools/e2e/nightly.sh" "$WORK/tools/e2e/nightly.sh"
chmod +x "$WORK/tools/hooks/pre-push" "$WORK/tools/hooks/install.sh"

mkdir -p "$WORK/engine/vm/image/build"
cat >"$WORK/engine/vm/image/build/sysemble-vm.json" <<'JSON'
{"disk":{"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}
JSON

git -C "$WORK" add -A
git -C "$WORK" commit -qm "initial"

# Sections 1 to 15 are about the smoke tier: the full suite passed just now on
# the first commit, an ancestor of all that follow. Section 16 is about that
# second record.
full_record_file() {
  printf '%s/.git/sysemble/e2e-full-pass' "$WORK"
}
set_full_record() { # hours-ago commit
  mkdir -p "$WORK/.git/sysemble"
  printf '%s %s\n' "$(($(date +%s) - $1 * 3600))" "$2" >"$(full_record_file)"
}
set_full_record 0 "$(git -C "$WORK" rev-parse HEAD)"
unset SYSEMBLE_E2E_FULL_MAX_HOURS SYSEMBLE_E2E_FULL_CMD

export FAKE_COUNTER_DIR="$COUNTERS"
export SYSEMBLE_E2E_CMD="bash '$FAKE_E2E'"
export SYSEMBLE_E2E_BUILD_CMD="bash '$FAKE_BUILD'"
export FAKE_BUILD_MODE=pass
export FAKE_E2E_MODE=pass
unset SYSEMBLE_E2E
export GIT_TERMINAL_PROMPT=0

printf '=== sysemble pre-push hook tests ===\n'
printf 'test tree: %s\n\n' "$TEST_ROOT"

if bash "$WORK/tools/hooks/install.sh" >"$INSTALL_LOG" 2>&1; then
  pass "setup: install.sh installed the hook in the temporary repository"
else
  fail "setup: install.sh failed"
fi
expect_ok "setup: .git/hooks/pre-push exists and is executable" test -x "$WORK/.git/hooks/pre-push"

# ---------------------------------------------------------------------------
# 1. First push: build and e2e run once, pass record written.
# ---------------------------------------------------------------------------

printf '\n--- 1. first push ---\n'
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
if run_git_push origin main; then
  pass "1: first push succeeded"
else
  fail "1: first push failed"
fi
expect_eq "1: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "1: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_ok "1: pass record written" test -s "$(record_file)"
expect_eq "1: remote main matches local HEAD" "$(local_head)" "$(remote_main)"
RECORD1=$(record_value)

# ---------------------------------------------------------------------------
# 2. Same tree, different branch name: both are skipped.
# ---------------------------------------------------------------------------

printf '\n--- 2. same inputs, new branch name ---\n'
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin main:second; then
  pass "2: push of another branch name succeeded"
else
  fail "2: push of another branch name failed"
fi
expect_eq "2: build was skipped" "$b" "$(calls "$BUILD_CALLS")"
expect_eq "2: e2e was skipped" "$e" "$(calls "$E2E_CALLS")"
expect_eq "2: pass record unchanged" "$record_before" "$(record_value)"

# ---------------------------------------------------------------------------
# 3. Docs-only change: both are skipped.
# ---------------------------------------------------------------------------

printf '\n--- 3. docs-only change ---\n'
commit_file docs/x.md "docs-only change"
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin main; then
  pass "3: docs-only push succeeded"
else
  fail "3: docs-only push failed"
fi
expect_eq "3: build was skipped" "$b" "$(calls "$BUILD_CALLS")"
expect_eq "3: e2e was skipped" "$e" "$(calls "$E2E_CALLS")"
expect_eq "3: pass record unchanged" "$record_before" "$(record_value)"

# ---------------------------------------------------------------------------
# 4. crates/ change: build and e2e run, record updates.
# ---------------------------------------------------------------------------

printf '\n--- 4. crates/ change ---\n'
commit_file crates/placeholder.txt "crates change"
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin main; then
  pass "4: crates push succeeded"
else
  fail "4: crates push failed"
fi
expect_eq "4: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "4: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_ne "4: pass record updated" "$record_before" "$(record_value)"
expect_eq "4: remote main matches local HEAD" "$(local_head)" "$(remote_main)"
RECORD4=$(record_value)

# ---------------------------------------------------------------------------
# 5. e2e failure blocks the push and leaves the record alone.
# ---------------------------------------------------------------------------

printf '\n--- 5. e2e failure ---\n'
commit_file Cargo.lock "lock change before e2e failure"
export FAKE_E2E_MODE=fail
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
remote_before=$(remote_main)
record_before=$(record_value)
if run_git_push origin main; then
  fail "5: push was not blocked by e2e failure"
else
  pass "5: push blocked by e2e failure"
fi
expect_eq "5: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "5: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "5: remote main did not move" "$remote_before" "$(remote_main)"
expect_eq "5: pass record unchanged" "$record_before" "$(record_value)"
unset FAKE_E2E_MODE

# ---------------------------------------------------------------------------
# 6. Fix the e2e result: the same commit now pushes and updates the record.
# ---------------------------------------------------------------------------

printf '\n--- 6. e2e fixed ---\n'
export FAKE_E2E_MODE=pass
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin main; then
  pass "6: retry push succeeded"
else
  fail "6: retry push failed"
fi
expect_eq "6: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "6: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_ne "6: pass record updated" "$record_before" "$(record_value)"
expect_eq "6: remote main matches local HEAD" "$(local_head)" "$(remote_main)"
RECORD6=$(record_value)
unset FAKE_E2E_MODE

# ---------------------------------------------------------------------------
# 7. e2e SKIP: push succeeds, record is not written, next push runs again.
# ---------------------------------------------------------------------------

printf '\n--- 7. e2e SKIP ---\n'
commit_file Cargo.toml "toml change before skip"
export FAKE_E2E_MODE=skip
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin main; then
  pass "7: SKIP push succeeded"
else
  fail "7: SKIP push failed"
fi
expect_eq "7: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "7: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "7: pass record not written" "$record_before" "$(record_value)"
expect_ok "7: SKIP appeared in the hook output" grep -q 'SKIP' "$PUSH_LOG"

b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
if run_git_push origin main:skip-again; then
  pass "7: second SKIP push succeeded"
else
  fail "7: second SKIP push failed"
fi
expect_eq "7: second push ran the build again" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "7: second push ran e2e again" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "7: pass record still not written" "$record_before" "$(record_value)"
unset FAKE_E2E_MODE

# ---------------------------------------------------------------------------
# 8. Build failure blocks the push before e2e runs.
# ---------------------------------------------------------------------------

printf '\n--- 8. build failure ---\n'
commit_file crates/placeholder.txt "crates change before build failure"
export FAKE_BUILD_MODE=fail
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
remote_before=$(remote_main)
record_before=$(record_value)
if run_git_push origin main; then
  fail "8: push was not blocked by build failure"
else
  pass "8: push blocked by build failure"
fi
expect_eq "8: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "8: e2e not called" "$e" "$(calls "$E2E_CALLS")"
expect_eq "8: remote main did not move" "$remote_before" "$(remote_main)"
expect_eq "8: pass record unchanged" "$record_before" "$(record_value)"
unset FAKE_BUILD_MODE

# ---------------------------------------------------------------------------
# 9. SYSEMBLE_E2E=skip bypasses the test and does not record.
# ---------------------------------------------------------------------------

printf '\n--- 9. SYSEMBLE_E2E=skip ---\n'
export SYSEMBLE_E2E=skip
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin main; then
  pass "9: skip push succeeded"
else
  fail "9: skip push failed"
fi
expect_eq "9: build not called" "$b" "$(calls "$BUILD_CALLS")"
expect_eq "9: e2e not called" "$e" "$(calls "$E2E_CALLS")"
expect_eq "9: pass record not written" "$record_before" "$(record_value)"
expect_eq "9: remote main matches local HEAD" "$(local_head)" "$(remote_main)"
expect_ok "9: skip reason appeared in the hook output" grep -q 'SYSEMBLE_E2E=skip' "$PUSH_LOG"
unset SYSEMBLE_E2E

# ---------------------------------------------------------------------------
# 10. SYSEMBLE_E2E=force ignores a matching record.
# ---------------------------------------------------------------------------

printf '\n--- 10. SYSEMBLE_E2E=force ---\n'
export SYSEMBLE_E2E=force
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
if run_git_push origin main:force-a; then
  pass "10: first force push (record setup) succeeded"
else
  fail "10: first force push (record setup) failed"
fi
expect_eq "10: build called once for the setup" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "10: e2e called once for the setup" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_ok "10: pass record written by the setup" test -s "$(record_file)"
RECORD10=$(record_value)
expect_ne "10: setup record differs from the old record" "$RECORD10" "$RECORD6"

b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
if run_git_push origin main:force-b; then
  pass "10: force push with an unchanged fingerprint succeeded"
else
  fail "10: force push with an unchanged fingerprint failed"
fi
expect_eq "10: build ran despite the matching record" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "10: e2e ran despite the matching record" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "10: pass record unchanged" "$RECORD10" "$(record_value)"
unset SYSEMBLE_E2E

# ---------------------------------------------------------------------------
# 11. Dirty fingerprinted path: run, warn, do not record.
# ---------------------------------------------------------------------------

printf '\n--- 11. uncommitted change in a fingerprinted path ---\n'
commit_file Cargo.lock "lock change before dirty test"
printf 'dirty worktree\n' >>"$WORK/crates/placeholder.txt"
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin main; then
  pass "11: dirty-worktree push succeeded"
else
  fail "11: dirty-worktree push failed"
fi
expect_eq "11: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "11: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "11: pass record not written" "$record_before" "$(record_value)"
expect_ok "11: dirty-worktree warning appeared" grep -q 'uncommitted changes' "$PUSH_LOG"

git -C "$WORK" checkout -- crates/placeholder.txt
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
if run_git_push origin main:clean-record; then
  pass "11: clean follow-up push rewrote the record"
else
  fail "11: clean follow-up push failed"
fi
expect_eq "11: clean follow-up build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "11: clean follow-up e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_ne "11: clean follow-up record differs from the dirty-test record" "$RECORD10" "$(record_value)"
RECORD11=$(record_value)

# ---------------------------------------------------------------------------
# 12. Delete-only push: no build, no e2e.
# ---------------------------------------------------------------------------

printf '\n--- 12. delete-only push ---\n'
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
record_before=$(record_value)
if run_git_push origin --delete second; then
  pass "12: delete-only push succeeded"
else
  fail "12: delete-only push failed"
fi
expect_eq "12: build not called" "$b" "$(calls "$BUILD_CALLS")"
expect_eq "12: e2e not called" "$e" "$(calls "$E2E_CALLS")"
expect_eq "12: pass record unchanged" "$record_before" "$(record_value)"
expect_ok "12: delete-only reason appeared in the hook output" grep -q 'delete-only' "$PUSH_LOG"

# ---------------------------------------------------------------------------
# 13. Image manifest disk.sha256 change alone triggers a run.
# ---------------------------------------------------------------------------

printf '\n--- 13. image manifest disk.sha256 change ---\n'
record_before=$(record_value)
cat >"$WORK/engine/vm/image/build/sysemble-vm.json" <<'JSON'
{"disk":{"sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}
JSON
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
if run_git_push origin main:manifest-change; then
  pass "13: manifest push succeeded"
else
  fail "13: manifest push failed"
fi
expect_eq "13: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "13: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_ne "13: pass record updated by the manifest change" "$record_before" "$(record_value)"
expect_eq "13: remote manifest branch exists" "$(git --git-dir="$REMOTE" rev-parse --verify refs/heads/manifest-change)" "$(local_head)"

# ---------------------------------------------------------------------------
# 14. install.sh: fresh install, foreign hook refusal, --force, --uninstall.
# ---------------------------------------------------------------------------

printf '\n--- 14. install.sh ---\n'
INSTALL_WORK="$TEST_ROOT/install-work"
git init -q "$INSTALL_WORK" || exit 2
git -C "$INSTALL_WORK" symbolic-ref HEAD refs/heads/main
mkdir -p "$INSTALL_WORK/tools/hooks"
cp "$SRC/tools/hooks/pre-push" "$INSTALL_WORK/tools/hooks/pre-push"
cp "$SRC/tools/hooks/install.sh" "$INSTALL_WORK/tools/hooks/install.sh"
chmod +x "$INSTALL_WORK/tools/hooks/pre-push" "$INSTALL_WORK/tools/hooks/install.sh"
INSTALL_HOOK="$INSTALL_WORK/.git/hooks/pre-push"

if bash "$INSTALL_WORK/tools/hooks/install.sh" >"$INSTALL_LOG" 2>&1; then
  pass "14: fresh install succeeded"
else
  fail "14: fresh install failed"
fi
expect_ok "14: fresh install wrote an executable hook" test -x "$INSTALL_HOOK"
expect_ok "14: installed hook has the forwarder marker" grep -Fq 'sysemble pre-push forwarder' "$INSTALL_HOOK"
expect_ok "14: installed hook forwards to tools/hooks/pre-push" grep -Fq 'tools/hooks/pre-push' "$INSTALL_HOOK"
expect_eq "14: core.hooksPath untouched" "" "$(git -C "$INSTALL_WORK" config --get core.hooksPath 2>/dev/null || true)"

printf '#!/bin/sh\nprintf "foreign hook\\n"\n' >"$INSTALL_HOOK"
chmod 755 "$INSTALL_HOOK"
FOREIGN_BEFORE=$(cat "$INSTALL_HOOK")
if bash "$INSTALL_WORK/tools/hooks/install.sh" >"$INSTALL_LOG" 2>&1; then
  fail "14: install.sh replaced a foreign hook without --force"
else
  pass "14: install.sh refused to replace a foreign hook"
fi
expect_eq "14: foreign hook left intact" "$FOREIGN_BEFORE" "$(cat "$INSTALL_HOOK")"

if bash "$INSTALL_WORK/tools/hooks/install.sh" --force >"$INSTALL_LOG" 2>&1; then
  pass "14: --force overwrote the foreign hook"
else
  fail "14: --force failed"
fi
expect_ok "14: --force installed the forwarder" grep -Fq 'sysemble pre-push forwarder' "$INSTALL_HOOK"

if bash "$INSTALL_WORK/tools/hooks/install.sh" --uninstall >"$INSTALL_LOG" 2>&1; then
  pass "14: --uninstall removed its own hook"
else
  fail "14: --uninstall failed"
fi
expect_ok "14: hook removed by --uninstall" test ! -e "$INSTALL_HOOK"

printf '#!/bin/sh\nprintf "foreign hook\\n"\n' >"$INSTALL_HOOK"
chmod 755 "$INSTALL_HOOK"
if bash "$INSTALL_WORK/tools/hooks/install.sh" --uninstall >"$INSTALL_LOG" 2>&1; then
  fail "14: --uninstall removed a foreign hook"
else
  pass "14: --uninstall refused to remove a foreign hook"
fi
expect_ok "14: foreign hook still present after refused uninstall" test -e "$INSTALL_HOOK"

# ---------------------------------------------------------------------------
# 15. caffeinate: a run path starts it once for the hook's pid; the skip paths
#     and an empty override do not start it; it does not outlive the hook.
# ---------------------------------------------------------------------------

printf '\n--- 15. caffeinate ---\n'
CAFFEINATE_CALLS="$COUNTERS/caffeinate.calls"
: >"$CAFFEINATE_CALLS"
FAKE_CAFFEINATE="$TEST_ROOT/fake-caffeinate.sh"
CAFFEINATE_PID_FILE="$TEST_ROOT/caffeinate.pid"
CAFFEINATE_PPID_FILE="$TEST_ROOT/caffeinate.ppid"
export FAKE_CAFFEINATE_CALLS="$CAFFEINATE_CALLS"
export FAKE_CAFFEINATE_PID_FILE="$CAFFEINATE_PID_FILE"
export FAKE_CAFFEINATE_PPID_FILE="$CAFFEINATE_PPID_FILE"
cat >"$FAKE_CAFFEINATE" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$FAKE_CAFFEINATE_CALLS"
printf '%s\n' "$$" >"$FAKE_CAFFEINATE_PID_FILE"
printf '%s\n' "$PPID" >"$FAKE_CAFFEINATE_PPID_FILE"
exec sleep 300
EOF
chmod +x "$FAKE_CAFFEINATE"

# A stand-in for uname lets a push take the host-unsuitable skip path.
# Without FAKE_UNAME it asks the real uname.
cat >"$TEST_ROOT/bin/uname" <<'EOF'
#!/bin/sh
if [ -n "${FAKE_UNAME:-}" ]; then
  printf '%s\n' "$FAKE_UNAME"
else
  exec /usr/bin/uname "$@"
fi
EOF
chmod +x "$TEST_ROOT/bin/uname"

export SYSEMBLE_E2E_CAFFEINATE="$FAKE_CAFFEINATE"

printf '\n--- 15a. caffeinate on a run path ---\n'
commit_file Cargo.lock "lock change before caffeinate run"
# The fake build waits until the background stand-in has written its
# record; the hook starts it and the instant fake build begins at once.
export FAKE_BUILD_WAITS_FOR_CAFFEINATE=1
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
c=$(calls "$CAFFEINATE_CALLS")
if run_git_push origin main:caffeinate-run; then
  pass "15a: push that runs the real-VM check succeeded"
else
  fail "15a: push that runs the real-VM check failed"
fi
expect_eq "15a: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "15a: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "15a: caffeinate called once" "$((c + 1))" "$(calls "$CAFFEINATE_CALLS")"
CAFF_ARG=$(sed -n '1p' "$CAFFEINATE_CALLS")
CAFF_PPID=$(cat "$CAFFEINATE_PPID_FILE" 2>/dev/null || true)
set -- $CAFF_ARG
if [ "$#" -eq 3 ] && [ "$1" = "-is" ] && [ "$2" = "-w" ] && [ "$3" = "$CAFF_PPID" ]; then
  pass "15a: caffeinate got exactly -is -w <the hook's pid> ($CAFF_PPID)"
else
  fail "15a: caffeinate args [$CAFF_ARG], hook pid [$CAFF_PPID]"
fi
expect_ok "15a: the hook logged that it keeps the machine awake" grep -q 'keeping the machine awake' "$PUSH_LOG"
CAFF_PID=$(cat "$CAFFEINATE_PID_FILE" 2>/dev/null || true)
if [ -n "$CAFF_PID" ] && ! kill -0 "$CAFF_PID" 2>/dev/null; then
  pass "15d: no caffeinate stand-in is left after the hook"
else
  fail "15d: caffeinate stand-in still running (pid [$CAFF_PID])"
fi
unset FAKE_BUILD_WAITS_FOR_CAFFEINATE

printf '\n--- 15b. skip paths do not start caffeinate ---\n'
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
c=$(calls "$CAFFEINATE_CALLS")
export SYSEMBLE_E2E=skip
if run_git_push origin main:caffeinate-e2e-skip; then
  pass "15b: SYSEMBLE_E2E=skip push succeeded"
else
  fail "15b: SYSEMBLE_E2E=skip push failed"
fi
unset SYSEMBLE_E2E
expect_eq "15b: SYSEMBLE_E2E=skip did not build" "$b" "$(calls "$BUILD_CALLS")"
expect_eq "15b: SYSEMBLE_E2E=skip did not run e2e" "$e" "$(calls "$E2E_CALLS")"
expect_eq "15b: SYSEMBLE_E2E=skip did not start caffeinate" "$c" "$(calls "$CAFFEINATE_CALLS")"

b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
c=$(calls "$CAFFEINATE_CALLS")
if run_git_push origin main:caffeinate-cached-skip; then
  pass "15b: fingerprint-skip push succeeded"
else
  fail "15b: fingerprint-skip push failed"
fi
expect_ok "15b: the fingerprint-unchanged skip path was taken" grep -q 'fingerprint unchanged since last pass' "$PUSH_LOG"
expect_eq "15b: fingerprint skip did not build" "$b" "$(calls "$BUILD_CALLS")"
expect_eq "15b: fingerprint skip did not run e2e" "$e" "$(calls "$E2E_CALLS")"
expect_eq "15b: fingerprint skip did not start caffeinate" "$c" "$(calls "$CAFFEINATE_CALLS")"

commit_file Cargo.toml "toml change before host skip"
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
c=$(calls "$CAFFEINATE_CALLS")
export FAKE_UNAME=Linux
if run_git_push origin main:caffeinate-host-skip; then
  pass "15b: host-unsuitable push succeeded"
else
  fail "15b: host-unsuitable push failed"
fi
unset FAKE_UNAME
expect_ok "15b: the host-unsuitable skip path was taken" grep -q 'host is Linux' "$PUSH_LOG"
expect_eq "15b: host-unsuitable skip did not build" "$b" "$(calls "$BUILD_CALLS")"
expect_eq "15b: host-unsuitable skip did not run e2e" "$e" "$(calls "$E2E_CALLS")"
expect_eq "15b: host-unsuitable skip did not start caffeinate" "$c" "$(calls "$CAFFEINATE_CALLS")"

printf '\n--- 15c. SYSEMBLE_E2E_CAFFEINATE empty ---\n'
commit_file Cargo.lock "lock change before empty caffeinate override"
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
c=$(calls "$CAFFEINATE_CALLS")
export SYSEMBLE_E2E_CAFFEINATE=
if run_git_push origin main:caffeinate-empty; then
  pass "15c: empty SYSEMBLE_E2E_CAFFEINATE push succeeded"
else
  fail "15c: empty SYSEMBLE_E2E_CAFFEINATE push failed"
fi
unset SYSEMBLE_E2E_CAFFEINATE
expect_eq "15c: build still called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "15c: e2e still called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "15c: empty SYSEMBLE_E2E_CAFFEINATE did not start caffeinate" "$c" "$(calls "$CAFFEINATE_CALLS")"

printf '\n--- 15e. SYSEMBLE_E2E_CAFFEINATE names a missing program ---\n'
commit_file Cargo.lock "lock change before missing caffeinate override"
b=$(calls "$BUILD_CALLS")
e=$(calls "$E2E_CALLS")
c=$(calls "$CAFFEINATE_CALLS")
export SYSEMBLE_E2E_CAFFEINATE="sysemble-no-such-caffeinate-program"
if run_git_push origin main:caffeinate-missing; then
  pass "15e: push with a missing caffeinate program succeeded"
else
  fail "15e: push with a missing caffeinate program failed"
fi
unset SYSEMBLE_E2E_CAFFEINATE
expect_eq "15e: build called once" "$((b + 1))" "$(calls "$BUILD_CALLS")"
expect_eq "15e: e2e called once" "$((e + 1))" "$(calls "$E2E_CALLS")"
expect_eq "15e: missing caffeinate did not start a substitute" "$c" "$(calls "$CAFFEINATE_CALLS")"
if grep -qi 'error' "$PUSH_LOG"; then
  fail "15e: the hook log has an error line: $(grep -i 'error' "$PUSH_LOG" | head -n 1)"
else
  pass "15e: the hook log has no error line"
fi
if grep -q 'keeping the machine awake' "$PUSH_LOG"; then
  fail "15e: the hook logged that it keeps the machine awake"
else
  pass "15e: the hook did not log that it keeps the machine awake"
fi

printf '\n--- 15f. SIGTERM to the hook removes the caffeinate substitute ---\n'
SLEEPY_E2E="$TEST_ROOT/sleepy-e2e.sh"
SLEEPY_E2E_PID_FILE="$TEST_ROOT/sleepy-e2e.pid"
export SLEEPY_E2E_PID_FILE
cat >"$SLEEPY_E2E" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$$" >"$SLEEPY_E2E_PID_FILE"
exec sleep 300
EOF
chmod +x "$SLEEPY_E2E"
rm -f "$CAFFEINATE_PID_FILE" "$CAFFEINATE_PPID_FILE" "$SLEEPY_E2E_PID_FILE"
SIGTERM_LOG="$TEST_ROOT/sigterm-hook.log"
OLD_E2E_CMD=$SYSEMBLE_E2E_CMD
export SYSEMBLE_E2E_CMD="exec bash '$SLEEPY_E2E'"
export SYSEMBLE_E2E=force
export SYSEMBLE_E2E_CAFFEINATE="$FAKE_CAFFEINATE"
bash "$WORK/tools/hooks/pre-push" </dev/null >"$SIGTERM_LOG" 2>&1 &
HOOK_PID=$!
n=0
while [ "$n" -lt 500 ]; do
  if [ -s "$CAFFEINATE_PID_FILE" ] && [ -s "$SLEEPY_E2E_PID_FILE" ]; then
    break
  fi
  sleep 0.02
  n=$((n + 1))
done
if [ -s "$CAFFEINATE_PID_FILE" ] && [ -s "$SLEEPY_E2E_PID_FILE" ]; then
  pass "15f: the caffeinate substitute and the sleepy e2e started"
else
  fail "15f: the caffeinate substitute or the sleepy e2e did not start"
fi
SIGTERM_CAFF_PID=$(cat "$CAFFEINATE_PID_FILE" 2>/dev/null || true)
SIGTERM_E2E_PID=$(cat "$SLEEPY_E2E_PID_FILE" 2>/dev/null || true)
kill -TERM "$HOOK_PID" 2>/dev/null || true
n=0
while [ "$n" -lt 500 ] && kill -0 "$HOOK_PID" 2>/dev/null; do
  sleep 0.02
  n=$((n + 1))
done
if kill -0 "$HOOK_PID" 2>/dev/null; then
  fail "15f: the hook did not exit within 10s of SIGTERM"
  kill -KILL "$HOOK_PID" 2>/dev/null || true
  kill -KILL "$SIGTERM_CAFF_PID" "$SIGTERM_E2E_PID" 2>/dev/null || true
fi
wait "$HOOK_PID" 2>/dev/null
n=0
while [ "$n" -lt 500 ] && kill -0 "$SIGTERM_CAFF_PID" 2>/dev/null; do
  sleep 0.02
  n=$((n + 1))
done
if [ -n "$SIGTERM_CAFF_PID" ] && ! kill -0 "$SIGTERM_CAFF_PID" 2>/dev/null; then
  pass "15f: the caffeinate substitute is gone after SIGTERM to the hook"
else
  fail "15f: the caffeinate substitute is still there after SIGTERM (pid [$SIGTERM_CAFF_PID])"
fi
if [ -n "$SIGTERM_E2E_PID" ] && kill -0 "$SIGTERM_E2E_PID" 2>/dev/null; then
  kill -TERM "$SIGTERM_E2E_PID" 2>/dev/null || true
  n=0
  while [ "$n" -lt 500 ] && kill -0 "$SIGTERM_E2E_PID" 2>/dev/null; do
    sleep 0.02
    n=$((n + 1))
  done
  kill -KILL "$SIGTERM_E2E_PID" 2>/dev/null || true
  n=0
  while [ "$n" -lt 500 ] && kill -0 "$SIGTERM_E2E_PID" 2>/dev/null; do
    sleep 0.02
    n=$((n + 1))
  done
fi
if [ -n "$SIGTERM_E2E_PID" ] && ! kill -0 "$SIGTERM_E2E_PID" 2>/dev/null; then
  pass "15f: the sleepy e2e has been cleaned up"
else
  fail "15f: the sleepy e2e is still there (pid [$SIGTERM_E2E_PID])"
fi
unset SYSEMBLE_E2E
SYSEMBLE_E2E_CMD=$OLD_E2E_CMD
export SYSEMBLE_E2E_CMD
export SYSEMBLE_E2E_CAFFEINATE="$FAKE_CAFFEINATE"
unset SLEEPY_E2E_PID_FILE

# ---------------------------------------------------------------------------
# 16. The two tiers: the smoke tier's record and a fresh pass of the full suite.
# ---------------------------------------------------------------------------

unset SYSEMBLE_E2E_CAFFEINATE
export SYSEMBLE_E2E_CAFFEINATE=
FIRST_COMMIT=$(git -C "$WORK" rev-list --max-parents=0 HEAD)
E2E_ARGS="$COUNTERS/e2e.args"

refused() { # description; the last push was refused and says how to go on
  if grep -q 'REFUSED' "$PUSH_LOG" && grep -q 'bash tools/e2e/nightly.sh' "$PUSH_LOG"; then
    pass "$1"
  else
    fail "$1: $(tail -n 4 "$PUSH_LOG" | tr '\n' ' ')"
  fi
}
push_is() { # allowed|refused branch smoke-runs description
  local e result=refused
  e=$(calls "$E2E_CALLS")
  if run_git_push origin "HEAD:$2"; then result=allowed; fi
  expect_eq "$4: $1" "$1" "$result"
  expect_eq "$4: smoke runs" "$((e + $3))" "$(calls "$E2E_CALLS")"
  [ "$1" = allowed ] || refused "$4: the message names the nightly script"
}

printf '\n--- 16a. both records ---\n'
commit_file crates/placeholder.txt "crates change for the tiers"
push_is allowed tiers-setup 1 "16a: no smoke pass, fresh full pass of an ancestor"
push_is allowed tiers-both 0 "16a: smoke pass and fresh full pass"
set_full_record 23 "$FIRST_COMMIT"
push_is allowed tiers-23h 0 "16a: a full pass of 23 hours ago"

printf '\n--- 16b. smoke pass, no usable full pass ---\n'
set_full_record 25 "$FIRST_COMMIT"
push_is refused tiers-stale 0 "16b: a full pass of 25 hours ago"
export SYSEMBLE_E2E_FULL_MAX_HOURS=48
push_is allowed tiers-48h 0 "16b: the same with a limit of 48 hours"
export SYSEMBLE_E2E_FULL_MAX_HOURS=always
push_is refused tiers-badlimit 0 "16b: a limit that is no number counts as 24"
unset SYSEMBLE_E2E_FULL_MAX_HOURS
set_full_record -2 "$FIRST_COMMIT"
push_is refused tiers-future 0 "16b: a full pass from the future"
printf 'garbage\n' >"$(full_record_file)"
push_is refused tiers-garbage 0 "16b: a record that cannot be read"
rm -f "$(full_record_file)"
push_is refused tiers-missing 0 "16b: no full pass"
expect_eq "16b: nothing reached the remote" "none" \
  "$(git --git-dir="$REMOTE" rev-parse --verify refs/heads/tiers-missing 2>/dev/null || printf 'none\n')"

printf '\n--- 16c. a full pass of a commit that is no ancestor ---\n'
SIDE=$(git -C "$WORK" commit-tree -p "$FIRST_COMMIT" -m side "HEAD^{tree}")
set_full_record 0 "$SIDE"
push_is refused tiers-side 0 "16c: a full pass on a side branch"
expect_ok "16c: the message says so" grep -q 'not an ancestor' "$PUSH_LOG"
printf '%s %s\n' "$(date +%s)" "$FIRST_COMMIT" >"$(full_record_file)"
printf '%s %s\n' "$(date +%s)" "$SIDE" >>"$(full_record_file)"
push_is allowed tiers-two 0 "16c: an earlier fresh pass of an ancestor still counts"

printf '\n--- 16d. neither record ---\n'
rm -f "$(full_record_file)"
commit_file crates/placeholder.txt "crates change with neither record"
record_before=$(record_value)
push_is refused tiers-neither 1 "16d: neither record"
expect_ne "16d: the smoke pass was recorded" "$record_before" "$(record_value)"

printf '\n--- 16e. the commit that is pushed, not the one checked out ---\n'
set_full_record 0 "$FIRST_COMMIT"
OLDER=$(git -C "$WORK" rev-parse HEAD~1)
e=$(calls "$E2E_CALLS")
if run_git_push origin "$OLDER:refs/heads/tiers-older"; then
  fail "16e: a commit without a smoke pass was pushed on the pass of HEAD"
else
  pass "16e: a commit without a smoke pass is refused, whatever HEAD has"
fi
expect_eq "16e: nothing was run for it" "$e" "$(calls "$E2E_CALLS")"
expect_ok "16e: the message says to check it out" grep -q 'Check that commit out' "$PUSH_LOG"

printf '\n--- 16f. the default command is the smoke tier ---\n'
printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >>"%s"\n' "$E2E_ARGS" >"$WORK/tools/e2e/runtime_real.sh"
git -C "$WORK" add -A
git -C "$WORK" commit -qm "test: a stand-in suite"
OLD_E2E_CMD=$SYSEMBLE_E2E_CMD
unset SYSEMBLE_E2E_CMD
if run_git_push origin HEAD:tiers-default; then pass "16f: push succeeded"; else fail "16f: push failed"; fi
expect_eq "16f: the suite was called with --smoke" "--smoke" "$(cat "$E2E_ARGS" 2>/dev/null)"
export SYSEMBLE_E2E_CMD=$OLD_E2E_CMD

printf '\n--- 16g. nightly.sh ---\n'
NIGHTLY_OUT="$TEST_ROOT/nightly.out"
FULL_OUTPUT="$TEST_ROOT/full-output"
export SYSEMBLE_E2E_FULL_CMD="cat '$FULL_OUTPUT'"
nightly_is() { # exit-code description
  local rc
  rm -f "$(full_record_file)"
  bash "$WORK/tools/e2e/nightly.sh" >"$NIGHTLY_OUT" 2>&1; rc=$?
  expect_eq "16g: $2: exit code" "$1" "$rc"
  if [ "$1" -eq 0 ]; then
    expect_eq "16g: $2: recorded for HEAD" "$(local_head)" "$(awk '{print $2}' "$(full_record_file)" 2>/dev/null)"
  else
    expect_ok "16g: $2: not recorded" test ! -e "$(full_record_file)"
  fi
}
# FAKE_UNAME answers every question alike, which is fit for no host.
export FAKE_UNAME=Linux
nightly_is 2 "a host that cannot run it"
unset FAKE_UNAME
commit_file crates/placeholder.txt "crates change for the nightly"
printf 'PASS R01 ok\nSKIP R108 waits 60 s, only with --long\nSKIP R610 opening: needs a person, only with --on-screen\n\nSUMMARY 1 passed, 0 failed, 2 skipped\n' >"$FULL_OUTPUT"
nightly_is 0 "a pass with the skips that belong to --long and --on-screen"
push_is allowed tiers-nightly 0 "16g: a push right after the nightly, which covers the smoke tier"
printf 'PASS R01 ok\nSKIP R100 M2 segment: no image\n\nSUMMARY 1 passed, 0 failed, 1 skipped\n' >"$FULL_OUTPUT"
nightly_is 1 "a segment that was skipped"
printf "PASS R01 ok\nSKIP R702 the screen of this Mac is locked: the system gives out no key\nSKIP R709 the screen of this Mac is locked: since this check began\n\nSUMMARY 1 passed, 0 failed, 2 skipped\n" >"$FULL_OUTPUT"
nightly_is 0 "suspending with the screen locked"
expect_ok "16g: suspending with the screen locked: what is still to be run is named" grep -q 'WARNING: not run, the screen was locked: R702 R709 ' "$NIGHTLY_OUT"
printf "PASS R01 ok\nSKIP R702 the VS setup (R700) did not go through\n\nSUMMARY 1 passed, 0 failed, 1 skipped\n" >"$FULL_OUTPUT"
nightly_is 1 "suspending that was skipped for another reason"
printf 'SKIP another sysemble-vm is still running\n' >"$FULL_OUTPUT"
nightly_is 1 "a run that did not start"
printf 'PASS R01 ok\n\nSUMMARY 1 passed, 0 failed, 0 skipped\nSMOKE all listed checks passed: R01\n' >"$FULL_OUTPUT"
nightly_is 1 "the smoke tier in its place"
printf 'PASS R01 ok\n\nSUMMARY 1 passed, 0 failed, 0 skipped\n' >"$FULL_OUTPUT"
OLD_FULL_CMD=$SYSEMBLE_E2E_FULL_CMD
export SYSEMBLE_E2E_FULL_CMD="$OLD_FULL_CMD; exit 1"
nightly_is 1 "a suite that failed"
export SYSEMBLE_E2E_FULL_CMD="$OLD_FULL_CMD; git commit -q --allow-empty -m moved"
nightly_is 1 "a checkout that moved meanwhile"
export SYSEMBLE_E2E_FULL_CMD=$OLD_FULL_CMD
printf 'dirty\n' >>"$WORK/crates/placeholder.txt"
nightly_is 2 "uncommitted changes"
git -C "$WORK" checkout -q -- crates/placeholder.txt
unset SYSEMBLE_E2E_FULL_CMD SYSEMBLE_E2E_CAFFEINATE

printf '\n--- 16h. the smoke list names checks the suite has ---\n'
unknown_smoke_ids() { # list; the ids no script of the suite runs
  local id
  for id in $(printf '%s' "$1" | tr ',' ' '); do
    grep -qE "^[[:space:]]*([a-z0-9]+_)?check $id \"" "$SRC/tools/e2e/runtime_real.sh" "$SRC"/tools/e2e/lib/*_segment.sh \
      || printf '%s ' "$id"
  done
}
SMOKE_LIST=$(sed -n 's/^SMOKE_IDS="\([^"]*\)"$/\1/p' "$SRC/tools/e2e/runtime_real.sh")
expect_ne "16h: the list is there" "" "$SMOKE_LIST"
expect_eq "16h: every listed id is a check of the suite" "" "$(unknown_smoke_ids "$SMOKE_LIST")"
expect_eq "16h: an id that is gone is noticed" "R999 " "$(unknown_smoke_ids "R01,R999")"

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------

printf '\nSUMMARY: %d passed, %d failed\n' "$PASS" "$FAIL"
if [ "$FAIL" -ne 0 ]; then
  exit 1
fi
exit 0
