#!/usr/bin/env bash
# Static self-test for the parsing and assertion logic used by runtime_real.sh.
# No VM, no runtime, no network. Run after editing the script.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
# shellcheck source=tools/e2e/lib/host.sh
. "$ROOT/tools/e2e/lib/host.sh"
# shellcheck source=tools/e2e/lib/timeout_guard.sh
. "$ROOT/tools/e2e/lib/timeout_guard.sh"
# shellcheck source=tools/e2e/lib/assertions.sh
. "$ROOT/tools/e2e/lib/assertions.sh"
TMP=$(mktemp -d /tmp/sysemble-selftest.XXXXXX)
trap 'stop_all_e2e_watchdogs; rm -rf "$TMP"' EXIT
PASS=0; FAIL=0
pass(){ PASS=$((PASS+1)); printf 'PASS %s\n' "$*"; }
fail(){ FAIL=$((FAIL+1)); printf 'FAIL %s\n' "$*"; }
check(){ local d=$1; shift; if "$@"; then pass "$d"; else fail "$d"; fi; }

# 1. Image refs come from manifests, not from a hardcoded version.
printf '{"ref":"sysemble-vm:0.4.0","disk":{"sha256":"a"}}\n' >"$TMP/m0.json"
printf '{"ref":"sysemble-vm:0.4.1","disk":{"sha256":"b"}}\n' >"$TMP/m1.json"
r0=$(jq -r '.ref // empty' "$TMP/m0.json")
r1=$(jq -r '.ref // empty' "$TMP/m1.json")
[ "$r0" = "sysemble-vm:0.4.0" ] && pass "manifest 0.4.0 ref parsed" || fail "manifest 0.4.0 ref"
[ "$r1" = "sysemble-vm:0.4.1" ] && pass "manifest 0.4.1 ref parsed" || fail "manifest 0.4.1 ref"
if grep -nE '0\.4\.[01]|0\.3\.0' "$ROOT/tools/e2e/runtime_real.sh" >/dev/null; then
  fail "runtime_real.sh still has a hardcoded image version"
else
  pass "runtime_real.sh has no hardcoded image version"
fi

# 2. Job status / wait assertions.
printf '{"data":{"state":"failed","exit_code":5}}\n' >"$TMP/j5.json"
printf '{"data":{"state":"succeeded","exit_code":0}}\n' >"$TMP/j0.json"
printf '{"data":{"state":"cancelled","error":{"code":"SYSEMBLE_CANCELLED"}}}\n' >"$TMP/jc.json"
printf '{"ok":true,"data":{"state":"succeeded","exit_code":5}}\n' >"$TMP/jw5.json"
jq -e '.data.state == "failed" and .data.exit_code == 5' "$TMP/j5.json" >/dev/null && pass "exit-5 job is failed/5" || fail "exit-5 job assertion"
jq -e '.data.state == "succeeded" and .data.exit_code == 0' "$TMP/j0.json" >/dev/null && pass "exit-0 job is succeeded/0" || fail "exit-0 job assertion"
jq -e '.data.error.code == "SYSEMBLE_CANCELLED"' "$TMP/jc.json" >/dev/null && pass "cancelled job has SYSEMBLE_CANCELLED" || fail "cancelled job assertion"
jq -e '.ok == true and .data.exit_code == 5' "$TMP/jw5.json" >/dev/null && pass "job wait exit-5 envelope" || fail "job wait envelope"

# 3. Hard-stop envelope: only ok/error, correct code.
printf '{"ok":false,"error":{"code":"SYSEMBLE_USER_IN_CONTROL"}}\n' >"$TMP/hard.json"
jq -e '.ok == false and .error.code == "SYSEMBLE_USER_IN_CONTROL" and (keys == ["error","ok"])' "$TMP/hard.json" >/dev/null \
  && pass "hard-stop JSON has only ok/error" || fail "hard-stop JSON assertion"

# 4. env up --wait failure envelope.
printf '{"ok":false,"error":{"code":"SYSEMBLE_GUEST_UNREACHABLE"},"data":{"state":"failed"}}\n' >"$TMP/upfail.json"
jq -e '.ok == false and .data.state == "failed"' "$TMP/upfail.json" >/dev/null \
  && pass "env up failure envelope" || fail "env up failure envelope"

# 5. Checkpoint list parent/head assertion.
cat >"$TMP/cps.json" <<'JSON'
{"data":{"checkpoints":[
 {"id":"c1","parent":null,"head":false},
 {"id":"c2","parent":"c1","head":false},
 {"id":"c3","parent":"c2","head":true}
]}}
JSON
jq -e '(.data.checkpoints | length) as $n | ((.data.checkpoints[0].parent == null) and ([range(1;$n) as $i | .data.checkpoints[$i].parent == .data.checkpoints[$i-1].id] | all)) and (.data.checkpoints[-1].head == true)' "$TMP/cps.json" >/dev/null \
  && pass "checkpoint parent chain + head" || fail "checkpoint parent chain"

# 6. /work ownership rule: host file uid/gid equals repo uid/gid.
mkdir -p "$TMP/repo"
printf x >"$TMP/repo/file"
repo_uid=$(file_uid "$TMP/repo"); repo_gid=$(file_gid "$TMP/repo")
new_uid=$(file_uid "$TMP/repo/file"); new_gid=$(file_gid "$TMP/repo/file")
[ -n "$repo_uid" ] && [ "$repo_uid" = "$new_uid" ] && [ "$repo_gid" = "$new_gid" ] \
  && pass "host ownership follows repo dir ($repo_uid:$repo_gid)" || fail "host ownership rule"

# 7. Network-off capability detection.
printf 'serve --help includes --egress\n' >"$TMP/helper-help"
printf '{"dev":{"egress":true}}\n' >"$TMP/manifest-egress"
helper_has=0; grep -q -- '--egress' "$TMP/helper-help" && helper_has=1
manifest_has=$(jq -r '.dev.egress // false' "$TMP/manifest-egress")
[ "$helper_has" -eq 1 ] && [ "$manifest_has" = "true" ] && pass "network-off capability detection" || fail "network-off capability detection"

# 8. Long home path construction is >=120 chars and contains a space.
long_home="$TMP/Library/Application Support/Sysemble/Profiles/Default Profile With Spaces/Home"
[ "${#long_home}" -ge 120 ] || long_home="$long_home/Additional Long Segment"
[ "${#long_home}" -ge 120 ] && printf '%s' "$long_home" | grep -q ' ' \
  && pass "long SYSEMBLE_HOME length=${#long_home}" || fail "long SYSEMBLE_HOME (length=${#long_home})"

# 9. Diff empty-payload assertion.
cat >"$TMP/diff-empty.json" <<'JSON'
{"files":{"added":[],"removed":[],"modified":[]},"packages":{"installed":[],"removed":[],"changed":[]},"services":{"enabled":[],"disabled":[]}}
JSON
jq -e '(.files.added|length)==0 and (.files.modified|length)==0 and (.packages.installed|length)==0 and (.services.enabled|length)==0' "$TMP/diff-empty.json" >/dev/null \
  && pass "empty diff payload assertion" || fail "empty diff payload assertion"

# 10. Diff payload objects (not strings): exactly one package, file and service.
cat >"$TMP/diff-objects.json" <<'JSON'
{"packages":{"installed":[{"name":"hello","version":"2.10-5","arch":"arm64"}],"removed":[],"changed":[]},
 "files":{"added":[],"removed":[],"modified":[{"path":"/etc/hosts","reasons":["size","mtime","content"]}]},
 "services":{"enabled":[{"manager":"systemd","scope":"multi-user.target","unit":"cni-dhcp.service"}],"disabled":[]},
 "accounts":{"users_added":[],"users_removed":[],"users_modified":[],"groups_added":[],"groups_removed":[],"groups_modified":[]},
 "skipped":[]}
