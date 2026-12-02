#!/bin/bash
# Real-launch smoke for the self-contained Sysemble.app (M1-13 items 1,2,4,5,6,7).
#
# Uses the app's REAL helper for `probe --json` only; no virtual machine starts.
# SYSEMBLE_HOME / SYSEMBLE_USER_HOME must be under /tmp or the script refuses.
set -euo pipefail
script_dir="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(cd "$script_dir/../../.." && pwd -P)"
source "$script_dir/lib-smoke.sh"

refuse_unsafe_overrides
src_app="${1:-$repo_root/apps/desktop/dist/Sysemble.app}"
[ -d "$src_app" ] || fail "missing app: $src_app (run apps/desktop/scripts/package-dev-app.sh)"
src_app=$(cd "$src_app" && pwd -P)

root="$(mktemp -d /tmp/sysemble-package-smoke.XXXXXX)"
workspace="$root/with space"
app="$workspace/Sysemble.app"
home="$SYSEMBLE_HOME"
user_home="$SYSEMBLE_USER_HOME"
keep=0
for arg in "$@"; do [ "$arg" = "--keep" ] && keep=1; done

cleanup() {
    if [ -n "${pid:-}" ] && kill -0 "$pid" 2>/dev/null; then
        kill -9 "$pid" 2>/dev/null || true
    fi
    if [ "$keep" = 1 ]; then echo "kept $root"; else rm -rf "$root"; fi
}
trap cleanup EXIT

echo "== safety fence"
mkdir -p "$home" "$user_home/.claude" "$workspace" "$root/chrome-home"
chrome_home="$root/chrome-home"
real_before="$root/real-before.txt"
real_after="$root/real-after.txt"
cache_before="$root/cache-before.txt"
cache_after="$root/cache-after.txt"
real_state >"$real_before"
real_cache_state >"$cache_before"
echo "  SYSEMBLE_HOME=$home"
echo "  SYSEMBLE_USER_HOME=$user_home"

echo "== copy the app to a path with spaces"
ditto "$src_app" "$app"
cli=$(python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$app/Contents/Helpers/sysemble")
helper=$(python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$app/Contents/Helpers/sysemble-vm")
bundle_version=$(python3 - "$app/Contents/Resources/engine-vm/bundle.json" <<'PY'
import json, sys
print(json.load(open(sys.argv[1], encoding="utf-8"))["vm_version"])
PY
)
echo "  bundle vm_version: $bundle_version"
for pair in \
    "HOME $chrome_home" \
    "CFFIXED_USER_HOME $chrome_home" \
    "SYSEMBLE_HOME $home" \
    "SYSEMBLE_USER_HOME $user_home" \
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
runtime_ready() { SYSEMBLE_HOME="$home" SYSEMBLE_NO_AUTOSTART=1 "$cli" version | grep -q '(ready)'; }
open_app() {
    local app_path=$1
    local attempt
    for attempt in 1 2 3 4 5 6 7 8 9 10; do
        if /usr/bin/open -g -a "$app_path" --args --background 2>/dev/null; then
            return 0
        fi
        sleep 0.3
    done
    fail "open -g -a $app_path kept failing"
}
image_installed() { [ -f "$home/images/sysemble-vm-$bundle_version/installed.json" ]; }
app_gone() { ! kill -0 "$pid" 2>/dev/null; }
page_polled() { grep -q "window page polled" "$home/run/app.log"; }

echo "== 1. first background launch"
open_app "$app"
wait_for 15 "the runtime socket" test -S "$home/run/api.sock"
wait_for 15 "the runtime to report ready" runtime_ready
pid=$(pgrep -f "$app/Contents/MacOS/Sysemble" | head -1 || true)
[ -n "$pid" ] || fail "the app is not running"
echo "  app pid: $pid"
echo "  windows: $(window_count "$pid") (want 0)"
[ "$(window_count "$pid")" = 0 ] || fail "a background launch created a window"
echo "  activation policy: $(lsappinfo info -only ApplicationType "$pid" | tail -1)"
wait_for 120 "the base image installation" image_installed
installed="$home/images/sysemble-vm-$bundle_version"
logical=$(stat -f %z "$installed/disk.img")
allocated=$(stat -f %b "$installed/disk.img")
allocated=$((allocated * 512))
echo "  image: $installed"
echo "  disk logical=$logical allocated=$allocated"
[ "$allocated" -lt "$((logical / 2))" ] || fail "the installed disk is not sparse"
temp_count=$(find "$home/images" -maxdepth 1 -name '.tmp-*' | wc -l | tr -d ' ')
echo "  installer temp dirs: $temp_count"
[ "$temp_count" = 0 ] || fail "installer temp dir remains"

echo "== 2. bundled command line, checksum and helper probe"
"$cli" version | head -3
"$cli" skill > "$root/skill.txt"
[ "$(head -n 1 "$root/skill.txt")" = "sysemble skill v0.0.1" ] || fail "skill first line is wrong"
[ "$(tail -n 1 "$root/skill.txt")" = "<!-- sysemble-skill-end -->" ] || fail "skill last line is wrong"
probe=$("$helper" probe --json)
printf '%s\n' "$probe" > "$root/probe.json"
python3 - "$root/probe.json" <<'PY'
import json, sys
value = json.load(open(sys.argv[1], encoding="utf-8"))
if value.get("supported") is not True or value.get("entitled") is not True:
    raise SystemExit(f"helper probe is not usable: {value!r}")
print(f"  helper probe: supported=true entitled=true arch={value.get('arch')} macos={value.get('macos')}")
PY

echo "== 3. doctor (both halves)"
doctor=$(SYSEMBLE_HOME="$home" SYSEMBLE_NO_AUTOSTART=1 "$cli" doctor --json 2>&1) || true
printf '%s\n' "$doctor" > "$root/doctor.json"
python3 - "$root/doctor.json" "$repo_root" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
data = doc.get("data", {})
checks = data.get("checks", []) + data.get("runtime", {}).get("checks", [])
failed = [c for c in checks if not c.get("ok")]
print("  doctor checks:", len(checks), "failed:", len(failed))
for c in checks:
    print(f"    {'ok' if c.get('ok') else 'FAIL'} {c.get('name')}: {c.get('detail')}")
if not doc.get("ok"):
    print("  doctor envelope:", json.dumps(doc.get("error"), ensure_ascii=False))
    raise SystemExit(1)
if failed:
    raise SystemExit(1)
repo = sys.argv[2]
text = json.dumps(doc, ensure_ascii=False)
if repo in text:
    print("  doctor mentions the repository:", repo)
    raise SystemExit(1)
PY
link="$user_home/.local/bin/sysemble"
echo "  cli link: $link -> $(readlink "$link")"
[ "$(readlink "$link")" = "$cli" ] || fail "the CLI link does not point at the app"
skill_dir="$user_home/.claude/skills/sysemble"
[ -f "$skill_dir/SKILL.md" ] || fail "the entry skill was not installed"
[ -f "$skill_dir/.sysemble-skill.json" ] || fail "the entry skill marker is missing"
skill_mtime=$(stat -f %m "$skill_dir/SKILL.md")
image_mtime=$(stat -f %m "$installed/installed.json")
echo "  skill: $skill_dir (mtime $skill_mtime)"
echo "  image record mtime: $image_mtime"

echo "== 4. doctor and setup paths do not point at the repository"
status=$(SYSEMBLE_HOME="$home" SYSEMBLE_NO_AUTOSTART=1 "$cli" env list --json)
printf '%s\n' "$status"
case "$status" in *'"envs":[]'*) ;; *) fail "unexpected env list: $status" ;; esac
case "$doctor" in *"$repo_root/engine/vm"*) fail "doctor used a repository component" ;; esac
echo "  components came from the app bundle or SYSEMBLE_HOME"

