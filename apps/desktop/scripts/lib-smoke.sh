#!/bin/bash
# Shared safety fence for real-launch smoke scripts.
#
# The app must never touch the real user locations in a test run. Call
# `refuse_unsafe_overrides` before starting anything, `real_state` before and
# after, and `assert_real_unchanged`.

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

refuse_unsafe_overrides() {
    : "${SYSEMBLE_HOME:?SYSEMBLE_HOME must be set for a smoke run}"
    : "${SYSEMBLE_USER_HOME:?SYSEMBLE_USER_HOME must be set for a smoke run}"
    case "$SYSEMBLE_HOME" in
        /tmp/* | /private/tmp/*) ;;
        *) fail "SYSEMBLE_HOME must be under /tmp, got $SYSEMBLE_HOME" ;;
    esac
    case "$SYSEMBLE_USER_HOME" in
        /tmp/* | /private/tmp/*) ;;
        *) fail "SYSEMBLE_USER_HOME must be under /tmp, got $SYSEMBLE_USER_HOME" ;;
    esac
    if [ -z "${HOME:-}" ]; then
        fail "HOME is not set; cannot snapshot the real locations"
    fi
    real_home=$(cd "$HOME" 2>/dev/null && pwd -P) || fail "cannot resolve HOME"
    test_home=$(cd "$SYSEMBLE_USER_HOME" 2>/dev/null && pwd -P) || fail "cannot resolve SYSEMBLE_USER_HOME"
    [ "$real_home" != "$test_home" ] ||
        fail "SYSEMBLE_USER_HOME resolves to the real HOME ($real_home)"
}

# A stable inventory of the four real locations the task says must not change.
real_state() {
    for path in \
        "$HOME/.local/bin" \
        "$HOME/.claude" \
        "$HOME/Library/Application Support/Sysemble" \
        "/Applications"; do
        if [ -e "$path" ]; then
            printf '## %s\n' "$path"
            find "$path" -maxdepth 2 -print 2>/dev/null | LC_ALL=C sort
            find "$path" -maxdepth 2 -exec stat -f '%N|%m|%z' {} \; 2>/dev/null | LC_ALL=C sort
        else
            printf '## %s absent\n' "$path"
        fi
    done
}

assert_real_unchanged() {
    before=$1
    after=$2
    if ! diff -u "$before" "$after" >/tmp/sysemble-smoke-real-diff.$$ 2>&1; then
        cat /tmp/sysemble-smoke-real-diff.$$ >&2
        rm -f /tmp/sysemble-smoke-real-diff.$$
        fail "real user locations changed during the smoke run"
    fi
    rm -f /tmp/sysemble-smoke-real-diff.$$
}

wait_for() { # wait_for <seconds> <description> <command...>
    limit=$1
    description=$2
    shift 2
    steps=$((limit * 10))
    step=0
    while [ "$step" -lt "$steps" ]; do
        if "$@" >/dev/null 2>&1; then
            echo "  observed: $description after $((step * 100)) ms"
            return 0
        fi
        step=$((step + 1))
        sleep 0.1
    done
    fail "timed out after ${limit}s waiting for $description"
}

# Only the directory metadata and entry count of the two system WebKit cache
# directories are allowed to be observed. Never open files below them.
real_cache_state() {
    for path in \
        "$HOME/Library/WebKit/tech.sysemble.desktop" \
        "$HOME/Library/Caches/tech.sysemble.desktop"; do
        if [ -e "$path" ]; then
            stat -f '%m %N' "$path" 2>/dev/null || true
            count=$(ls -la "$path" 2>/dev/null | wc -l | tr -d ' ' || true)
            printf '%s entries=%s\n' "$path" "$count"
        else
            printf 'absent %s\n' "$path"
        fi
    done
}

assert_cache_unchanged() {
    before=$1
    after=$2
    if ! diff -u "$before" "$after" >/tmp/sysemble-smoke-cache-diff.$$ 2>&1; then
        cat /tmp/sysemble-smoke-cache-diff.$$ >&2
        rm -f /tmp/sysemble-smoke-cache-diff.$$
        fail "real WebKit cache metadata changed during the smoke run"
    fi
    rm -f /tmp/sysemble-smoke-cache-diff.$$
}

# Assert the app process reads the temporary home overrides. Uses the app's
# test-only --print-paths-equivalent (SYSEMBLE_TEST_PRINT_PATHS=1).
assert_app_paths() {
    app=$1
    home=$2
    user_home=$3
    chrome_home=$4
    out=$5
    rm -f "$out"
    HOME="$chrome_home" CFFIXED_USER_HOME="$chrome_home" \
        SYSEMBLE_HOME="$home" SYSEMBLE_USER_HOME="$user_home" \
        SYSEMBLE_TEST_PRINT_PATHS=1 SYSEMBLE_TEST_PATHS_OUT="$out" \
        "$app/Contents/MacOS/Sysemble" >/dev/null 2>&1 ||
        fail "app path probe failed"
    [ -f "$out" ] || fail "app path probe wrote no result"
    python3 - "$out" "$home" "$user_home" "$chrome_home" <<'PY'
import json, sys
value = json.load(open(sys.argv[1], encoding="utf-8"))
home, user, chrome = sys.argv[2], sys.argv[3], sys.argv[4]
if value.get("home") != home:
    raise SystemExit(f"app home is {value.get('home')!r}, expected {home!r}")
if value.get("user_home") != user:
    raise SystemExit(f"app user_home is {value.get('user_home')!r}, expected {user!r}")
if value.get("home_env") != chrome:
    raise SystemExit(f"app HOME is {value.get('home_env')!r}, expected {chrome!r}")
if value.get("socket") is None or not str(value["socket"]).startswith(("/tmp/", home)):
    raise SystemExit(f"unexpected socket: {value.get('socket')!r}")
print("  app path probe OK")
PY
}