JSON
jq -e '
  (.packages.installed | length) == 1 and .packages.installed[0].name == "hello"
  and (.files.modified | length) == 1 and .files.modified[0].path == "/etc/hosts"
  and (.services.enabled | length) == 1 and .services.enabled[0].unit == "cni-dhcp.service"
  and (.services.enabled[0].scope == "multi-user.target")
  and (.accounts.users_added|length)==0 and (.skipped|length)==0' "$TMP/diff-objects.json" >/dev/null \
  && pass "diff object-shape assertion" || fail "diff object-shape assertion"

# 11. Short API socket form.
api=$(printf '/tmp/sysemble-501/api-12345678.sock')
[ "$(printf '%s' "$api" | wc -c | tr -d ' ')" -lt 100 ] && printf '%s' "$api" | grep -Eq '^/tmp/sysemble-[0-9]+/api-[0-9a-f]{8}\.sock$' \
  && pass "short API socket path" || fail "short API socket path"

# 12. New check IDs exist in the main script.
for id in R40 R41 R42 R43 R44 R45 R46 R47 R48 R49 R50 R52 R53 R54 R55 R56 R57 R58 R59 R60 R61 R62 R63 R64 R65 R66 R67 R68 R69 R71; do
  grep -q "check $id " "$ROOT/tools/e2e/runtime_real.sh" || fail "missing check $id"
done
pass "new check ids R40-R71 are wired (R51 is conditional on --long)"

# 13. Timeout guard: a short fake CLI inside $(...) must return promptly and
# leave no orphaned `sleep 120`; a hanging fake CLI must be killed at 2 s.
cat >"$TMP/fake-cli" <<'SH'
#!/bin/sh
case "$1" in
  short) sleep 0.1 ;;
  hang) sleep 30 ;;
  *) exit 2 ;;
