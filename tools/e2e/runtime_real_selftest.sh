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
for n in $(seq 501 513); do
  grep -q "^r$n() {" "$segp" || missing="$missing r$n()"
  [ "$(grep -c "mp_check R$n \"[^\"]*\" r$n\$" "$segp")" = "1" ] || missing="$missing R$n-not-listed-once"
done
grep -q '^r500() {' "$segp" || missing="$missing r500()"
[ -z "$missing" ] && pass "MP segment: R500 to R513 each have their function and are run once" || fail "MP segment:$missing"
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

printf '\nSUMMARY %d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
