# The SB segment of runtime_real.sh: the software inventory of a sealed copy
# (docs/design/0036-software-inventory.md), checks R830-R839. Sourced after
# the BL segment; it uses the MP segment's image and helpers.
#
# Two copies of one Debian image are made in the workspace, which differ in
# small packages built there: sb-changed is 1.0 in one and 2.0 in the other,
# sb-gone is only in the first, sb-new only in the second. The sealed
# verdicts go into them from the checker machine, so they need its image
# (engine/vm/checker/build, or SYSEMBLE_CHECKER_IMAGE_DIR); without it only
# the self-tests and the verdicts on the workspace itself run, and the other
# checks are skipped.

SB_ENV=""
SB_DIR=""
SB_REPO=""
SB_READY=0
SB_PROBLEMS=""
SB_NO_CHECKER=""
SB_BASE=""
SB_HEAD=""

sb_show() { head -c "${2:-300}" "$1" 2>/dev/null | tr '\n' ' '; }
sb_add() { SB_PROBLEMS="$SB_PROBLEMS $*;"; }
sb_value() { jqr "$1" "$OUT" 2>/dev/null; }
sb_done() {
  if [ -z "$SB_PROBLEMS" ]; then
    pass "$1"
  else
    mp_keep_failure_logs "$ID"
    fail "$SB_PROBLEMS"
  fi
}
sb_need() {
  SB_PROBLEMS=""
  [ "$SB_READY" -eq 1 ] && return 0
  skip "the SB setup (R830) did not go through"
  return 1
}
sb_need_verdicts() {
  sb_need || return 1
  [ -n "$SB_BASE" ] && [ -n "$SB_HEAD" ] && return 0
  skip "needs the two sealed verdicts of R831: ${SB_NO_CHECKER:-they did not come about}"
  return 1
}

# A check on one of the two images, its steps on standard input.
sb_check_file() { # name before|after
  { printf 'apiVersion: sysemble.dev/check/v1\ntarget: mp/sb-%s.yaml\nsteps:\n  - boot: {}\n  - wait: {stage: login, timeout: 180}\n' "$2"; cat; } >"$SB_REPO/mp/$1.yaml"
}

sb_steps_said() {
  jq -c '{error,state:.data.state,verdict:.data.result.verdict,reason:.data.result.reason,steps:[.data.result.runs[]?.steps[]?|.kind+":"+.verdict+"/"+(.reason // "-")+" "+((.detail // "")[0:160])]}' "$OUT" 2>/dev/null | head -c 800
}

