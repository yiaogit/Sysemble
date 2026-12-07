#!/bin/bash
# Installation edge-case smoke: kill mid-install, retry, corrupt bundle.
# Uses the real payload/helper (probe only) and never starts a VM.
set -euo pipefail
script_dir="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(cd "$script_dir/../../.." && pwd -P)"
source "$script_dir/lib-smoke.sh"
refuse_unsafe_overrides

src_app="${1:-$repo_root/apps/desktop/dist/Sysemble.app}"
[ -d "$src_app" ] || fail "missing app: $src_app"
root="$(mktemp -d /tmp/sysemble-install-smoke.XXXXXX)"
home="$SYSEMBLE_HOME"
user_home="$SYSEMBLE_USER_HOME"
chrome_home="$root/chrome-home"
mkdir -p "$home" "$user_home/.claude" "$root" "$chrome_home"
cleanup() {
    for pid in ${pids:-}; do kill -9 "$pid" 2>/dev/null || true; done
    rm -rf "$root"
}
trap cleanup EXIT
real_before="$root/real-before.txt"; real_after="$root/real-after.txt"
cache_before="$root/cache-before.txt"; cache_after="$root/cache-after.txt"
real_state >"$real_before"
real_cache_state >"$cache_before"

make_app() { # make_app <dir-name> <bundle-id>
    local dir="$root/$1"
    local app="$dir/Sysemble.app"
    mkdir -p "$dir"
    ditto "$src_app" "$app"
    /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $2" "$app/Contents/Info.plist"
    for pair in \
        "HOME $chrome_home" \
        "CFFIXED_USER_HOME $chrome_home" \
        "SYSEMBLE_HOME $home" \
        "SYSEMBLE_USER_HOME $user_home" \
        "SYSEMBLE_BACKGROUND 1"; do
        key=${pair%% *}; value=${pair#* }
        /usr/libexec/PlistBuddy -c "Add :LSEnvironment:$key string $value" "$app/Contents/Info.plist"
    done
    codesign --force --sign - --timestamp=none "$app" >/dev/null
    printf '%s\n' "$app"
}

wait_for() { # wait_for <seconds> <description> <command...>
    local limit=$1 description=$2; shift 2
    local steps=$((limit * 10)) step=0
    while [ "$step" -lt "$steps" ]; do
        if "$@" >/dev/null 2>&1; then
            echo "  observed: $description after $((step * 100)) ms"
            return 0
        fi
        step=$((step + 1)); sleep 0.1
    done
    fail "timed out after ${limit}s waiting for $description"
}
setup_status_is() { python3 - "$home/run/setup.json" "$1" <<'PY'
import json, sys
try:
    data = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception:
    raise SystemExit(1)
raise SystemExit(0 if data.get("status") == sys.argv[2] else 1)
PY
}
installed_image() { [ -f "$home/images/sysemble-vm-0.4.1/installed.json" ]; }
app_gone() { ! kill -0 "$1" 2>/dev/null; }
send() { # send <socket> <method> <params-json>
    python3 - "$@" <<'PY'
import json, socket, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.settimeout(30); s.connect(sys.argv[1])
req = {"v":2,"id":"smoke","method":sys.argv[2],"params":json.loads(sys.argv[3]),
       "client":{"cli":"smoke","session":"smoke","agent":"smoke","cwd":"/tmp","actor":"agent"}}
s.sendall((json.dumps(req)+"\n").encode())
for line in s.makefile("r", encoding="utf-8"):
    frame = json.loads(line)
    if "result" in frame or "error" in frame:
        print(json.dumps(frame)); break
PY
}
tmp_exists() { find "$home/images" -maxdepth 1 -name '.tmp-*' 2>/dev/null | grep -q .; }
open_app() {
    local app_path=$1
    for _attempt in 1 2 3 4 5 6 7 8 9 10; do
        if /usr/bin/open -g -a "$app_path" --args --background 2>/dev/null; then
            return 0
        fi
        sleep 0.3
    done
    fail "open -g -a $app_path kept failing"
}

echo "== interrupted install"
app=$(make_app install-one tech.sysemble.desktop.testinstall)
echo "== independent app path assertion (before launch)"
assert_app_paths "$app" "$home" "$user_home" "$chrome_home" "$root/paths.json"
open_app "$app"
wait_for 20 "the runtime socket" test -S "$home/run/api.sock"
wait_for 20 "the installer to start" setup_status_is installing
mkdir -p "$root/repo"
during=$(send "$home/run/api.sock" env.up "{\"name\":\"during\",\"repo\":\"$root/repo\"}")
echo "  env.up during install: $during"
wait_for 120 "an installer temporary directory" tmp_exists
pid=$(pgrep -f "$app/Contents/MacOS/Sysemble" | head -1)
[ -n "$pid" ] || fail "app process missing"
pids="${pids:-} $pid"
kill -9 "$pid"
wait_for 10 "the killed app to disappear" app_gone "$pid"
tmp_count=$(find "$home/images" -maxdepth 1 -name '.tmp-*' | wc -l | tr -d ' ')
echo "  temporary dirs after kill: $tmp_count"
[ "$tmp_count" -ge 1 ] || fail "the kill did not leave an interrupted temp dir (install too fast?)"

open_app "$app"
wait_for 20 "the second runtime socket" test -S "$home/run/api.sock"
wait_for 120 "the image installation after restart" installed_image
tmp_count=$(find "$home/images" -maxdepth 1 -name '.tmp-*' | wc -l | tr -d ' ')
echo "  temporary dirs after retry: $tmp_count"
[ "$tmp_count" = 0 ] || fail "interrupted temp dirs survived the retry"
pid=$(pgrep -f "$app/Contents/MacOS/Sysemble" | head -1)
pids="${pids:-} $pid"
kill -TERM "$pid"
wait_for 20 "the app to exit" app_gone "$pid"

echo "== corrupt bundle"
cp -R "$root/install-one" "$root/corrupt" 2>/dev/null || true
mkdir -p "$root/corrupt"
ditto "$src_app" "$root/corrupt/Sysemble.app"
app2="$root/corrupt/Sysemble.app"
/usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier tech.sysemble.desktop.testcorrupt" "$app2/Contents/Info.plist"
for pair in "HOME $chrome_home" "CFFIXED_USER_HOME $chrome_home" "SYSEMBLE_HOME $home" "SYSEMBLE_USER_HOME $user_home" "SYSEMBLE_BACKGROUND 1"; do
    key=${pair%% *}; value=${pair#* }
    /usr/libexec/PlistBuddy -c "Add :LSEnvironment:$key string $value" "$app2/Contents/Info.plist"
done
python3 - "$app2/Contents/Resources/engine-vm/disk.img.zst" <<'PY'
import sys
path = sys.argv[1]
data = bytearray(open(path, "rb").read())
data[len(data)//2] ^= 0xff
open(path, "wb").write(data)
PY
codesign --force --sign - --timestamp=none "$app2" >/dev/null
rm -rf "$home" && mkdir -p "$home"
open_app "$app2"
wait_for 20 "the runtime socket (corrupt bundle)" test -S "$home/run/api.sock"
wait_for 20 "the installer to report failure" setup_status_is failed
error=$(python3 - "$home/run/setup.json" <<'PY'
import json, sys
print(json.load(open(sys.argv[1], encoding="utf-8")).get("error", ""))
PY
)
echo "  setup error: $error"
case "$error" in *sha256*) ;; *) fail "corrupt-bundle error does not mention sha256: $error" ;; esac
[ ! -e "$home/images/sysemble-vm-0.4.1" ] || fail "a corrupt bundle published a target"
if [ -d "$home/images" ]; then
    tmp_count=$(find "$home/images" -maxdepth 1 -name '.tmp-*' | wc -l | tr -d ' ')
else
    tmp_count=0
fi
echo "  temporary dirs after corrupt install: $tmp_count"
[ "$tmp_count" = 0 ] || fail "corrupt install left a temp dir"
during=$(send "$home/run/api.sock" env.up "{\"name\":\"corrupt\",\"repo\":\"$root/repo\"}")
echo "  env.up with corrupt/uninstalled image: $during"
pid=$(pgrep -f "$app2/Contents/MacOS/Sysemble" | head -1)
[ -n "$pid" ] || fail "corrupt-bundle app is not running"
pids="${pids:-} $pid"
kill -TERM "$pid"
wait_for 20 "the corrupt-bundle app to exit" app_gone "$pid"

echo "== safety fence"
real_state >"$real_after"
real_cache_state >"$cache_after"
assert_real_unchanged "$real_before" "$real_after"
assert_cache_unchanged "$cache_before" "$cache_after"
echo "PASS: interrupted install recovery, corrupt bundle, safety fence"
