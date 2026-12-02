#!/bin/bash
# Real-launch smoke for the development app: background start, activation,
# menu-bar policy, in-process IPC, and graceful quit with fake components.
#
# The app is a full packaged .app (real image installed by the app unless a
# test image root is supplied); helper/guest are faked so no VM starts.
#
# SYSEMBLE_HOME and SYSEMBLE_USER_HOME must point under /tmp. The script refuses
# to run otherwise and compares the real user locations before/after.
set -euo pipefail
script_dir="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(cd "$script_dir/../../.." && pwd -P)"
source "$script_dir/lib-smoke.sh"

refuse_unsafe_overrides
root="$(mktemp -d /tmp/sysemble-app-smoke.XXXXXX)"
app="$root/Sysemble.app"
home="$SYSEMBLE_HOME"
user_home="$SYSEMBLE_USER_HOME"
images="$root/images"
keep=0
for arg in "$@"; do [ "$arg" = "--keep" ] && keep=1; done

cleanup() {
    if [ -n "${pid:-}" ] && kill -0 "$pid" 2>/dev/null; then
        kill -9 "$pid" 2>/dev/null || true
    fi
    if [ "$keep" = 1 ]; then
        echo "kept $root"
    else
        rm -rf "$root"
    fi
}
trap cleanup EXIT

echo "== safety fence"
mkdir -p "$home" "$user_home" "$images/0.4.1" "$root/repo" "$root/chrome-home"
chrome_home="$root/chrome-home"
real_before="$root/real-before.txt"
real_after="$root/real-after.txt"
cache_before="$root/cache-before.txt"
cache_after="$root/cache-after.txt"
real_state >"$real_before"
real_cache_state >"$cache_before"
echo "  SYSEMBLE_HOME=$home"
echo "  SYSEMBLE_USER_HOME=$user_home"

echo "== fixture (fake helper and guest; no VM)"
cp "$repo_root/crates/sysemble-runtime/tests/fixtures/fake-helper.sh" "$root/fake-helper.sh"
chmod 755 "$root/fake-helper.sh"
for file in vmlinuz initrd.img disk.img; do printf fake > "$images/0.4.1/$file"; done
cat > "$images/0.4.1/sysemble-vm.json" <<'JSON'
{"schema":1,"name":"sysemble-vm","version":"0.4.1","ref":"sysemble-vm:0.4.1","arch":"arm64","disk":{"path":"disk.img","sha256":"abc","size_bytes":4},"dev":{"modes":["env"],"ssh":{"port":22,"user":"dev"}}}
JSON
printf '#!/bin/sh\nprintf "frozen\\n"\n' > "$root/sysemble-guest"
chmod 755 "$root/sysemble-guest"

echo "== package"
"$repo_root/apps/desktop/scripts/package-dev-app.sh" --out "$root" >/dev/null
[ -d "$app" ] || fail "packaging did not produce $app"