esac
SH
chmod +x "$TMP/fake-cli"
short_out=$(
  "$TMP/fake-cli" short & p=$!
  short_start=$(date +%s)
  wait_bounded_pid 120 "$p"
  short_rc=$RC
  short_end=$(date +%s)
  printf '%s %s' "$short_rc" "$((short_end - short_start))"
)
short_elapsed=${short_out#* }
short_rc=${short_out%% *}
[ "$short_elapsed" -lt 2 ] && pass "timeout guard short command returns in ${short_elapsed}s inside command substitution" \
  || fail "timeout guard short command took ${short_elapsed}s"
[ "$(pgrep -f '^sleep 120$' | wc -l | tr -d ' ')" -eq 0 ] && pass "timeout guard leaves no sleep 120 after short command" \
  || fail "timeout guard left a sleep 120"
"$TMP/fake-cli" hang & hang_pid=$!
hang_start=$(date +%s)
wait_bounded_pid 2 "$hang_pid"
hang_rc=$RC
hang_end=$(date +%s)
hang_elapsed=$((hang_end - hang_start))
[ "$hang_rc" -ne 0 ] && [ "$hang_elapsed" -ge 2 ] && [ "$hang_elapsed" -le 5 ] \
  && pass "timeout guard kills a hanging fake CLI after ${hang_elapsed}s (rc=$hang_rc)" \
  || fail "timeout guard hanging command rc=$hang_rc elapsed=${hang_elapsed}s"

# 14. R36 occupant parser: no list fails; exact {a,b} passes; {a,c} fails.
printf '{"error":{"message":"count 2 would become 3 (limit 2); workspace budget"}}\n' >"$TMP/budget-none.json"
printf '{"error":{"message":"count 2 would become 3 (limit 2); occupied by: a (2048 MiB), b (2048 MiB)"}}\n' >"$TMP/budget-ab.json"
printf '{"error":{"message":"count 2 would become 3 (limit 2); occupied by: a (2048 MiB), c (2048 MiB)"}}\n' >"$TMP/budget-ac.json"
budget_occupants_exact "$TMP/budget-none.json" a b c && fail "occupant parser accepted a message without occupants" \
  || pass "occupant parser rejects a message without occupants"
budget_occupants_exact "$TMP/budget-ab.json" a b c && pass "occupant parser accepts exactly {a,b}" \
  || fail "occupant parser rejected exactly {a,b}"
budget_occupants_exact "$TMP/budget-ac.json" a b c && fail "occupant parser accepted {a,c}" \
  || pass "occupant parser rejects {a,c}"

# 15. R22 phase fields: freeze > 0; pause/clone >= 0; clone=0 is valid for
# APFS copy-on-write clones that complete in less than one millisecond.
checkpoint_phases_ok 1 0 2 && pass "checkpoint phase fields accept freeze=1 pause=0 clone=2" \
  || fail "checkpoint phase fields rejected 1/0/2"
checkpoint_phases_ok 5 0 0 && pass "checkpoint phase fields accept clone_ms=0" \
  || fail "checkpoint phase fields rejected clone_ms=0"
checkpoint_phases_ok 0 0 5 && fail "checkpoint phase fields accepted freeze_ms=0" \
  || pass "checkpoint phase fields reject freeze_ms=0"
checkpoint_phases_ok "" 0 1 && fail "checkpoint phase fields accepted missing freeze" \
  || pass "checkpoint phase fields reject missing freeze"
checkpoint_phases_ok 5 -1 0 && fail "checkpoint phase fields accepted negative pause" \
  || pass "checkpoint phase fields reject negative pause"

# 16. R50 duration: 90 s accepts; 1 s rejects.
d=$(job_duration_in_range "2026-12-02T00:00:00Z" "2026-12-02T00:01:30Z" 85 150) \
  && [ "$d" = "90" ] && pass "job duration 90s accepted" \
  || fail "job duration 90s rejected"
d=$(job_duration_in_range "2026-12-02T00:00:00Z" "2026-12-02T00:00:01Z" 85 150) \
  && fail "job duration 1s accepted" \
  || pass "job duration 1s rejected"
# Real 20-minute job evidence from the acceptance run (read-only): 1199 s.
d=$(job_duration_in_range "2026-12-02T08:51:14.778Z" "2026-12-02T09:11:14Z" 1150 1350) \
  && [ "$d" = "1199" ] && pass "20min job duration 1199s accepted" \
  || fail "20min job duration 1199s rejected (got ${d:-none})"
d=$(job_duration_in_range "2026-12-02T00:00:00Z" "2026-12-02T00:00:05Z" 1150 1350) \
  && fail "20min range accepted 5s" \
  || pass "20min range rejects 5s"
d=$(job_duration_in_range "2026-12-02T00:00:00Z" "2026-12-02T00:33:20Z" 1150 1350) \
  && fail "20min range accepted 2000s" \
  || pass "20min range rejects 2000s"

# 16b. What differs between the hosts (lib/host.sh). Both halves give the same
# names, and the checks use them and not the commands of one platform.
main="$ROOT/tools/e2e/runtime_real.sh"
mkdir -p "$TMP/mac" "$TMP/linux"
printf '#!/bin/sh\ncase "$1" in -m) echo arm64 ;; *) echo Darwin ;; esac\n' >"$TMP/mac/uname"
printf '#!/bin/sh\ncase "$1" in -m) echo x86_64 ;; *) echo Linux ;; esac\n' >"$TMP/linux/uname"
chmod +x "$TMP/mac/uname" "$TMP/linux/uname"
names_on() { # host: the functions and the settings that half defines
  env -i PATH="$TMP/$1:$PATH" bash -c '. "$1"; declare -F | awk "{print \$3}"; compgen -v | grep -E "^(HOST_|AWAKE_BY|GUEST_ARCH|SHA256)"' _ "$ROOT/tools/e2e/lib/host.sh" \
    | grep -vx 'guest_route' | sort
}
{ [ -n "$(names_on mac)" ] && [ "$(names_on mac)" = "$(names_on linux)" ]; } \
  && pass "host: both halves define the same names" || fail "host: $(diff <(names_on mac) <(names_on linux) | tr '\n' ' ')"
on_mac() { env -i PATH="$TMP/mac:$PATH" bash -c '. "$1"; shift; "$@"' _ "$ROOT/tools/e2e/lib/host.sh" "$@"; }
on_linux() { env -i PATH="$TMP/linux:$PATH" bash -c '. "$1"; shift; "$@"' _ "$ROOT/tools/e2e/lib/host.sh" "$@"; }
# (`stat -c` and `pgrep` inside `env exec` are the guest's.)
tried=$(printf "$ROOT/tools/e2e/lib/%s_segment.sh " m2 m3 m4 mh mv)
raw=$(grep -nE "stat -f |shasum|pgrep [^|]*(\^/|caffeinate|inhibit)|cp -c|(^|[^_])ssh (-tt )?-i |/sbin/ifconfig|\.build/release|Darwin|sips " "$main" $tried | head -n 3 | tr '\n' ' ')
[ -z "$raw" ] && pass "host: runtime_real.sh and five of its segments leave the platform's commands to lib/host.sh" || fail "host: one of them names a command of one platform: $raw"
# This host's own half, measured against Python.
printf '%4096s' x >"$TMP/repo/sized"; chmod 640 "$TMP/repo/sized"
want=$(python3 -c 'import os,sys; s=os.stat(sys.argv[1]); print(s.st_size, s.st_blocks, s.st_ino, "%o" % (s.st_mode & 0o777), s.st_uid, s.st_gid)' "$TMP/repo/sized")
f="$TMP/repo/sized"
got="$(file_bytes "$f") $(file_blocks "$f") $(file_inode "$f") $(file_mode "$f") $(file_uid "$f") $(file_gid "$f")"
[ "$got" = "$want" ] && pass "host: size, blocks, inode, mode and owner of a file" || fail "host: file facts [$got], expected [$want]"
[ "$($SHA256 "$f" | awk '{print $1}')" = "$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$f")" ] \
  && pass "host: digest of a file" || fail "host: digest of a file"
clone_file "$f" "$TMP/repo/copied" && cmp -s "$f" "$TMP/repo/copied" && pass "host: copy of a file" || fail "host: copy of a file"
sleep 30 & running=$!
{ any_running "" "$running" && any_running "$running"; } && pass "host: a process that runs is seen" || fail "host: a running process was not seen"
kill "$running"; wait "$running" 2>/dev/null
{ ! any_running "$running" && ! any_running; } && pass "host: one that has gone is not" || fail "host: a process that has gone was seen"
# Ended, and its parent (a sleep by now) will not ask.
bash -c 'sleep 0 & echo $! >"$1"; exec sleep 3' _ "$TMP/ended" & parent=$!
sleep 1
on_linux any_running "$(cat "$TMP/ended")" && fail "host: on Linux an ended process nobody asked about was seen" || pass "host: on Linux one that nobody asked about is not"
kill "$parent"; wait "$parent" 2>/dev/null
[ "$(on_mac vm_processes 77)" = 77 ] && pass "host: on a Mac the machine is its helper" || fail "host: Mac helper"
# A helper is found by the whole name of its workspace, and asked for each
# time: one that was noted before a restart has gone.
bash -c 'exec -a "/x/sysemble-vm serve --name dev-of-the-selftest --cpus 2" sleep 30' & one=$!
bash -c 'exec -a "/x/sysemble-vm serve --cpus 2 --name dev-of-the-selftest" sleep 30' & last=$!
bash -c 'exec -a "/x/sysemble-vm serve --name dev-of-the-selftest-2" sleep 30' & other=$!
sleep 0.3
want=$(printf '%s\n%s\n' "$one" "$last" | sort)
for h in mac linux; do
  [ "$(on_$h vm_helpers dev-of-the-selftest | sort)" = "$want" ] && [ "$(on_$h vm_helpers dev-of-the-selftest-2)" = "$other" ] \
    && pass "host: ($h) a workspace's helper is not another's whose name begins the same" || fail "host: ($h) helpers by name"
done
want=$(printf '%s /x/sysemble-vm serve --name dev-of-the-selftest --cpus 2\n%s /x/sysemble-vm serve --cpus 2 --name dev-of-the-selftest\n' "$one" "$last" | sort)
got=$(on_"$(uname -s | sed 's/Darwin/mac/; s/Linux/linux/')" process_lines 'x/sysemble-vm serve .*--name dev-of-the-selftest( |$)' | awk '{print $1, $2, $3, $4, $5, $6, $7}' | sort)
[ "$got" = "$want" ] && pass "host: a process is given with its whole command line" || fail "host: process lines [$got], expected [$want]"
kill "$one" "$last" "$other"; wait "$one" "$last" "$other" 2>/dev/null
# Not this script itself: on a Mac pgrep leaves out those it descends from.
bash -c 'sleep 30 & echo $! >"$1"; wait' _ "$TMP/started" & helper=$!
sleep 0.3
got=$(on_linux vm_processes "$helper"); want=$(printf '%s\n%s' "$helper" "$(cat "$TMP/started")")
[ "$got" = "$want" ] && pass "host: on Linux the machine is its helper and what that started" || fail "host: Linux machine processes [$got], expected [$want]"
kill "$helper" "$(cat "$TMP/started")"; wait "$helper" 2>/dev/null

# The way into a guest: on Linux the ProxyCommand of the workspace's own
# command, whatever stands in the path; on a Mac nothing is added.
w="$TMP/h/workspaces/dev"; mkdir -p "$w/ssh"
printf '#!/bin/sh\nfor a in "$@"; do printf "<%%s>" "$a"; done\n' >"$TMP/linux/ssh"; cp "$TMP/linux/ssh" "$TMP/mac/ssh"; chmod +x "$TMP/linux/ssh" "$TMP/mac/ssh"
cat >"$TMP/command" <<'SH'
ssh -i '/a b/项目/id' -p 22 -o 'ProxyCommand='\''/a b/项目/it'\''\'\'''\''s/sysemble-vm'\'' connect '\''/run/x.sock'\''' dev@192.168.64.200
SH
jq -n --rawfile c "$TMP/command" '{ssh: {command: $c}}' >"$w/workspace.json"
got=$(on_linux guest_ssh "$w/ssh/known_hosts" -i key dev@192.168.64.200 true)
want="<-o><ProxyCommand='/a b/项目/it'\\''s/sysemble-vm' connect '/run/x.sock'><-i><key><dev@192.168.64.200><true>"
[ "$got" = "$want" ] && pass "host: on Linux ssh goes the way of the workspace's own command" || fail "host: Linux ssh [$got], expected [$want]"
got=$(on_mac guest_ssh "$w/ssh/known_hosts" -i key dev@192.168.64.200 true)
[ "$got" = "<-i><key><dev@192.168.64.200><true>" ] && pass "host: on a Mac ssh is called as it is written" || fail "host: Mac ssh [$got]"
printf '{"ssh":{"command":"ssh -i /k -p 22 dev@192.168.64.200"}}\n' >"$w/workspace.json"
got=$(on_linux guest_ssh "$w/ssh/known_hosts" -i key dev@192.168.64.200 true 2>/dev/null); rc=$?
{ [ -z "$got" ] && [ "$rc" -eq 255 ]; } && pass "host: on Linux a workspace that is down is not looked for on the user's network" || fail "host: Linux ssh without a way in rc=$rc [$got]"

# And into the machine of a verdict, by what its helper wrote down.
mkdir -p "$TMP/h/runners/r1"; printf '{"ssh_socket":"/run/a b.sock"}' >"$TMP/h/runners/r1/state.json"
got=$(HELPER=/x/sysemble-vm; env -i HELPER="$HELPER" PATH="$TMP/linux:$PATH" bash -c '. "$1"; shift; "$@"' _ "$ROOT/tools/e2e/lib/host.sh" runner_ssh "$TMP/h/runners/r1" -i key dev@192.168.64.200 true)
[ "$got" = "<-o><ProxyCommand='/x/sysemble-vm' connect '/run/a b.sock'><-i><key><dev@192.168.64.200><true>" ] \
  && pass "host: on Linux the machine of a verdict is reached through its helper" || fail "host: Linux runner ssh [$got]"
printf '{"ssh_socket":null}' >"$TMP/h/runners/r1/state.json"
( sleep 1; printf '{"ssh_socket":"/run/late.sock"}' >"$TMP/h/runners/r1/state.json" ) &
got=$(on_linux runner_ssh "$TMP/h/runners/r1" true); wait
case "$got" in *"connect '/run/late.sock'>"*) pass "host: and waited for when it is not written down yet" ;; *) fail "host: Linux runner ssh, late [$got]" ;; esac
got=$(on_linux runner_ssh "$TMP/h/runners/none" true 2>/dev/null); rc=$?
{ [ -z "$got" ] && [ "$rc" -eq 255 ]; } && pass "host: but not when the machine has gone" || fail "host: Linux runner ssh without a machine rc=$rc [$got]"
got=$(on_mac runner_ssh "$TMP/h/runners/r1" -i key dev@192.168.64.200 true)
[ "$got" = "<-i><key><dev@192.168.64.200><true>" ] && pass "host: on a Mac by its address" || fail "host: Mac runner ssh [$got]"
printf 'P6\n2 1\n255\nabcdef' >"$TMP/two.ppm"
ppm_to_png "$TMP/two.ppm" "$TMP/two.png" && [ "$(head -c 4 "$TMP/two.png" | od -An -tx1 | tr -d ' \n')" = 89504e47 ] \
  && pass "host: a PPM becomes a PNG" || fail "host: PPM to PNG"