# What the record of an inventory step says that it should not, or nothing.
# The answer of a self-test or of a verdict.
sb_judge() { # file via kept|not-kept
  jq -r --arg via "$2" --arg kept "$3" '
    ([.data.result.runs[0].steps[]? | select(.kind == "sbom")][0].sbom) as $r
    | if $r == null then "no inventory on record"
      else [ (if $r.via == $via then empty else "by way of \($r.via), expected \($via)" end),
             (if ($r.components // 0) > 100 then empty else "only \($r.components) packages" end),
             (if ([$r.sources[]?.name] == ["dpkg"]) then empty else "sources \([$r.sources[]?.name])" end),
             (if ($r.sha256 // "" | test("^[0-9a-f]{64}$")) then empty else "sha256 \($r.sha256)" end),
             (if ($r.statement // "" | contains("copied in by hand")) then empty else "it does not say what is not in it" end),
             (if $kept == "kept" and $r.file != "sbom.cdx.json" then "file \($r.file)"
              elif $kept != "kept" and $r.file != null then "a self-test kept \($r.file)"
              else empty end)
           ] | join(", ") end' "$1" 2>/dev/null || printf 'not a result: %s' "$(sb_show "$1" 300)"
}

# What a CycloneDX file has that it should not, or nothing.
sb_judge_file() { # file components
  jq -r --argjson count "$2" '
    [ (if .bomFormat == "CycloneDX" and .specVersion == "1.5" and .version == 1 then empty else "format \(.bomFormat) \(.specVersion)" end),
      (if (.serialNumber // "" | test("^urn:uuid:[0-9a-f]{8}-[0-9a-f]{4}-8[0-9a-f]{3}-8[0-9a-f]{3}-[0-9a-f]{12}$")) then empty else "serial number \(.serialNumber)" end),
      (if .metadata | has("timestamp") then "it has a time in it" else empty end),
      (if .metadata.component.type == "operating-system" and .metadata.component.name == "debian" then empty else "system \(.metadata.component)" end),
      (if (.components | length) == $count then empty else "\(.components | length) components, the record says \($count)" end),
      (if ([.components[].purl] | . == (. | unique)) then empty else "not sorted, or one twice" end),
      (if ([.components[].purl | select(test("^pkg:deb/debian/[^/@ ]+@[^/@ ]+\\?arch=[a-z0-9-]+$") | not)] | length) == 0 then empty
       else "a purl that is none: \([.components[].purl | select(test("^pkg:deb/debian/[^/@ ]+@[^/@ ]+\\?arch=[a-z0-9-]+$") | not)][0])" end)
    ] | join(", ")' "$1" 2>/dev/null || printf 'cannot be read: %s' "$(sb_show "$1" 200)"
}

# What a comparison of the two images says that it should not, or nothing.
sb_judge_diff() { # file
  jq -r '.data as $d
    | [ (if [$d.changed[]? | [.name, .from, .to]] == [["sb-changed", "1.0", "2.0"]] then empty else "changed \($d.changed)" end),
        (if [$d.added[]?.name] == ["sb-new"] then empty else "added \([$d.added[]?.name])" end),
        (if [$d.removed[]?.name] == ["sb-gone"] then empty else "removed \([$d.removed[]?.name])" end),
        (if ($d.same // 0) == (($d.base.components // 0) - 2) and ($d.same // 0) > 100 then empty else "same \($d.same) of \($d.base.components)" end)
      ] | join(", ") | .[0:600]' "$1" 2>/dev/null || printf 'not a comparison: %s' "$(sb_show "$1" 300)"
}

sb_begin() {
  host_stop
  SB_ENV="sb-$(python3 -c 'import secrets; print(secrets.token_hex(3))')"
  SB_DIR="$TMP/sb"
  SB_REPO="$SB_DIR/repo"
  mkdir -p "$SB_DIR/home/images" "$SB_REPO/mp" "$SB_DIR/out" || return 1
  # The MP segment is over; its helpers now work on this workspace.
  MP_ENV=$SB_ENV
  MP_DIR=$SB_DIR
  MP_REPO=$SB_REPO
  MP_SESSION=sb
  MP_CACHE="$ROOT/target/e2e-cache/mp"
  export SYSEMBLE_HOME="$SB_DIR/home"
  SOCKET="$SYSEMBLE_HOME/run/api.sock"
  ln -s "$IMAGE_DIR" "$SYSEMBLE_HOME/images/$VERSION" 2>/dev/null || true
  host_start 1 || return 1
  run_cli_timeout 400 env up --name "$SB_ENV" --repo "$SB_REPO" --wait=300 --json
  [ "$RC" -eq 0 ] && [ "$(sb_value '.data.result.state')" = ready ]
}

sb_end() {
  if [ -n "$SB_ENV" ] && [ -n "$HOST_PID" ]; then
    mp_clear_targets
    run_cli_timeout 120 env rm "$SB_ENV" --json >/dev/null 2>&1 || true
  fi
  host_stop
  [ -n "$SB_DIR" ] && chmod -R u+w "$SB_DIR/home/evidence" "$SB_DIR/home/artifacts" 2>/dev/null || true
  return 0
}

# The MP segment's SSH copy, twice, each with its small packages.
sb_prepare() {
  mv "$SB_REPO/mp/debian-ssh.raw" "$SB_REPO/mp/sb-before.raw" || return 1
  cp -c "$SB_REPO/mp/sb-before.raw" "$SB_REPO/mp/sb-after.raw" 2>/dev/null \
    || cp "$SB_REPO/mp/sb-before.raw" "$SB_REPO/mp/sb-after.raw" || return 1
  cat >"$SB_REPO/mp/sb-inject.sh" <<'INJECT'
#!/bin/sh
# Inside the workspace, as root: sb-inject.sh IMAGE name=version...
set -eu
dev=$(losetup -fP --show "/work/mp/$1")
shift
r=/mnt/sb
trap 'umount "$r" 2>/dev/null || true; losetup -d "$dev" 2>/dev/null || true' EXIT
udevadm settle 2>/dev/null || sleep 1
root=""
for part in "$dev"p*; do
  if [ "$(blkid -o value -s TYPE "$part" 2>/dev/null)" = ext4 ]; then root=$part; break; fi
done
[ -n "$root" ] || { echo "no ext4 partition"; exit 4; }
mkdir -p "$r"
mount "$root" "$r"
for one in "$@"; do
  name=${one%%=*}
  build="$r/root/build-$name"
  mkdir -p "$build/DEBIAN" "$build/usr/share/$name"
  printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: nobody <nobody@example.invalid>\nDescription: made for a test\n' "$name" "${one#*=}" >"$build/DEBIAN/control"
  echo "$one" >"$build/usr/share/$name/version"
  dpkg-deb --root-owner-group -Zgzip -b "$build" "$r/root/$name.deb" >/dev/null
  chroot "$r" /usr/bin/dpkg -i "/root/$name.deb" >/dev/null
  rm -rf "$build" "$r/root/$name.deb"
done
sync
echo injected
INJECT
  sb_inject sb-before.raw sb-changed=1.0 sb-gone=1.0 && sb_inject sb-after.raw sb-changed=2.0 sb-new=1.0
}
sb_inject() {
  run_cli_timeout 300 env exec "$SB_ENV" --json -- sudo -n sh /work/mp/sb-inject.sh "$@"
  [ "$RC" -eq 0 ] && sb_value '.data.stdout // empty' | grep -q injected
}

r830() {
  ID=R830
  if ! sb_begin; then fail "a workspace for the SB segment did not start: $(sb_show "$OUT" 300) $(sb_show "$HOST_LOG" 300)"; return 0; fi
  if ! mp_material; then fail "the arm64 image: ${MP_WHY:-unknown}"; return 0; fi
  if ! mp_prepare_ssh; then fail "the SSH copy of the image: $MP_SSH_WHY"; return 0; fi
  if ! sb_prepare; then fail "putting the small packages into the images rc=$RC: $(jqr '(.data.stdout // "") + (.data.stderr // "") + (.error.message // "")' "$OUT" | tail -c 500 | tr '\n' ' ')"; return 0; fi
  local side
  for side in before after; do
    cat >"$SB_REPO/mp/sb-$side.yaml" <<YAML
apiVersion: sysemble.dev/target/v1
image: mp/sb-$side.raw
arch: aarch64
backend: peer
cpus: 2
memory_mb: 2048
network: ssh
access:
  ssh: {user: root, key: mp/id}
YAML
    sb_check_file "sb-take-$side" "$side" <<'STEPS'
  - sbom: {expect: {present: [sb-changed, dpkg]}}
STEPS
  done
  SB_READY=1
  pass "$SB_ENV ready; two copies of $MP_IMAGE_NAME ($MP_HOW) that differ in three small packages"
}

# One sealed verdict; without the checker's image that is said once.
sb_verify() { # name
  mp_clear_targets
  run_cli_timeout 900 verify "$SB_ENV" --file "mp/$1.yaml" --wait=840 --json
  if [ "$(sb_value '.error.code // empty')" = SYSEMBLE_HOST_UNSUPPORTED ]; then
    SB_NO_CHECKER=$(sb_value '.error.message' | head -c 300)
    return 1
  fi
  return 0
}

r831() {
  sb_need || return 0
  local side said evidence dir
  for side in before after; do
    sb_verify "sb-take-$side" || { skip "sealed verdicts: $SB_NO_CHECKER"; return 0; }
    [ "$(sb_value '.data.result.verdict')" = pass ] || sb_add "$side: $(sb_steps_said)"
    said=$(sb_judge "$OUT" checker kept)
    [ -z "$said" ] || sb_add "$side: $said"
    evidence=$(sb_value '.data.result.evidence // empty')
    [ -n "$evidence" ] || { sb_add "$side: no evidence"; continue; }
    dir="$SYSEMBLE_HOME/evidence/$evidence"
    said=$(sb_judge_file "$dir/sbom.cdx.json" "$(sb_value '[.data.result.runs[0].steps[] | select(.kind == "sbom")][0].sbom.components // 0')")
    [ -z "$said" ] || sb_add "$side: sbom.cdx.json: $said"
    [ -s "$dir/steps/3/sbom/dpkg.txt" ] && [ -s "$dir/steps/3/sbom/checker-1.json" ] || sb_add "$side: the raw answers are not kept"
    if [ "$side" = before ]; then SB_BASE=$evidence; else SB_HEAD=$evidence; fi
  done
  sb_done "inventories of both sealed copies, taken from the checker machine: evidence $SB_BASE and $SB_HEAD"
}

r832() {
  sb_need_verdicts || return 0
  sb_verify sb-take-before || { skip "$SB_NO_CHECKER"; return 0; }
  local again; again=$(sb_value '.data.result.evidence // empty')
  cmp -s "$SYSEMBLE_HOME/evidence/$SB_BASE/sbom.cdx.json" "$SYSEMBLE_HOME/evidence/$again/sbom.cdx.json" \
    || sb_add "the inventories of $SB_BASE and ${again:-nothing} are not the same bytes: $(sb_steps_said)"
  sb_done "a second verdict on the same image gives the same file, byte for byte"
}

r833() {
  sb_need || return 0
  sb_check_file sb-expect before <<'STEPS'
  - sbom: {expect: {absent: [sb-gone, sb-new], present: [sb-changed, sb-not-there]}}
STEPS
  sb_verify sb-expect || { skip "sealed verdicts: $SB_NO_CHECKER"; return 0; }
  [ "$RC" -eq 1 ] && [ "$(sb_value '.data.result.verdict')" = fail ] || sb_add "rc=$RC: $(sb_steps_said)"
  sb_value '.data.result.runs[0].steps[2].detail' | grep -qF 'sb-gone is installed (1.0); sb-not-there is not installed' \
    || sb_add "it says $(sb_value '.data.result.runs[0].steps[2].detail' | head -c 300)"
  sb_done "a package that must not be there and one that must are each named, and the verdict is a fail"
}

r834() {
  sb_need || return 0
  mp_clear_targets
  run_cli_timeout 900 check run "$SB_ENV" --file mp/sb-take-before.yaml --wait=840 --json
  local said own sealed
  said=$(sb_judge "$OUT" guest not-kept)
  [ -z "$said" ] || sb_add "$said: $(sb_steps_said)"
  if [ -n "$SB_BASE" ]; then
    own=$(sb_value '[.data.result.runs[0].steps[] | select(.kind == "sbom")][0].sbom.sha256')
    sealed=$(shasum -a 256 "$SYSEMBLE_HOME/evidence/$SB_BASE/sbom.cdx.json" | cut -d' ' -f1)
    [ "$own" = "$sealed" ] || sb_add "from the workspace $own, from the checker $sealed"
  fi
  sb_done "a self-test asks from the workspace's own tool, comes to the same inventory and keeps no file"
}

# The count is the one that a person gets who asks in the same machine, and
# nothing is written there.
r835() {
  sb_need || return 0
  sb_check_file sb-count before <<'STEPS'
  - assert: {exec: "touch /run/sb-mark && sleep 1"}
  - sbom: {}
  - assert: {exec: "dpkg-query -W | wc -l; find / -xdev -newer /run/sb-mark -type f -path '*dpkg*' | wc -l"}
STEPS
  mp_clear_targets
  run_cli_timeout 900 check run "$SB_ENV" --file mp/sb-count.yaml --wait=840 --json
  local wanted; wanted=$(sb_value '[.data.result.runs[0].steps[] | select(.kind == "sbom")][0].sbom.sources[0] | "\(.packages + .left_out)"')
  [ "$(sb_value '.data.result.verdict')" = pass ] || sb_add "$(sb_steps_said)"
  sb_check_file sb-count before <<STEPS
  - assert: {exec: "touch /run/sb-mark && sleep 1"}
  - sbom: {}
  - assert: {exec: "dpkg-query -W | wc -l; find / -xdev -newer /run/sb-mark -type f -path '*dpkg*' | wc -l", expect_stdout: "$wanted\n0"}
STEPS
  mp_clear_targets
  run_cli_timeout 900 check run "$SB_ENV" --file mp/sb-count.yaml --wait=840 --json
  [ "$(sb_value '.data.result.verdict')" = pass ] || sb_add "$(sb_steps_said)"
  sb_done "dpkg-query in the machine lists as many ($wanted), and the package database was not written to"
}

r836() {
  sb_need_verdicts || return 0
  run_cli_timeout 60 evidence sbom-diff "$SB_BASE" "$SB_HEAD" --json
  local said; said=$(sb_judge_diff "$OUT")
  [ -z "$said" ] || sb_add "rc=$RC: $said"
  run_cli_timeout 60 evidence sbom-diff "$SB_BASE" "$SB_HEAD"
  grep -q '1 added, 1 removed, 1 changed' "$OUT" || sb_add "as text: $(sb_show "$OUT" 300)"
  sb_done "sbom-diff $SB_BASE $SB_HEAD: one changed, one added, one removed, the rest the same"
}

r837() {
  sb_need || return 0
  sb_check_file sb-none before <<'STEPS'
  - assert: {exec: "mv /var/lib/dpkg/status /var/lib/dpkg/status.away"}
  - sbom: {expect: {absent: [sb-gone]}}
  - assert: {exec: "true"}
STEPS
  mp_clear_targets
  run_cli_timeout 900 check run "$SB_ENV" --file mp/sb-none.yaml --wait=840 --json
  jq -e '.data.result | .verdict == "inconclusive" and .reason == "no_inventory"
    and (.runs[0].steps[3] | .verdict == "inconclusive" and .reason == "no_inventory" and (has("sbom") | not))
    and .runs[0].steps[4].verdict == "pass"' "$OUT" >/dev/null 2>&1 || sb_add "$(sb_steps_said)"
  sb_done "without a package database there is no conclusion and no inventory, and the check goes on"
}

r838() {
  sb_need_verdicts || return 0
  local verifier="${E2E_VERIFY:-$ROOT/target/debug/sysemble-verify}" out="$SB_DIR/out/bundle"
  if [ ! -x "$verifier" ]; then ( cd "$ROOT" && cargo build --offline -p sysemble-verify ) >"$TMP/evidence/build-verify-sb.log" 2>&1 || true; fi
  run_cli_timeout 120 evidence export "$SB_BASE" --out "$out" --lang en --json
  [ "$RC" -eq 0 ] || sb_add "export rc=$RC: $(sb_show "$OUT" 300)"
  cmp -s "$out/evidence/sbom.cdx.json" "$SYSEMBLE_HOME/evidence/$SB_BASE/sbom.cdx.json" || sb_add "the inventory in the bundle is another"
  grep -q 'Files copied in by hand' "$out/report.html" 2>/dev/null || sb_add "the report does not say what an inventory leaves out"
  "$verifier" "$out" --lang en >"$SB_DIR/verify.out" 2>&1 || sb_add "the bundle does not verify: $(sb_show "$SB_DIR/verify.out" 400)"
  printf ' ' >>"$out/evidence/sbom.cdx.json"
  "$verifier" "$out" --lang en >"$SB_DIR/verify.out" 2>&1 && sb_add "a changed inventory was not found"
  grep -qF 'evidence/sbom.cdx.json is not the file' "$SB_DIR/verify.out" || sb_add "the verifier says $(sb_show "$SB_DIR/verify.out" 400)"
  sb_done "the bundle of $SB_BASE carries the inventory; the verifier accepts it, and finds a changed one"
}

# A workspace's own state, before and after a package was put into it: the
# way in without a checker, and the pair in the report.
r839() {
  sb_need || return 0
  mp_clear_targets
  cat >"$SB_REPO/mp/sb-state.yaml" <<'YAML'
apiVersion: sysemble.dev/target/v1
backend: workspace
image: checkpoint
arch: aarch64
memory_mb: 2048
YAML
  cat >"$SB_REPO/mp/sb-state-check.yaml" <<'CHECK'
apiVersion: sysemble.dev/check/v1
target: mp/sb-state.yaml
steps:
  - boot: {}
  - sbom: {expect: {present: [sb-work]}}
CHECK
  local base head said out="$SB_DIR/out/pair"
  run_cli_timeout 180 env checkpoint "$SB_ENV" --json
  base=$(sb_value '.data.checkpoint // empty')
  run_cli_timeout 120 env exec "$SB_ENV" --json -- sh -c 'set -e; d=$(mktemp -d); mkdir -p "$d/b/DEBIAN"; printf "Package: sb-work\nVersion: 1.0\nArchitecture: all\nMaintainer: nobody <nobody@example.invalid>\nDescription: made for a test\n" >"$d/b/DEBIAN/control"; dpkg-deb --root-owner-group -Zgzip -b "$d/b" "$d/w.deb"; sudo -n dpkg -i "$d/w.deb"; sync'
  [ -n "$base" ] && [ "$RC" -eq 0 ] || { fail "the workspace could not be prepared rc=$RC: $(sb_show "$OUT" 400)"; return 0; }
  run_cli_timeout 900 verify compare "$SB_ENV" --check mp/sb-state-check.yaml --base "$base" --wait=840 --json
  said=$(jq -c '{error,state:.data.state,result:.data.result}' "$OUT" 2>/dev/null | head -c 600)
  [ "$(sb_value '"\(.data.result.base.result) \(.data.result.head.result)"')" = "fail pass" ] || sb_add "the two sides: $said"
  base=$(sb_value '.data.result.base.evidence // empty')
  head=$(sb_value '.data.result.head.evidence // empty')
  if [ -n "$base" ] && [ -n "$head" ]; then
    [ "$(jqr '.runs[0].steps[1].sbom.via' "$SYSEMBLE_HOME/evidence/$head/manifest.json")" = guest ] || sb_add "$head was not asked directly"
    run_cli_timeout 60 evidence sbom-diff "$base" "$head" --json
    jq -e '.data | ([.added[].name] == ["sb-work"]) and .removed == [] and .changed == [] and .same > 100' "$OUT" >/dev/null 2>&1 \
      || sb_add "sbom-diff: $(jq -c '.data | {added,removed,changed,same}' "$OUT" 2>/dev/null | head -c 400)"
    run_cli_timeout 120 evidence export "$head" --out "$out" --lang en --json
    grep -q '1 packages added, 0 removed, 0 in another version' "$out/report.html" 2>/dev/null || sb_add "the report does not show the difference: rc=$RC"
  fi
  run_cli_timeout 60 history --method evidence.sbom_diff --json
  [ "$(sb_value '[.data.records[]?] | length')" = 0 ] || sb_add "reading left rows in the history: $(sb_show "$OUT" 300)"
  run_cli_timeout 60 evidence verify --json
  [ "$RC" -eq 0 ] || sb_add "the evidence does not verify: $(sb_show "$OUT" 300)"
  sb_done "the workspace before and after a package was installed ($base, $head): the comparison and the report name exactly that package"
}

sb_check() {
  local started before
  started=$(now_ms)
  before=$((PASS + FAIL + SKIP))
  if [ "$ONLY_SET" -eq 1 ] && [[ ",$ONLY," == *",SB,"* ]]; then
    ID=$1
    "$3"
  else
    check "$@"
  fi
  [ "$((PASS + FAIL + SKIP))" -eq "$before" ] || printf '     %-4s took %s s\n' "$1" "$(( ($(now_ms) - started) / 1000 ))"
}

sb_wanted() {
  if [ "$M2_ONLY" -eq 1 ] || [ "$M3_ONLY" -eq 1 ] || [ "$M4_ONLY" -eq 1 ]; then return 1; fi
  [ "$ONLY_SET" -eq 0 ] && return 0
  case ",$ONLY," in
    *,SB,*|*,R83[0-9],*) return 0 ;;
  esac
  return 1
}

sb_segment_run() {
  sb_wanted || return 0
  printf '\n--- SB segment (software inventory 0036) ---\n'
  # The setup runs whenever the segment does, whatever --only names.
  local started; started=$(now_ms)
  r830
  printf '     %-4s took %s s\n' R830 "$(( ($(now_ms) - started) / 1000 ))"
  sb_check R831 "inventories in sealed verdicts" r831
  sb_check R832 "the same bytes again" r832
  sb_check R833 "what is expected of an inventory" r833
  sb_check R834 "an inventory in a self-test" r834
  sb_check R835 "the count, and nothing written" r835
  sb_check R836 "two inventories compared" r836
  sb_check R837 "a system without a package database" r837
  sb_check R838 "the inventory in an export" r838
  sb_check R839 "a workspace before and after the work" r839
  sb_end
  printf 'SB segment took %s s\n' "$(( ($(now_ms) - started) / 1000 ))"
}