for pair in \
    "HOME $chrome_home" \
    "CFFIXED_USER_HOME $chrome_home" \
    "SYSEMBLE_HOME $home" \
    "SYSEMBLE_USER_HOME $user_home" \
    "SYSEMBLE_TEST_LOCAL_EXEC 1" \
    "SYSEMBLE_TEST_NO_PROBE 1" \
    "SYSEMBLE_TEST_HELPER $root/fake-helper.sh" \
    "SYSEMBLE_TEST_IMAGE_ROOT $images" \
    "SYSEMBLE_GUEST_TOOL $root/sysemble-guest" \
    "SYSEMBLE_BACKGROUND 1"; do
    key=${pair%% *}
    value=${pair#* }
    /usr/libexec/PlistBuddy -c "Add :LSEnvironment:$key string $value" "$app/Contents/Info.plist"
done
codesign --force --sign - --timestamp=none "$app" >/dev/null

echo "== independent app path assertion (before launch)"
assert_app_paths "$app" "$home" "$user_home" "$chrome_home" "$root/paths.json"

cat > "$root/winlist.c" <<'C'
#include <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
int main(void) {
  CFArrayRef list = CGWindowListCopyWindowInfo(kCGWindowListOptionAll, kCGNullWindowID);
  if (!list) return 1;
  CFIndex n = CFArrayGetCount(list);
  for (CFIndex i = 0; i < n; i++) {
    CFDictionaryRef w = CFArrayGetValueAtIndex(list, i);
    CFNumberRef pid = CFDictionaryGetValue(w, kCGWindowOwnerPID);
    int p = 0;
    if (pid) CFNumberGetValue(pid, kCFNumberIntType, &p);
    printf("pid=%d\n", p);
  }
  CFRelease(list);
  return 0;
}
C
cc -o "$root/winlist" "$root/winlist.c" -framework ApplicationServices
window_count() { "$root/winlist" | awk '$1=="pid='"$1"'" {n++} END {print n+0}'; }
cli="$app/Contents/Helpers/sysemble"
runtime_ready() { SYSEMBLE_HOME="$home" SYSEMBLE_NO_AUTOSTART=1 "$cli" version | grep -q '(ready)'; }
main_window() { [ "$(window_count "$pid")" -gt 0 ]; }
app_gone() { ! kill -0 "$pid" 2>/dev/null; }
page_polled() { grep -q "window page polled" "$home/run/app.log"; }

echo "== 1. background launch"
/usr/bin/open -g -a "$app" --args --background
wait_for 15 "the runtime socket" test -S "$home/run/api.sock"
wait_for 15 "the runtime to report ready" runtime_ready
pid=$(pgrep -f "$app/Contents/MacOS/Sysemble" | head -1)
[ -n "$pid" ] || fail "the app process is not running"
echo "  app pid: $pid, sockets: $(find "$home" -name api.sock | wc -l | tr -d ' ')"
echo "  windows: $(window_count "$pid") (want 0)"
[ "$(window_count "$pid")" = 0 ] || fail "a background launch created a window"
echo "  activation policy: $(lsappinfo info -only ApplicationType "$pid" | tail -1)"
echo "  cli link: $(readlink "$user_home/.local/bin/sysemble" 2>/dev/null || echo missing)"

echo "== 2. second launch activates the first window"
/usr/bin/open -a "$app"
wait_for 10 "the main window" main_window
count=$(pgrep -f "$app/Contents/MacOS/Sysemble" | wc -l | tr -d ' ')
echo "  app processes: $count (want 1)"
[ "$count" = 1 ] || fail "a second process was started"
wait_for 10 "the page to call the runtime snapshot IPC" page_polled

echo "== 3. station and control through the fake components"
cat > "$root/uclient.py" <<'PY'
import json, socket, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(60)
s.connect(sys.argv[1])
req = {"v":1,"id":"smoke","method":sys.argv[2],"params":json.loads(sys.argv[3]),
       "client":{"cli":"smoke","session":"smoke","agent":"smoke","cwd":"/tmp","actor":"agent"}}
s.sendall((json.dumps(req)+"\n").encode())
for line in s.makefile("r", encoding="utf-8"):
    frame = json.loads(line)
    if "result" in frame or "error" in frame:
        print(json.dumps(frame)); break
PY
up=$(python3 "$root/uclient.py" "$home/run/api.sock" env.up "{\"name\":\"smoke\",\"repo\":\"$root/repo\"}")
echo "  env.up: $up"
job=$(printf '%s' "$up" | python3 -c 'import json,sys; print(json.load(sys.stdin)["result"]["job"])') || fail "env.up did not return a job"
python3 "$root/uclient.py" "$home/run/api.sock" job.wait "{\"job\":\"$job\",\"timeout_s\":20}" >/dev/null
echo "  env.list: $(SYSEMBLE_HOME="$home" SYSEMBLE_NO_AUTOSTART=1 "$cli" env list --json)"

echo "== 4. quit through the app's own termination handler"
kill -TERM "$pid"
wait_for 15 "the app process to exit" app_gone
echo "  socket removed: $([ -S "$home/run/api.sock" ] && echo no || echo yes)"
[ ! -S "$home/run/api.sock" ] || fail "the socket survived the quit"
left=$(pgrep -f "fake-helper.sh.*$home" | wc -l | tr -d ' ' || true)
echo "  fake helpers left: $left"
[ "$left" = 0 ] || fail "a fake helper survived the quit"

echo "== 5. locations unchanged"
[ -d "$chrome_home/Library/WebKit/tech.sysemble.desktop" ] || fail "WebKit cache did not land in the temporary HOME"
real_state >"$real_after"
real_cache_state >"$cache_after"
assert_real_unchanged "$real_before" "$real_after"
assert_cache_unchanged "$cache_before" "$cache_after"
echo "PASS: background launch, activation, station/control path, quit cleanup, safety fence"