# After R69: everything on a Mac, on Linux what was asked for.
eval "$(sed -n '/^later_segments() {/,/^}/p' "$main")"
later() { ( HOST_OS=$1 ONLY=$2 M2_ONLY=${3:-0} M3_ONLY=0 M4_ONLY=0; later_segments ); }
{ later Darwin "" && later Darwin R05 && ! later Linux "" && ! later Linux R05,R69 && later Linux R05,R101 && later Linux MP && later Linux "" 1; } \
  && pass "host: on Linux the segments after R69 wait to be asked for" || fail "host: later segments"

# 17. The M2 segment: its file helpers, without a virtual machine.
m2tool() { python3 "$ROOT/tools/e2e/lib/m2_tool.py" "$@"; }
m2fix="$ROOT/tools/e2e/fixtures/m2"
mkdir -p "$TMP/m2/cache" "$TMP/m2/src"
printf 'the material\n' >"$TMP/m2/src/thing"
m2sha=$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$TMP/m2/src/thing")
cat >"$TMP/m2/manifest.json" <<JSON
{"materials": [
  {"name": "thing", "sha256": "$m2sha", "bytes": 13, "url": "file://$TMP/m2/src/thing"},
  {"name": "other", "sha256": "$(printf '%064d' 0)", "bytes": 13, "url": "file://$TMP/m2/src/thing"},
  {"name": "later", "sha256": null, "bytes": null, "url": null}
]}
JSON
m2tool material "$TMP/m2/manifest.json" thing "$TMP/m2/cache" >/dev/null 2>&1; rc=$?
{ [ "$rc" -eq 3 ] && [ -z "$(ls "$TMP/m2/cache")" ]; } && pass "M2 material: not cached and not fetched without being asked (rc 3)" || fail "M2 material absent rc=$rc"
got=$(SYSEMBLE_E2E_FETCH=1 m2tool material "$TMP/m2/manifest.json" thing "$TMP/m2/cache" 2>/dev/null); rc=$?
{ [ "$rc" -eq 0 ] && [ "$got" = "$TMP/m2/cache/$m2sha" ] && cmp -s "$got" "$TMP/m2/src/thing"; } && pass "M2 material: fetched when asked, stored under its digest" || fail "M2 material fetch rc=$rc got=$got"
got=$(m2tool material "$TMP/m2/manifest.json" thing "$TMP/m2/cache" 2>/dev/null); rc=$?
{ [ "$rc" -eq 0 ] && [ "$got" = "$TMP/m2/cache/$m2sha" ]; } && pass "M2 material: found in the cache" || fail "M2 material cache hit rc=$rc"
SYSEMBLE_E2E_FETCH=1 m2tool material "$TMP/m2/manifest.json" other "$TMP/m2/cache" >/dev/null 2>&1; rc=$?
{ [ "$rc" -eq 1 ] && [ "$(ls "$TMP/m2/cache" | wc -l | tr -d ' ')" = "1" ]; } && pass "M2 material: a download with the wrong digest is refused and leaves nothing" || fail "M2 material wrong digest rc=$rc: $(ls "$TMP/m2/cache" | tr '\n' ' ')"
# Same length, other content: only the digest can tell (a shorter file would
# be caught by the size alone).
printf 'the materiaL\n' >"$TMP/m2/cache/$m2sha"
m2tool material "$TMP/m2/manifest.json" thing "$TMP/m2/cache" >/dev/null 2>&1; rc=$?
{ [ "$rc" -eq 1 ] && [ "$(wc -c <"$TMP/m2/cache/$m2sha" | tr -d ' ')" = "13" ]; } && pass "M2 material: a cached file of the right size with other content is refused" || fail "M2 material tampered cache rc=$rc"
printf 'changed\n' >"$TMP/m2/cache/$m2sha"
m2tool material "$TMP/m2/manifest.json" thing "$TMP/m2/cache" >/dev/null 2>&1; rc=$?
[ "$rc" -eq 1 ] && pass "M2 material: a cached file of the wrong size is refused" || fail "M2 material short cache rc=$rc"
m2tool material "$TMP/m2/manifest.json" later "$TMP/m2/cache" >/dev/null 2>&1; rc=$?
[ "$rc" -eq 3 ] && pass "M2 material: no digest in the manifest means absent" || fail "M2 material without digest rc=$rc"
jq -e '[.materials[] | select(.name == "cloud")] | length == 1 and (.[0].sha256 | test("^[0-9a-f]{64}$")) and (.[0].bytes > 0) and (.[0].url | test("/[0-9]{8}-[0-9]+/"))' "$m2fix/manifest.json" >/dev/null \
  && pass "M2 manifest: the cloud image has a digest, a size and an address in a dated directory" || fail "M2 manifest cloud entry"

printf 's3cret\n' >"$TMP/m2/pw"; printf 'one\n  two\n' >"$TMP/m2/block"
printf 'a: "@PW@"\nb:\n    @BLOCK@\nc: @PW@\n' >"$TMP/m2/tpl"
m2tool fill "$TMP/m2/tpl" "$TMP/m2/filled" "PW=$TMP/m2/pw" "BLOCK=$TMP/m2/block"
[ "$(cat "$TMP/m2/filled")" = "$(printf 'a: "s3cret"\nb:\n    one\n      two\nc: s3cret\n')" ] && pass "M2 fill: values in place, a block keeps its indentation" || fail "M2 fill: $(tr '\n' '|' <"$TMP/m2/filled")"
[ "$(ls -l "$TMP/m2/filled" | cut -c1-10)" = "-rw-------" ] && pass "M2 fill: the result is readable by its owner only" || fail "M2 fill mode $(ls -l "$TMP/m2/filled" | cut -c1-10)"
for f in "$m2fix/seed/user-data.in" "$m2fix/targets/text.yaml.in" "$m2fix/targets/graphic.yaml.in"; do
  grep -q '@PASSWORD@' "$f" || fail "M2 fixtures: $f has no @PASSWORD@ marker"
done
if grep -rnE 'password: *"?[A-Za-z0-9]' "$m2fix" | grep -v '@PASSWORD@' >/dev/null; then fail "M2 fixtures hold a literal password"; else pass "M2 fixtures hold no literal password"; fi