echo "== 5. quit"
kill -TERM "$pid"
wait_for 20 "the app process to exit" app_gone
[ ! -S "$home/run/api.sock" ] || fail "the socket survived the quit"
echo "  socket removed"

echo "== 6. a second start does not rewrite the skill"
open_app "$app"
wait_for 15 "the runtime after the second launch" runtime_ready
pid=$(pgrep -f "$app/Contents/MacOS/Sysemble" | head -1 || true)
sleep 1
[ "$(stat -f %m "$skill_dir/SKILL.md")" = "$skill_mtime" ] || fail "the skill was rewritten on the second start"
[ "$(stat -f %m "$installed/installed.json")" = "$image_mtime" ] || fail "the image was reinstalled on the second start"
echo "  skill and image record mtimes unchanged"
kill -TERM "$pid"
wait_for 20 "the app process to exit" app_gone

echo "== 7. linked CLI auto-launches the app"
# The CLI is executed through the symlink. If the CLI cannot canonicalize its
# own path it needs SYSEMBLE_APP; record which path was used for the report.
auto_ok=0
for _attempt in 1 2 3 4 5 6 7 8 9 10; do
    set +e
    auto_out=$(SYSEMBLE_HOME="$home" "$link" env list --json 2>&1)
    auto_rc=$?
    set -e
    if [ "$auto_rc" -eq 0 ] && printf '%s' "$auto_out" | grep -q '"envs"'; then
        auto_ok=1
        echo "  auto-launch through the symlink: yes (attempt $_attempt)"
        break
    fi
    sleep 0.5
done
if [ "$auto_ok" -eq 0 ]; then
    echo "  auto-launch through the symlink: no ($auto_out)"
fi
if [ "$auto_ok" -eq 0 ]; then
    wait_for 15 "the app to be launched with SYSEMBLE_APP" \
        bash -c "SYSEMBLE_HOME='$home' SYSEMBLE_APP='$app' '$link' env list --json | grep -q '\"envs\"'"
    echo "  auto-launch with SYSEMBLE_APP: yes"
fi
pid=$(pgrep -f "$app/Contents/MacOS/Sysemble" | head -1 || true)
[ -n "$pid" ] || fail "auto-launch left no app process"
kill -TERM "$pid"
wait_for 20 "the auto-launched app to exit" app_gone

echo "== 8. safety fence"
real_state >"$real_after"
real_cache_state >"$cache_after"
assert_real_unchanged "$real_before" "$real_after"
assert_cache_unchanged "$cache_before" "$cache_after"
echo "PASS: self-contained install, doctor, helper, CLI link, skill, auto-launch, safety"
