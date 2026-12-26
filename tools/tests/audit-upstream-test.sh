#!/usr/bin/env bash
# Test of tools/audit/upstream.py on two releases made up here. No network.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-upstream.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }

clone="$TMP/clone"
git init -q "$clone"
keep() { git -C "$clone" add -A && git -C "$clone" -c user.name=t -c user.email=t@example.invalid commit -q -m "$1" && git -C "$clone" tag "$1"; }
rule() { # path, the rest on stdin
  mkdir -p "$clone/$1"
  cat >"$clone/$1/rule.yml"
}
sysctl=linux_os/guide/system/network/network-kernel
rule $sysctl/sysctl_a <<'F'
{{% set value = "x" %}}
title: 'The first setting'
severity: medium
references:
    cis@debian13: 3.3.1
    nist: SC-5
template:
    name: sysctl
    vars:
        sysctlvar: net.a
        sysctlval: '0'
        datatype: int
F
rule $sysctl/sysctl_gone <<'F'
title: 'A setting that nobody asks for any more'
severity: low
template:
    name: sysctl
    vars:
        sysctlvar: net.gone
        sysctlval: '1'
F
rule linux_os/guide/services/cron/package_cron_installed <<'F'
title: 'A rule about a package'
severity: medium
template:
    name: package_installed
    vars:
        pkgname: cron
F
rule linux_os/guide/services/ssh/file_owner_ssh <<'F'
title: 'Who owns the settings'
severity: medium
template:
    name: file_owner
    vars:
        filepath: /etc/ssh/sshd_config
        uid_or_name: '0'
F
keep one
sed -i.bak "s/sysctlval: '0'/sysctlval: '2'/" "$clone/$sysctl/sysctl_a/rule.yml" && rm "$clone/$sysctl/sysctl_a/rule.yml.bak"
rm -r "$clone/$sysctl/sysctl_gone"
rule linux_os/guide/system/permissions/files/file_permissions_new <<'F'
title: 'A new file that must not be read'
severity: high
template:
    name: file_permissions
    vars:
        filepath:
            - /etc/one
            - /etc/two
        filemode: '0600'
        filemode@ubuntu2404: '0640'
F
# Another way of writing the same: not a change of the requirement.
rule linux_os/guide/services/ssh/file_owner_ssh <<'F'
title: 'Who owns the settings'
severity: medium
template:
    name: file_owner
    vars:
        filepath: '{{{ sshd_main_config_file }}}'
        uid: '0'
F
rule linux_os/guide/system/accounts/accounts-restrictions/by_hand <<'F'
title: 'An account rule written by hand'
severity: medium
F
keep two
cat >"$TMP/rows.json" <<'F'
[{"rule": "kernel-runtime-settings", "id": "net.a", "upstream": ["sysctl_a"]},
 {"rule": "kernel-runtime-settings", "id": "net.b", "upstream": ["sysctl_misspelt"]}]
F
ask() { python3 -I "$ROOT/tools/audit/upstream.py" "$clone" one two --requirements "$TMP/rows.json" "$@"; }

ask --json >"$TMP/answer.json" || bad "it did not run"
is() { # what, a jq expression
  if jq -e "$2" "$TMP/answer.json" >/dev/null 2>&1; then good "$1"; else bad "$1: $(jq -c . "$TMP/answer.json" | head -c 600)"; fi
}
is "a new general rule is listed with what it wants" '.new | map(select(.rule == "file_permissions_new")) == [{rule: "file_permissions_new", ours: [], family: "permissions", severity: "high", title: "A new file that must not be read", references: {}, wanted: {filepath: ["/etc/one", "/etc/two"], filemode: "0600"}}]'
is "one written by hand counts by its place" '.new | map(.rule) | index("by_hand") != null'
is "a rule that is gone is listed" '(.gone | map(.rule)) == ["sysctl_gone"]'
is "another value is listed with the row it concerns" '.changed == [{rule: "sysctl_a", ours: ["kernel-runtime-settings/net.a"], before: {sysctlval: "0"}, after: {sysctlval: "2"}}]'
is "a name that only the build knows is not called a change" '.by_build == ["file_owner_ssh"]'
is "a rule about a package is not general" '[.new, .gone, .missing | .[].rule] | index("package_cron_installed") == null'
is "what no row names is listed" '(.missing | map(.rule)) == ["by_hand", "file_owner_ssh", "file_permissions_new"]'
is "a misspelt name of a rule is found" '.unknown == ["sysctl_misspelt"]'
ask --missing | grep -q '^one -> two: 4 general rules, 1 of them named by our 2 rows$' && good "the first line says how much is covered" || bad "the text: $(ask --missing | head -3)"
printf '<x><xccdf-1.2:Rule selected="false" id="xccdf_org.ssgproject.content_rule_sysctl_a" severity="low"/></x>' >"$TMP/ds.xml"
ask --only-in "$TMP/ds.xml" | grep -q '^one -> two: 1 general rules' && good "only the rules of one distribution" || bad "--only-in: $(ask --only-in "$TMP/ds.xml" | head -2)"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