python3 - "$TMP/m2" <<'PY'
import struct, sys, zlib
root = sys.argv[1]
def chunk(kind, body): return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
def png(path, width, height, pixel, alpha=False):
    raw = b""
    for y in range(height):
        raw += b"\x00" + b"".join(bytes(pixel(x, y)) + (b"\xff" if alpha else b"") for x in range(width))
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6 if alpha else 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
colour = lambda x, y: (x * 7 % 256, y * 11 % 256, (x + y) % 256)
png(root + "/whole.png", 12, 8, colour)
png(root + "/part.png", 12, 8, lambda x, y: colour(3 + x // 2, 2 + y // 2), alpha=True)
png(root + "/wrong.png", 12, 8, lambda x, y: colour(3 + x // 2, 2 + y // 2) if (x, y) != (11, 7) else (0, 0, 1))
png(root + "/small.png", 6, 4, lambda x, y: colour(3 + x, 2 + y))
PY
m2tool pixels "$TMP/m2/whole.png" "$TMP/m2/part.png" 3 2 6 4 2 >/dev/null 2>&1 && pass "M2 pixels: a region enlarged twice matches" || fail "M2 pixels equal"
m2tool pixels "$TMP/m2/whole.png" "$TMP/m2/wrong.png" 3 2 6 4 2 >/dev/null 2>&1; rc=$?
[ "$rc" -eq 1 ] && pass "M2 pixels: one wrong pixel is found" || fail "M2 pixels wrong pixel rc=$rc"
m2tool pixels "$TMP/m2/whole.png" "$TMP/m2/small.png" 3 2 6 4 2 >/dev/null 2>&1; rc=$?
[ "$rc" -eq 1 ] && pass "M2 pixels: a part of the wrong size is refused" || fail "M2 pixels wrong size rc=$rc"

cat >"$TMP/m2/job.json" <<'JSON'
{"ok": true, "data": {"started_at": "2026-12-05T10:00:00.000Z", "finished_at": "2026-12-05T10:01:30.500Z", "result": {"runs": [
  {"steps": [{"started_at": "2026-12-05T10:00:21.000Z", "finished_at": "2026-12-05T10:00:40.000Z"}, {"started_at": null, "finished_at": null}]},
  {"steps": [{"started_at": "2026-12-05T10:00:45.000Z", "finished_at": "2026-12-05T10:01:26.000Z"}]}]}}}
JSON
[ "$(m2tool overhead "$TMP/m2/job.json")" = "21.0 4.5 25.5" ] && pass "M2 overhead: before the first step plus after the last, over all executions" || fail "M2 overhead: $(m2tool overhead "$TMP/m2/job.json" 2>&1)"
sed 's/10:00:21.000Z/09:59:00.000Z/' "$TMP/m2/job.json" >"$TMP/m2/job-bad.json"
m2tool overhead "$TMP/m2/job-bad.json" >/dev/null 2>&1; rc=$?
[ "$rc" -eq 1 ] && pass "M2 overhead: times out of order are not turned into a number" || fail "M2 overhead out of order rc=$rc"
printf 'abcdefx' >"$TMP/m2/cut"; m2tool resize "$TMP/m2/cut" 6
[ "$(cat "$TMP/m2/cut")" = "abcdef" ] && pass "M2 resize cuts a file back" || fail "M2 resize"

seg="$ROOT/tools/e2e/lib/m2_segment.sh"
# The Mac's /bin/bash is 3.2 and reads less than a newer bash on PATH.
parsed=1
for sh in /bin/bash bash; do
  command -v "$sh" >/dev/null 2>&1 || continue
  "$sh" -n "$seg" 2>/dev/null && "$sh" -n "$ROOT/tools/e2e/runtime_real.sh" 2>/dev/null || parsed=0
done
[ "$parsed" -eq 1 ] && pass "M2 segment and the main script parse with /bin/bash and with bash" || fail "M2 segment or the main script does not parse"
missing=""
for n in $(seq 100 124); do
  grep -q "^r$n() {" "$seg" || missing="$missing r$n()"
  [ "$n" -eq 100 ] && continue
  [ "$(grep -c "m2_check R$n \"[^\"]*\" r$n\$" "$seg")" = "1" ] || missing="$missing R$n-not-listed-once"
done
[ -z "$missing" ] && pass "M2 segment: R100 to R124 each have their function and are run once" || fail "M2 segment:$missing"
if grep -nE 'compact|not in this' "$seg" >/dev/null; then fail "M2 segment has a shortened path"; else pass "M2 segment has no shortened path"; fi

# 18. The M3 segment: it parses, and each check has its function and is run once.
seg3="$ROOT/tools/e2e/lib/m3_segment.sh"
parsed=1
for sh in /bin/bash bash; do
  command -v "$sh" >/dev/null 2>&1 || continue
  "$sh" -n "$seg3" 2>/dev/null || parsed=0
done
sh -n "$ROOT/tools/e2e/fixtures/m3/isolation.sh" 2>/dev/null || parsed=0
[ "$parsed" -eq 1 ] && pass "M3 segment and its probe script parse" || fail "M3 segment or its probe script does not parse"
missing=""
for n in 200 $(seq 201 211) $(seq 220 224); do
  grep -q "^r$n() {" "$seg3" || missing="$missing r$n()"
  [ "$n" -eq 200 ] && continue
  [ "$(grep -c "m3_check R$n \"[^\"]*\" r$n\$" "$seg3")" = "1" ] || missing="$missing R$n-not-listed-once"
done
[ -z "$missing" ] && pass "M3 segment: R200 to R211 and R220 to R224 each have their function and are run once" || fail "M3 segment:$missing"

# MP segment: it parses, each check is run once, and the judge of R504 tells
# the pointer events it should see from ones it should not.
segp="$ROOT/tools/e2e/lib/mp_segment.sh"
bash -n "$segp" 2>/dev/null && python3 -m py_compile "$ROOT/tools/e2e/fixtures/mp/mp-events.py" 2>/dev/null \
  && pass "MP segment and its reader parse" || fail "MP segment or its reader does not parse"
missing=""
for n in $(seq 501 524); do
  grep -q "^r$n() {" "$segp" || missing="$missing r$n()"
  [ "$(grep -c "mp_check R$n \"[^\"]*\" r$n\$" "$segp")" = "1" ] || missing="$missing R$n-not-listed-once"
done
grep -q '^r500() {' "$segp" || missing="$missing r500()"
[ -z "$missing" ] && pass "MP segment: R500 to R524 each have their function and are run once" || fail "MP segment:$missing"
segb="$ROOT/tools/e2e/lib/mp2b_segment.sh"
missing=""
bash -n "$segb" 2>/dev/null || missing=" does not parse"
for n in $(seq 530 539); do
  grep -q "^r$n() {" "$segb" || missing="$missing r$n()"
  [ "$(grep -c "mp_check R$n \"[^\"]*\" r$n\$" "$segb")" = "1" ] || missing="$missing R$n-not-listed-once"
done
grep -qF '. "$ROOT/tools/e2e/lib/mp2b_segment.sh"' "$ROOT/tools/e2e/runtime_real.sh" || missing="$missing not-sourced"
[ "$(grep -c '^  mp2b_checks$' "$segp")" = 1 ] || missing="$missing not-run"
[ -z "$missing" ] && pass "MP2b checks: R530 to R539 each have their function, are run once and are wired in" || fail "MP2b checks:$missing"
python3 - "$TMP/mp-ok.txt" "$TMP/mp-bad.txt" <<'PY'
import sys
w, h = 1280, 800
def at(px, size): return int((px + 0.5) * 32768 / size)
lines = ["MP-EV-READY /dev/input/event3 0 32767 0 32767"]
for px, py in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1), (w // 2, h // 2)]:
    lines += ["E 3 0 %d" % at(px, w), "E 3 1 %d" % at(py, h), "E 0 0 0"]
good = lines + ["E 1 272 1", "E 0 0 0", "E 1 272 0", "E 0 0 0", "E 2 8 -1", "E 2 11 -120", "E 0 0 0", "E 2 8 -1", "E 2 11 -120", "E 0 0 0", "MP-EV-END"]
open(sys.argv[1], "w").write("\n".join(good) + "\n")
# Off by twenty pixels at the far corner, and no release.
bad = [l.replace("E 3 0 %d" % at(w - 1, w), "E 3 0 %d" % at(w - 21, w)) for l in lines] + ["E 1 272 1", "E 0 0 0", "MP-EV-END"]
open(sys.argv[2], "w").write("\n".join(bad) + "\n")
PY
ok=$(python3 "$ROOT/tools/e2e/fixtures/mp/mp-events-check.py" "$TMP/mp-ok.txt" 1280 800)
bad=$(python3 "$ROOT/tools/e2e/fixtures/mp/mp-events-check.py" "$TMP/mp-bad.txt" 1280 800)
case "$ok" in OK*) pass "MP pointer judge accepts the expected events" ;; *) fail "MP pointer judge: $ok" ;; esac
case "$bad" in BAD*"(1279,0)"*"no left release"*) pass "MP pointer judge names a wrong corner and a missing release" ;; *) fail "MP pointer judge: $bad" ;; esac

