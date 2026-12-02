#!/bin/bash
# Minimal real App start that proves HOME/CFFIXED_USER_HOME redirects WebKit
# caches into the temporary user home before the main smokes are run.
set -euo pipefail
script_dir="$(cd "$(dirname "$0")" && pwd -P)"
source "$script_dir/lib-smoke.sh"
refuse_unsafe_overrides

app_src="${1:-$(cd "$script_dir/../../.." && pwd -P)/apps/desktop/dist/Sysemble.app}"
[ -d "$app_src" ] || fail "missing app: $app_src"
root="$(mktemp -d /tmp/sysemble-cache-smoke.XXXXXX)"
app="$root/Sysemble.app"
home="$SYSEMBLE_HOME"
user_home="$SYSEMBLE_USER_HOME"
chrome_home="$root/chrome-home"
mkdir -p "$home" "$user_home" "$chrome_home"
pid=""
cleanup() {
    [ -n "$pid" ] && kill -9 "$pid" 2>/dev/null || true
    rm -rf "$root"
}
trap cleanup EXIT

real_state >"$root/real-before.txt"
real_cache_state >"$root/cache-before.txt"

ditto "$app_src" "$app"
for pair in \
    "HOME $chrome_home" \
    "CFFIXED_USER_HOME $chrome_home" \
    "SYSEMBLE_HOME $home" \
    "SYSEMBLE_USER_HOME $user_home"; do
    key=${pair%% *}; value=${pair#* }
    /usr/libexec/PlistBuddy -c "Add :LSEnvironment:$key string $value" "$app/Contents/Info.plist"
done
codesign --force --sign - --timestamp=none "$app" >/dev/null

echo "== independent app path assertion (before launch)"
assert_app_paths "$app" "$home" "$user_home" "$chrome_home" "$root/direct-paths.json"

echo "== LaunchServices delivery + WebKit redirect (normal window)"
/usr/bin/open -a "$app"
wait_for 20 "the runtime socket" test -S "$home/run/api.sock"
pid=$(pgrep -f "$app/Contents/MacOS/Sysemble" | head -1 || true)
[ -n "$pid" ] || fail "the app is not running"
wait_for 20 "the temporary WebKit cache" test -d "$chrome_home/Library/WebKit/tech.sysemble.desktop"
echo "  temp cache: $chrome_home/Library/WebKit/tech.sysemble.desktop"
if [ -e "$chrome_home/Library/Caches/tech.sysemble.desktop" ]; then
    echo "  temp Caches: yes"
fi
real_cache_state >"$root/cache-after-start.txt"
assert_cache_unchanged "$root/cache-before.txt" "$root/cache-after-start.txt"

kill -TERM "$pid"
wait_for 20 "the app to exit" bash -c "! kill -0 '$pid' 2>/dev/null"
real_cache_state >"$root/cache-after.txt"
assert_cache_unchanged "$root/cache-before.txt" "$root/cache-after.txt"
real_state >"$root/real-after.txt"
assert_real_unchanged "$root/real-before.txt" "$root/real-after.txt"
echo "PASS: HOME/CFFIXED_USER_HOME redirect WebKit caches; real cache metadata unchanged"
