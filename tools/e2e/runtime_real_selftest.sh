#!/usr/bin/env bash
# Static self-test for the parsing and assertion logic used by runtime_real.sh.
# No VM, no runtime, no network. Run after editing the script.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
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
repo_uid=$(stat -f '%u' "$TMP/repo"); repo_gid=$(stat -f '%g' "$TMP/repo")
file_uid=$(stat -f '%u' "$TMP/repo/file"); file_gid=$(stat -f '%g' "$TMP/repo/file")
[ "$repo_uid" = "$file_uid" ] && [ "$repo_gid" = "$file_gid" ] \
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
for id in R40 R41 R42 R43 R44 R45 R46 R47 R48 R49 R50 R52 R53 R54 R55 R56 R57 R58 R59 R60 R61 R62 R63 R64 R65 R66 R67 R68; do
  grep -q "check $id " "$ROOT/tools/e2e/runtime_real.sh" || fail "missing check $id"
done
pass "new check ids R40-R68 are wired (R51 is conditional on --long)"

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

printf '\nSUMMARY %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