# OF segment: it parses, it is wired in, each check has its function, and its
# judges tell this machine and its virtual network from elsewhere.
segf="$ROOT/tools/e2e/lib/of_segment.sh"
offix="$ROOT/tools/e2e/fixtures/of"
parsed=1
for sh in /bin/bash bash; do
  command -v "$sh" >/dev/null 2>&1 || continue
  "$sh" -n "$segf" 2>/dev/null || parsed=0
done
for py in "$offix/serial-disk.py"; do
  python3 -c 'import ast,sys; ast.parse(open(sys.argv[1]).read())' "$py" 2>/dev/null || parsed=0
done
[ "$parsed" -eq 1 ] && pass "OF segment and its fixtures parse" || fail "OF segment or a fixture does not parse"
missing=""
for n in $(seq 800 809); do grep -q "^r$n() {" "$segf" || missing="$missing r$n()"; done
[ "$(grep -c 'then of_segment_run; fi$' "$ROOT/tools/e2e/runtime_real.sh")" = 1 ] || missing="$missing not-wired-in"
[ "$(sed 's/;.*//' "$offix/deny-outbound.sb" | tr -cd '(' | wc -c)" = "$(sed 's/;.*//' "$offix/deny-outbound.sb" | tr -cd ')' | wc -c)" ] || missing="$missing profile-unbalanced"
[ -z "$missing" ] && pass "OF segment: R800 to R809 are there and wired in" || fail "OF segment:$missing"
# shellcheck source=tools/e2e/lib/of_segment.sh
of_judged() { # judge input expected description
  local said; said=$( . "$segf"; printf '%b' "$2" | "$1" 192.168.64. )
  [ "$said" = "$3" ] && pass "OF judge: $4" || fail "OF judge: $4: said [$said], expected [$3]"
}
deny='kernel: (Sandbox) Sandbox: ssh(12) deny(1) network-outbound'
of_judged of_judge_denials "$deny 192.168.64.200\n$deny 127.0.0.1:80\n$deny /private/tmp/x.sock\n" "" "refusals on this machine are none"
of_judged of_judge_denials "$deny 192.0.2.1:443\n$deny 192.168.64.200:80\n" "192.0.2.1:443 " "an address elsewhere is named"
of_judged of_judge_denials "$deny /private/var/run/mDNSResponder\n" "a name look-up (/private/var/run/mDNSResponder) " "a name look-up is an attempt"
of_judged of_judge_denials "$deny remote:*:443\n" "remote:*:443 " "a refusal the log names by its port only is an attempt"
# A refused ping is told by its process id: to a machine it is explained, elsewhere or unknown it stays.
printf '41 -c 1 -W 1000 192.168.64.200\n42 -c 1 -W 1000 203.0.113.9\n' >"$TMP/of-pings"
of_pings() { ( . "$segf"; printf '%s\n' "$1" | of_explain_pings 192.168.64. "$TMP/of-pings" | of_judge_denials 192.168.64. ); }
ping_deny='kernel: Sandbox: ping(%s) deny(1) network-outbound remote:*:0\n'
got=$(of_pings "$(printf "$ping_deny" 41)")
if [ -z "$got" ]; then pass "OF judge: a refused ping to a machine is explained"; else fail "OF judge: a refused ping to a machine gave [$got]"; fi
got=$(of_pings "$(printf "$ping_deny" 42)")
if [ "$got" = "remote:*:0 " ]; then pass "OF judge: a refused ping elsewhere stays an attempt"; else fail "OF judge: a refused ping elsewhere gave [$got]"; fi
got=$(of_pings "$(printf "$ping_deny" 43)")
if [ "$got" = "remote:*:0 " ]; then pass "OF judge: a refused ping nobody recorded stays an attempt"; else fail "OF judge: an unrecorded ping gave [$got]"; fi
of_judged of_judge_connections "p1\nn192.168.64.1:5->192.168.64.200:22\nn*:80\nn127.0.0.1:1->127.0.0.1:2\n" "" "connections to the machines"
of_judged of_judge_connections "n10.0.0.2:5->203.0.113.9:22\n" "203.0.113.9:22 " "a connection elsewhere on the port the profile lets through"
# As the command line gives it: its own checks, and the runtime's under `runtime`.
of_doctor() { printf '{"data":{"checks":[{"name":"runtime","detail":"ready"}],"runtime":{"checks":[{"name":"runtime-offline","detail":"%s"}]}}}' "$1" >"$TMP/of-doctor.json"; ( . "$segf"; of_judge_doctor "$TMP/of-doctor.json" ); }
[ -z "$(of_doctor 'offline (SYSEMBLE_OFFLINE is set); since the runtime started: 0 way(s) to the outside opened, 2 refused')" ] \
  && [ -n "$(of_doctor 'offline (SYSEMBLE_OFFLINE is set); since the runtime started: 1 way(s) to the outside opened, 2 refused')" ] \
  && [ -n "$(of_doctor 'not offline; since the runtime started: 0 way(s) to the outside opened, 0 refused')" ] \
  && pass "OF judge: what doctor counts" || fail "OF judge: what doctor counts"

# MV segment: it parses, it is wired in, each check is run once, and its
# judges tell right answers from wrong ones. mv_segment_selftest.sh runs the
# segment against a stand-in runtime.
segv="$ROOT/tools/e2e/lib/mv_segment.sh"
mvfix="$ROOT/tools/e2e/fixtures/mv"
parsed=1
for sh in /bin/bash bash; do
  command -v "$sh" >/dev/null 2>&1 || continue
  "$sh" -n "$segv" 2>/dev/null || parsed=0
done
sh -n "$mvfix/desktop-window.sh" 2>/dev/null || parsed=0
python3 -m py_compile "$mvfix/mv-click-check.py" "$mvfix/mv-frame-rate.py" "$mvfix/fake_runtime.py" 2>/dev/null || parsed=0
[ "$parsed" -eq 1 ] && pass "MV segment and its fixtures parse" || fail "MV segment or a fixture does not parse"
missing=""
for n in $(seq 601 621); do
  grep -q "^r$n() {" "$segv" || missing="$missing r$n()"
  [ "$(grep -c "mv_check R$n \"[^\"]*\" r$n\$" "$segv")" = "1" ] || missing="$missing R$n-not-listed-once"
done
grep -q '^r600() {' "$segv" || missing="$missing r600()"
# Every check from R610 on asks for the switch before anything else.
for n in $(seq 610 621); do
  [ "$(grep -A1 "^r$n() {" "$segv" | tail -n 1 | grep -c '^  mv_stage ')" = 1 ] || missing="$missing r$n-without-the-switch"
done
[ -z "$missing" ] && pass "MV segment: R600 to R621 each have their function and are run once, R610 to R621 behind the switch" || fail "MV segment:$missing"
main="$ROOT/tools/e2e/runtime_real.sh"
{ grep -qF '. "$ROOT/tools/e2e/lib/mv_segment.sh"' "$main" && [ "$(grep -c 'then mv_segment_run; fi$' "$main")" = 1 ] \
  && grep -qF -- '--on-screen) ON_SCREEN=1; shift ;;' "$main"; } \
  && pass "MV segment is wired into runtime_real.sh" || fail "MV segment is not wired in"

jqr() { jq -r "$1" "$2" 2>/dev/null; }
# shellcheck source=tools/e2e/lib/mv_segment.sh
. "$segv"
judge() { # what expected-part said ('' for nothing to complain about)
  if { [ -z "$2" ] && [ -z "$3" ]; } || { [ -n "$2" ] && case "$3" in *"$2"*) true ;; *) false ;; esac; }; then
    pass "MV judge: $1"
  else
    fail "MV judge: $1: said [$3], expected [$2]"
  fi
}
cat >"$TMP/mv-env.json" <<'JSON'
{"ok":true,"data":{"display":{"width":1280,"height":800,"window_open":true,"fullscreen":false,"resizes":false,"current_width":1280,"current_height":800,"window_known":true,"window_as_of":"2026-12-24T10:00:00.123Z"}}}
JSON
printf '{"ok":true,"data":{"window":{"known":false,"as_of":"2026-12-24T10:00:00.123Z","open":false,"fullscreen":false,"resizes":false,"current_width":1024,"current_height":768}}}\n' >"$TMP/mv-target.json"
printf '{"ok":true,"data":{"state":"ready"}}\n' >"$TMP/mv-none.json"
state=$(mv_window_of env "$TMP/mv-env.json")
judge "an open window of a workspace" "" "$(mv_judge_window "$state" true false 1280 800)"
judge "a window that should be closed" "open=true, expected false" "$(mv_judge_window "$state" false false 1280 800)"
judge "full screen that did not happen" "fullscreen=false, expected true" "$(mv_judge_window "$state" true true 1280 800)"
state=$(mv_window_of target "$TMP/mv-target.json")
judge "a state that is not known" "known=false" "$(mv_judge_window "$state" false false 1024 768)"
judge "another current size" "current size 1024x768, expected 1280x800" "$(mv_judge_window "$state" false false 1280 800)"
judge "a status without a display" "known=null" "$(mv_judge_window "$(mv_window_of env "$TMP/mv-none.json")" false false 1280 800)"

printf '{"error":{"code":"SYSEMBLE_INVALID_ARGUMENT","message":"m","next":"先接管"}}\n' >"$TMP/mv-row5.json"
printf '{"error":{"code":"SYSEMBLE_INVALID_ARGUMENT","message":"m","next":"n","details":{"method":"target.window","backend":"emulated","package":null,"available":"never"}}}\n' >"$TMP/mv-row4b.json"
printf '{"result":{"open":true}}\n' >"$TMP/mv-opened.json"
details='{"available":"never","backend":"emulated","method":"target.window","package":null}'
judge "the refusal of a user without control" "" "$(mv_judge_refusal "$TMP/mv-row5.json" SYSEMBLE_INVALID_ARGUMENT '先接管' '' null)"
judge "a refusal with another code" "expected SYSEMBLE_USER_IN_CONTROL" "$(mv_judge_refusal "$TMP/mv-row5.json" SYSEMBLE_USER_IN_CONTROL)"
judge "a refusal with another next" "next=[先接管]" "$(mv_judge_refusal "$TMP/mv-row5.json" SYSEMBLE_INVALID_ARGUMENT 'n')"
judge "the details of an emulated target's refusal" "" "$(mv_judge_refusal "$TMP/mv-row4b.json" SYSEMBLE_INVALID_ARGUMENT n m "$details")"
judge "missing details" "details=null" "$(mv_judge_refusal "$TMP/mv-row5.json" SYSEMBLE_INVALID_ARGUMENT '' '' "$details")"
judge "a success where a refusal belongs" "code=[]" "$(mv_judge_refusal "$TMP/mv-opened.json" SYSEMBLE_USER_IN_CONTROL)"

rows='[{"seq":7,"session":"ui:window","actor":"user","method":"env.window","target":"mv-1","summary":"进入全屏","result":"ok"},{"seq":9,"session":"ui:window","actor":"user","method":"env.window","target":"mv-1","summary":"退出全屏","result":"ok"}]'
judge "the two rows of full screen" "" "$(mv_judge_rows "$rows" env.window ui:window user mv-1 进入全屏 退出全屏)"
judge "a row too many" "history says" "$(mv_judge_rows "$rows" env.window ui:window user mv-1 进入全屏)"
judge "a row of another workspace" "row 7 is" "$(mv_judge_rows "$rows" env.window ui:window user mv-2 进入全屏 退出全屏)"
judge "no rows where none belong" "" "$(mv_judge_rows '[]' env.window ui:window user mv-1)"
judge "a history that could not be read" "not history rows" "$(mv_judge_rows '' env.window ui:window user mv-1)"
[ "$(mv_event_digest close window)" = "$(python3 -c 'import hashlib,json; print(hashlib.sha256(json.dumps({"kind":"close","cause":"window"},sort_keys=True,separators=(",",":")).encode()).hexdigest())')" ] \
  && pass "MV event digest is over the canonical JSON" || fail "MV event digest"

printf 'one\nTwo' >"$TMP/mv-text"
judge "a text whose line end arrived as Enter" "" "$(mv_judge_typed "$TMP/mv-text" 6f6e650d54776f)"
judge "a lost character" "received 6 characters, expected 7; the first difference is at 1" "$(mv_judge_typed "$TMP/mv-text" 6f650d54776f)"
judge "a character too many" "received 8 characters" "$(mv_judge_typed "$TMP/mv-text" 6f6e650d54776f56)"
judge "a small letter for a capital" "difference is at 4" "$(mv_judge_typed "$TMP/mv-text" 6f6e650d74776f)"
: >"$TMP/mv-nothing"
judge "nothing typed" "" "$(mv_judge_typed "$TMP/mv-nothing" "")"
judge "one byte where none belongs" "received 1 characters" "$(mv_judge_typed "$TMP/mv-nothing" 06)"
judge "20 changes a second" "" "$(mv_judge_rate 20)"
judge "19.9 changes a second" "at least 20" "$(mv_judge_rate 19.9)"
judge "a rate that is no number" "not a number" "$(mv_judge_rate many)"
mv_long_text "$TMP/mv-long"
[ "$(wc -c <"$TMP/mv-long" | tr -d ' ')" = 600 ] && [ "$(fold -b -w1 "$TMP/mv-long" | LC_ALL=C sort -u | wc -l | tr -d ' ')" = 95 ] \
  && pass "MV long text: 600 characters, all 95 of the table" || fail "MV long text"
button=$(mv_button_pixels 1280 800 50 160 25 74)
[ "$button" = "584 368 679 415" ] && pass "MV button: cells to pixels" || fail "MV button: $button"
{
  # As the serial console gives it: the reader is in the background, so the
  # shell's prompt stands before its first line.
  printf 'mp-events 60 & MVE=$!\r\n\033[?2004l\r\n[1] 613\r\n'
  printf '\033[?2004hroot@localhost:~# MP-EV-READY /dev/input/event3 0 32767 0 32767\r\n'
  printf 'E 3 0 16192\r\nE 3 1 16076\r\nE 1 272 1\r\nE 0 0 0\r\nE 1 272 0\r\nE 0 0 0\r\n'
} >"$TMP/mv-click.txt"
# shellcheck disable=SC2086 # the four pixels are four arguments
case "$(python3 "$mvfix/mv-click-check.py" "$TMP/mv-click.txt" 1280 800 $button 1)" in OK*) pass "MV click judge accepts a click on the button" ;; *) fail "MV click judge refused a hit" ;; esac
# shellcheck disable=SC2086
case "$(python3 "$mvfix/mv-click-check.py" "$TMP/mv-click.txt" 1280 800 $button 2)" in BAD*"1 left press"*) pass "MV click judge misses a second click" ;; *) fail "MV click judge accepted one click for two" ;; esac
case "$(python3 "$mvfix/mv-click-check.py" "$TMP/mv-click.txt" 1280 800 0 0 95 47 1)" in BAD*"(632,392) is outside"*) pass "MV click judge names a miss" ;; *) fail "MV click judge accepted a miss" ;; esac

# 19. The clean-up of an interrupted run: read-only evidence goes, and what
# lies outside the run's own tree, behind a link, keeps its mode.
own="$TMP/own" outside="$TMP/outside"
mkdir -p "$own/m3/home/evidence/e1/serial" "$own/mp/home/evidence/e2/shut/in" "$outside/kept"
printf 'log\n' >"$own/m3/home/evidence/e1/serial/a.log"; printf 'x\n' >"$outside/kept/file"
ln -s "$outside" "$own/m3/home/evidence/e1/away"
ln -s "$outside" "$TMP/own-link"
chmod 400 "$own/m3/home/evidence/e1/serial/a.log"
chmod 500 "$own/m3/home/evidence/e1/serial" "$own/m3/home/evidence/e1" "$own/m3/home/evidence" "$outside/kept" "$outside"
chmod 000 "$own/mp/home/evidence/e2/shut"
own_tree_writable "$TMP/own-link"
own_tree_writable "$own"
left=$(find -P "$own" -type d ! -perm -700)
[ -z "$left" ] && pass "clean-up: every directory of the run's tree is writable again" || fail "clean-up: still read-only: $left"
[ "$(ls -ld "$outside" "$outside/kept" | cut -c1-10 | sort -u)" = "dr-x------" ] \
  && pass "clean-up: nothing behind a link was changed" || fail "clean-up changed what is outside: $(ls -ld "$outside" "$outside/kept")"
rm -rf "$own" 2>"$TMP/own.err"
{ [ ! -e "$own" ] && [ ! -s "$TMP/own.err" ] && [ -f "$outside/kept/file" ]; } \
  && pass "clean-up: the tree is removed, what the link names is not" || fail "clean-up: $(head -n 2 "$TMP/own.err" | tr '\n' ' ')"
chmod 700 "$outside" "$outside/kept"
own_tree_writable ""; own_tree_writable "$TMP/never-was" && pass "clean-up: no tree, nothing to do" || fail "clean-up without a tree"
{ grep -A14 '^cleanup() {' "$ROOT/tools/e2e/runtime_real.sh" | grep -q 'own_tree_writable "\$TMP"'; } \
  && pass "clean-up: runtime_real.sh uses it" || fail "runtime_real.sh does not use own_tree_writable"

# 20. The search for a secret in the files of a home (R428).
fb="$TMP/fb"; mkdir -p "$fb/home/sub" "$fb/out"
python3 - "$fb" <<'PY'
import os
import sys

home = sys.argv[1] + "/home/"
needle = b"tok-0123456789abcdef"
block = 8 << 20


def sparse(name, size, writes):
    with open(home + name, "wb") as f:
        f.truncate(size)
        for at, what in writes:
            f.seek(at)
            f.write(what)


with open(home + "sub/log", "wb") as f:
    f.write(b"a line\n" + needle + b"\nanother\n")
sparse("sub/in-the-middle.img", 6 << 30, [(3 << 30, needle)])
sparse("at-the-end.img", 2 << 30, [((2 << 30) - len(needle), needle)])
# Across two blocks as they are read, in a file read whole and in a part of a
# large one.
sparse("across-small", 2 * block, [(block - 7, needle)])
sparse("across-large.img", 1 << 30, [(0, b"x" * (3 * block)), (2 * block - 7, needle)])
# What is not it: all but the last byte, the halves on both sides of a hole.
sparse("almost.img", 1 << 30, [(5 << 20, needle[:-1] + b"X")])
sparse("halves.img", 1 << 30, [((64 << 20) - 10, needle[:10]), (512 << 20, needle[10:])])
sparse("nothing.img", 6 << 30, [])
with open(sys.argv[1] + "/out/kept", "wb") as f:
    f.write(needle)
os.symlink("../out", home + "a-link")
os.symlink("../out/kept", home + "a-file-link")
os.mkfifo(home + "a-pipe")
PY
found=$(printf 'tok-0123456789abcdef' | python3 "$ROOT/tools/e2e/lib/find_bytes.py" "$fb/home" 2>"$TMP/fb.err"; echo "rc=$?")
want=$(printf '%s\n' "$fb/home/across-large.img" "$fb/home/across-small" "$fb/home/at-the-end.img" "$fb/home/sub/in-the-middle.img" "$fb/home/sub/log" "rc=0")
[ "$found" = "$want" ] && pass "secret search: every file that has it, and no other" || fail "secret search: found [$found] $(head -c 200 "$TMP/fb.err")"
found=$(printf 'tok-of-somebody-else' | python3 "$ROOT/tools/e2e/lib/find_bytes.py" "$fb/home" 2>&1; echo "rc=$?")
[ "$found" = "rc=0" ] && pass "secret search: nothing where there is none" || fail "secret search: found [$found]"
python3 "$ROOT/tools/e2e/lib/find_bytes.py" "$fb/home" </dev/null >/dev/null 2>&1 && fail "secret search: looked for nothing" || pass "secret search: refuses to look for nothing"
printf 'x' | python3 "$ROOT/tools/e2e/lib/find_bytes.py" "$fb/no-such" >/dev/null 2>&1 && fail "secret search: a directory that is not there is clean" || pass "secret search: refuses a directory that is not there"
if [ "$(id -u)" -ne 0 ]; then
  chmod 000 "$fb/home/sub/log"
  printf 'tok-of-somebody-else' | python3 "$ROOT/tools/e2e/lib/find_bytes.py" "$fb/home" >/dev/null 2>"$TMP/fb.err"
  { [ $? -eq 3 ] && grep -q 'sub/log' "$TMP/fb.err"; } && pass "secret search: says which file it could not read" || fail "secret search: an unreadable file passed for a clean one"
fi
rm -rf "$fb"

# 21. R502 reads the typed line back: a picture with the cursor in it does not
# count, three without it do. Every picture is canned.
r502_said() { # one recognized line per picture; the last one stays
  (
    # shellcheck source=tools/e2e/lib/mp_segment.sh
    . "$ROOT/tools/e2e/lib/mp_segment.sh"
    HOST_READS_SCREENS=1 # on either host
    MP_READY=1; MP_ENV=x; MP_DIR="$TMP/r502"; OUT="$MP_DIR/out/answer"; RC=0; ID=R502
    rm -rf "$MP_DIR"; mkdir -p "$MP_DIR/out"
    pictures=("$@"); taken=0
    sleep() { :; }
    pass() { printf 'PASS %s' "$*"; }
    fail() { printf 'FAIL %s' "$*"; }
    mp_keep_failure_logs() { :; }
    run_cli_timeout() {
      [ "$3" = ui ] || return 0
      local line=${pictures[$taken]}
      [ "$taken" -ge $((${#pictures[@]} - 1)) ] || taken=$((taken + 1))
      jq -n --arg line "localhost login: $line" '{data: {lines: [{text: "Debian"}, {text: $line}]}}' >"$OUT"
    }
    r502
  )
}
right='Ab1 XY &()_+ : " > ?'
lit='Ab1 XY &()_* : " > ?_'
said=$(r502_said "$lit" "$lit" "$lit" "$lit" "$right")
[[ "$said" == PASS*"(reading 5)" ]] && pass "R502: pictures with the cursor do not count" || fail "R502 with the cursor lit four times: [$said]"
said=$(r502_said 'Ab1 XY &()_* : " > ?')
[[ "$said" == FAIL*"in 3 readings, 3 of them without the cursor"* ]] && pass "R502: three wrong readings without the cursor fail" || fail "R502 read wrong: [$said]"
said=$(r502_said "$lit")
[[ "$said" == FAIL*"in 12 readings, 0 of them"* ]] && pass "R502: a cursor that never goes out ends it" || fail "R502 always lit: [$said]"

printf '\nSUMMARY %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
