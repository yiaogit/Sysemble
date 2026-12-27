#!/usr/bin/env bash
# Test of tools/generality/compare.py: does it notice each kind of difference
# between a disk and the same system when it runs? With a small system made up
# here; needs neither a machine nor root.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
TMP=$(mktemp -d /tmp/sysemble-compare.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
GOOD=0; BAD=0
good() { GOOD=$((GOOD + 1)); printf 'PASS %s\n' "$*"; }
bad() { BAD=$((BAD + 1)); printf 'FAIL %s\n' "$*"; }
# sed changes a file in its place in two ways that do not know each other, and
# says nothing where it changed nothing.
change() { # file pattern replacement
  python3 -I - "$@" <<'P' || bad "nothing to change in $1: $2"
import re, sys
path, pattern, new = sys.argv[1:4]
text = open(path).read()
after, times = re.subn(pattern, new, text, flags=re.M)
open(path, "w").write(after)
sys.exit(times == 0)
P
}
after_the_first() { change "$1" '\A(.*\n)' "\\g<1>$2\\n"; } # file line

# A system both sides agree about.
make() {
  rm -rf "$TMP/one"
  mkdir -p "$TMP/one/outside" "$TMP/one/inside/answers"
  cd "$TMP/one" || exit 2
  cat >first.json <<'J'
{"data": {"report": {"limits": ["`/srv` (`/dev/sdb1`) was not looked at: it is not on this disk"],
 "disk": {"root": 2, "partitions": [{"number": 1, "mounted_at": "/boot"}, {"number": 2, "mounted_at": "/"}, {"number": 3, "mounted_at": null}]},
 "rules": [
  {"id": "no-empty-password", "outcome": "fail", "count": 1, "findings": [{"what": "guest", "why": "w"}]},
  {"id": "no-secrets-on-disk", "outcome": "pass", "count": 0, "findings": []},
  {"id": "who-starts", "outcome": "not_answered", "note": "What `/etc/rc.site` starts was not read.", "count": 0, "findings": []},
  {"id": "fstab-points-at-this-disk", "outcome": "pass", "count": 0, "findings": []},
  {"id": "kernel-runtime-settings", "outcome": "fail", "count": 1, "held": ["links", "addresses"], "findings": [{"row": "kernel-pointers", "what": "kernel.kptr_restrict", "why": "w"}]},
  {"id": "ssh-server-settings", "outcome": "fail", "count": 1, "held": ["StrictModes", "Ciphers"], "findings": [{"row": "MaxAuthTries", "what": "MaxAuthTries", "why": "w"}]}
 ]}}}
J
  printf 'root:x:0:0:root:/root:/bin/sh\nguest:x:1000:1000::/home/guest:/bin/sh\n' | tee outside/passwd >inside/answers/passwd
  printf 'root:x:0:\n' | tee outside/group >inside/answers/group
  printf 'root locked\nguest empty\n' | tee outside/passwords >inside/answers/passwords
  printf 'drwxr-xr-x 0 0 /\n-rw-r----- 0 42 /etc/shadow\n' >outside/rights
  printf 'drwxr-xr-x 20 0 0 4096 Dec 1 00:00 /\n-rw-r----- 1 0 42 20 Dec 1 00:00 /etc/shadow\n' >inside/answers/rights
  printf -- '-rwsr-xr-x 0 0 /usr/bin/su\n' >outside/privileged
  printf -- '-rwsr-xr-x 1 0 0 900 Dec 1 00:00 /usr/bin/su\n' >inside/answers/privileged
  printf '{"default":true,"sure":true,"words":["root=LABEL=x","quiet"]}\n{"default":false,"sure":false,"words":["single"]}\n' >outside/kernel-lines
  printf 'BOOT_IMAGE=/vmlinuz root=LABEL=x quiet\n' >inside/answers/kernel-line
  printf 'the kernel: /usr/lib/systemd/systemd\n/usr/lib/systemd/system/site.service: /usr/bin/site --serve\n/usr/lib/systemd/system/getty@.service: /sbin/agetty - linux\n/etc/init.d/hello: /usr/sbin/hello -f\n' >outside/starts
  printf '/usr/lib/systemd/systemd\n' >inside/answers/first
  {
    printf '1\t0\t0\t/usr/lib/systemd/systemd\t0::/init.scope\t/sbin/init \n'
    printf '20\t1\t0\t/usr/bin/python3.13\t0::/system.slice/site.service\t/usr/bin/python3 /usr/bin/site --serve \n'
    printf '21\t20\t0\t/usr/bin/sleep\t0::/\tsleep 5 \n'
    printf '22\t1\t0\t/usr/sbin/agetty\t0::/system.slice/system-getty.slice/getty@tty1.service\t/sbin/agetty - linux \n'
    printf '23\t1\t0\t/usr/sbin/hello\t0::/\t/usr/sbin/hello -f \n'
    printf '40\t1\t0\t/usr/bin/dash\t0::/system.slice/what-is-there.service\t/bin/sh -c x \n'
  } >inside/answers/processes
  {
    printf 'Id=site.service\nFragmentPath=/usr/lib/systemd/system/site.service\nExecMainStartTimestamp=Sat\n\n'
    printf 'Id=other.service\nFragmentPath=/usr/lib/systemd/system/other.service\nExecMainStartTimestamp=\n\n'
    printf 'Id=what-is-there.service\nFragmentPath=/run/x\nExecMainStartTimestamp=Sat\n'
  } >inside/answers/units-more
  {
    printf '20 1 253:2 / / rw - ext4 /dev/vda2 rw\n21 20 253:1 / /boot rw - vfat /dev/vda1 rw\n'
    printf '22 20 0:26 / /proc rw - proc proc rw\n23 20 0:27 / /run rw - tmpfs tmpfs rw\n'
  } >inside/answers/mounts
  printf '253:1 1\n253:2 2\n253:3 3\n' >inside/answers/partitions
  printf 'kernel/kptr_restrict\t0\nfs/protected_symlinks\t1\nfs/protected_hardlinks\t1\nkernel/randomize_va_space\t2\n' >inside/answers/settings
  printf 'strictmodes yes\nciphers aes256-ctr,chacha20-poly1305@openssh.com\nmaxauthtries 6\n' >inside/answers/sshd
  echo 1000 >inside/answers/started
  date >inside/answers/finished
  python3 -I - <<'P'
import json
report = json.load(open("first.json"))["data"]["report"]
for rule in report["rules"]:
    if rule["id"] == "who-starts":
        rule["outcome"] = "pass"
    if rule["id"] == "fstab-points-at-this-disk":
        rule["outcome"] = "not_answered"
json.dump(report, open("inside/answers/look.json", "w"))
P
}
ask() { python3 -I "$ROOT/tools/generality/compare.py" "$TMP/one" 2>&1; }
# After one change: how it ends, and what it says.
expect() { # name wanted-end wanted-text
  local said rc
  said=$(ask); rc=$?
  if [ "$rc" = "$2" ] && printf '%s' "$said" | grep -qF -- "$3"; then good "$1"; else bad "$1 rc=$rc: $(printf '%s' "$said" | tail -12)"; fi
}

make
expect "a system that runs as its disk says has no other difference" 0 ", 0 other"
expect "a question without an answer outside, with its reason, is said" 0 "- said: what the rules say: who-starts: not_answered outside, pass inside"

# A finding that says itself what becomes of it at the start.
later() { # what it says of the disk, what it says inside or nothing, the setting inside
  python3 -I - "$@" <<'P'
import json, sys
outside, inside, runs = sys.argv[1:4]
def put(name, why):
    report = json.load(open(name))
    rules = report["data"]["report"]["rules"] if "data" in report else report["rules"]
    rule = next(rule for rule in rules if rule["id"] == "ssh-server-settings")
    one = {"row": "MaxAuthTries", "what": "MaxAuthTries", "why": why}
    rule.update(outcome="fail" if why else "pass", findings=[one] if why else [], count=int(bool(why)))
    json.dump(report, open(name, "w"))
put("first.json", outside)
put("inside/answers/look.json", inside)
says = open("inside/answers/sshd").read().replace("maxauthtries 6", "maxauthtries " + runs)
open("inside/answers/sshd", "w").write(says)
P
}
BY_A_LIST=' `/usr/sbin/harden` changes that file at the start, by a list that was not followed.'
make; later "Six tries.$BY_A_LIST" "Six tries." 6
expect "what a finding says of the start besides is said" 0 "- said: what the rules say: ssh-server-settings: MaxAuthTries"
make; later "Six tries.$BY_A_LIST" "Four are too many." 6
expect "another sentence is still another" 1 "- OTHER: what the rules say: ssh-server-settings: MaxAuthTries"
make; later "Six tries.$BY_A_LIST" "" 3
expect "one that is gone once the system runs was said to be changed" 0 "- said: what the rules say: ssh-server-settings: only outside: MaxAuthTries"
expect "and so was the setting itself" 0 "- said: settings of the SSH server: MaxAuthTries: bad outside, good inside"
make; later "Six tries." "" 3
expect "without a word about it nothing was said" 1 ", 2 other"
make; later 'It is not set. What `/usr/sbin/harden` sets `kernel.x` to is known only once it runs.' "" 3
expect "a value that is known only once it runs was said to be" 0 ", 0 other"

# Where the test starts the kernel itself, what it is told comes from the test.
make; printf 'root=/dev/vda2 rw\n' | tee inside/answers/our-line >inside/answers/kernel-line
expect "a line of ours is ours" 0 "- ours: what the kernel is told"
make; printf 'root=/dev/vda2 rw\n' >inside/answers/our-line; printf 'root=/dev/vda2 rw init=/x\n' >inside/answers/kernel-line
expect "one that is not quite ours is another" 1 "- OTHER: what the kernel is told"

# Findings of the running system alone.
finding() { # path...
  python3 -I - "$@" <<'P'
import json, sys
name = "inside/answers/look.json"
report = json.load(open(name))
rule = next(rule for rule in report["rules"] if rule["id"] == "no-secrets-on-disk")
rule.update(outcome="fail", count=len(sys.argv) - 1, findings=[{"what": path, "why": "w"} for path in sys.argv[1:]])
json.dump(report, open(name, "w"))
P
}
# One more sentence in the report of the disk.
limit() { # sentence
  python3 -I - "$1" <<'P'
import json, sys
whole = json.load(open("first.json"))
whole["data"]["report"]["limits"].append(sys.argv[1])
json.dump(whole, open("first.json", "w"))
P
}
# What the last comparison left for people to read.
to_read() { # name wanted-text
  if jq -e --arg text "$2" 'any(.[]; .what | contains($text))' to-read.json >/dev/null; then good "$1"; else bad "$1: $(cat to-read.json)"; fi
}
make; finding /etc/site.key; printf '900\t/etc/site.key\t/etc/site.key\n' >inside/answers/changed
expect "a finding that only the running system has is noticed" 1 "- OTHER: what the rules say: no-secrets-on-disk: only inside:  /etc/site.key"
make; finding /etc/site.key; printf '1001\t/etc/site.key\t/etc/site.key\n' >inside/answers/changed
expect "one the start has made is new" 0 "- new: what the rules say: no-secrets-on-disk"
make; finding /run/site.key
expect "and so is one in memory" 0 "- new: what the rules say: no-secrets-on-disk"
make; finding /srv/site.key; printf '900\t/srv/site.key\t/srv/site.key\n' >inside/answers/changed
expect "one below a place that was not looked at is said" 0 "- said: what the rules say: no-secrets-on-disk"
make; limit 'There is something about `/opt/site.key`.'; finding /opt/site.key; printf '900\t/opt/site.key\t/opt/site.key\n' >inside/answers/changed
expect "one that is named in a sentence about something else is not" 1 "- OTHER: what the rules say: no-secrets-on-disk"
# All findings count, not the first ones that stand in the report.
listed() { # many of the disk, many of the running system
  python3 -I - "$1" "$2" <<'P'
import json, sys
for name, many in ("findings.jsonl", sys.argv[1]), ("inside/answers/findings.jsonl", sys.argv[2]):
    with open(name, "w") as file:
        for rule, row, what in [("no-empty-password", None, "guest"), ("kernel-runtime-settings", "kernel-pointers", "kernel.kptr_restrict"), ("ssh-server-settings", "MaxAuthTries", "MaxAuthTries")]:
            file.write(json.dumps({"rule": rule, "row": row, "what": what, "why": "w"}) + "\n")
        for number in range(int(many)):
            file.write(json.dumps({"rule": "no-secrets-on-disk", "what": f"/etc/{number}.key", "why": "w"}) + "\n")
P
}
make; listed 60 60
expect "sixty findings on both sides are the same" 0 ", 0 other"
make; listed 60 67
expect "seven more in the running system are noticed, far behind the first ones" 1 "SUMMARY 26 the same, 7 other"
make; listed 60 60; echo '{"rule": "no-secrets-on-disk", "not_listed": 4}' >>findings.jsonl
expect "a list with less than all is noticed" 1 "4 findings outside are not listed"
make; python3 -I -c 'import json; n="inside/answers/look.json"; r=json.load(open(n)); [f.update(why="another") for x in r["rules"] for f in x["findings"] if f["what"] == "guest"]; json.dump(r, open(n, "w"))'
expect "the same finding for another reason is noticed" 1 "- OTHER: what the rules say: no-empty-password:  guest: outside 'w', inside 'another'"
make; python3 -I -c 'import json; n="inside/answers/look.json"; r=json.load(open(n)); r["rules"]=[x for x in r["rules"] if x["id"]!="no-secrets-on-disk"]; json.dump(r, open(n, "w"))'
expect "a rule without an answer from inside is noticed" 1 "no-secrets-on-disk: no answer from inside"

make; echo 'root=LABEL=x init=/bin/sh' >inside/answers/kernel-line
expect "a kernel that is told something else is noticed" 1 "- OTHER: what the kernel is told"
make; change outside/kernel-lines '"sure":true' '"sure":false'; echo 'root=LABEL=y' >inside/answers/kernel-line
expect "where it was not certain the report has to say that" 1 "- OTHER: what the kernel is told"
limit '`x` stands in the line of the kernel, and what the kernel is told is not known.'
expect "and when it does it is said" 0 "- said: what the kernel is told"
make; : >outside/kernel-lines
expect "where nothing was known and nobody said so it is noticed" 1 "nothing is known of it from outside"
make; echo /bin/busybox >inside/answers/first
expect "another first program is noticed" 1 "- OTHER: the first program"

make; printf '50\t1\t0\t/usr/bin/nobody-knows\t0::/system.slice/unknown.service\t/usr/bin/nobody-knows \n' >>inside/answers/processes
expect "a process that nothing was seen to start is noticed" 1 "- OTHER: processes that run: /usr/bin/nobody-knows (unknown.service, 1 of it)"
make; printf '50\t1\t0\t/usr/bin/dash\t0::/system.slice/x.service\t/bin/sh /opt/.x/back.sh \t/usr/bin/dash\n51\t1\t0\t/usr/bin/python3.13\t0::/system.slice/x.service\tpython3 /opt/.x/back.py \t\n' >>inside/answers/processes
expect "a script that nothing starts is noticed, whatever reads it" 1 "- OTHER: processes that run: /opt/.x/back.sh (x.service, 1 of it)"
expect "whatever reads it" 1 "- OTHER: processes that run: /opt/.x/back.py (x.service, 1 of it)"
make; printf '50\t1\t0\t/usr/bin/dash\t0::/\t/bin/sh /etc/what-is-there \t/usr/bin/dash\n' >>inside/answers/processes
expect "what we start ourselves by an inittab is ours" 0 "- ours: processes that run: /etc/what-is-there"
make; printf '50\t1\t0\t/opt/.x/one\t0::/system.slice/x.service\t/usr/sbin/hello -f \t/usr/sbin/hello\n' >>inside/answers/processes
expect "and a program that calls itself like another one" 1 "- OTHER: processes that run: /opt/.x/one (x.service, 1 of it)"
make; printf '50\t23\t0\t/opt/.x/telnetd\t0::/\t/opt/.x/telnetd -l /bin/sh \t/opt/.x/telnetd\n51\t20\t0\t/usr/bin/nc\t0::/system.slice/site.service\tnc -l -p 23 -e /bin/sh \t/usr/bin/nc\n' >>inside/answers/processes
expect "what a known program starts is no difference by itself" 0 "- new: processes that run: /opt/.x/telnetd"
to_read "but somebody has to read about it" "/opt/.x/telnetd (no unit, 1 of it): /opt/.x/telnetd -l /bin/sh , started by /usr/sbin/hello"
to_read "and about what runs in its service" "/usr/bin/nc (site.service, 1 of it)"
make; printf '50\t23\t0\t/usr/sbin/hello\t0::/\thello: worker \t/usr/sbin/hello\n' >>inside/answers/processes
expect "a program that starts itself again is one with it" 0 "| processes that run | 4 | 0 | 0 | 0 | 1 | 0 |"
make; printf '50\t1\t0\t/var/tmp/site\t0::/\t/var/tmp/site -f \t/var/tmp/site\n' >>inside/answers/processes
echo '/etc/crontab: site --now' >>outside/starts
expect "the same name at another place is another program" 1 "- OTHER: processes that run: /var/tmp/site"
make; printf '50\t1\t0\t/bin/busybox\t0::/\t/sbin/hello -f \t/bin/busybox\n' >>inside/answers/processes
expect "a program with many names is known by the one it was called with" 0 ", 0 other"
make; printf 'Id=late.service\nFragmentPath=/run/systemd/generator/late.service\nExecMainStartTimestamp=Sat\n' >inside/answers/units-more
expect "a unit that was written at the start is new" 0 "- new: services that systemd started: late.service"
to_read "and somebody has to read about that, too" "late.service"
limit '1 program writes units at the start: `/usr/lib/systemd/system-generators/x`; what they start is not known.'
expect "unless the report says that some are" 0 "- said: services that systemd started: late.service"
make; echo '/usr/lib/systemd/systemd: /usr/bin/another x' >>outside/starts; echo /usr/bin/another >inside/answers/first
expect "a first program that hands over to another one is known by what it starts" 0 ", 0 other"
make; printf 'Id=other.service\nFragmentPath=/usr/lib/systemd/system/other.service\nExecMainStartTimestamp=Sat\n' >inside/answers/units-more
expect "a service that was not seen to start is noticed" 1 "- OTHER: services that systemd started: other.service"

make; echo 'late:x:0:0::/:/bin/sh' >>inside/answers/passwd
expect "an account that only runs is noticed" 1 "- OTHER: lines of /etc/passwd: late"
make; echo 'late:x:1001:1001::/:/bin/sh' >>inside/answers/passwd; printf '1005\t/etc/passwd\t/etc/passwd\n' >inside/answers/changed
expect "one the start has made is new" 0 "- new: lines of /etc/passwd: late"
to_read "and somebody has to read about it" "lines of /etc/passwd: late"
make; printf 'root empty\nguest empty\n' >inside/answers/passwords
expect "a password that is gone is noticed" 1 "- OTHER: accounts without a password: root: empty inside alone"
make; printf 'drwxrwxrwx 20 0 0 4096 Dec 1 00:00 /\n-rw-r----- 1 0 42 20 Dec 1 00:00 /etc/shadow\n' >inside/answers/rights
expect "other rights are noticed" 1 "- OTHER: rights of directories and lists of accounts: /"
printf '1005\t/\t/\n' >inside/answers/changed; ask >/dev/null
to_read "and read when the start has given them" "rights of directories and lists of accounts: /: outside"
make; limit 'In `/etc` and `/var` only programs were looked at.'; echo 'drwxr-xr-x 0 0 /etc' >>outside/rights; echo 'drwxrwxrwx 20 0 0 4096 Dec 1 00:00 /etc' >>inside/answers/rights
expect "a sentence about files of a directory excuses no other rights of it" 1 "- OTHER: rights of directories and lists of accounts: /etc"
make; limit '9 such programs are only registered in the package database (dpkg), and whoever can write to the disk can write there too: `/usr/bin/su`.'
change inside/answers/privileged ' 1 0 0 900' ' 1 1000 0 900'
expect "nor does a list of names excuse another owner" 1 "- OTHER: programs with more rights: /usr/bin/su"
make; printf -- '-rwsr-xr-x 1 0 0 900 Dec 1 00:00 /usr/bin/more\n' >>inside/answers/privileged
expect "one more program with more rights is noticed" 1 "- OTHER: programs with more rights: /usr/bin/more"

make; change inside/answers/mounts '253:1 / /boot' '253:3 / /boot'
expect "another partition at a place is noticed" 1 "- OTHER: where things are mounted: /boot: / of partition 3 inside, outside partition 1"
make; after_the_first inside/answers/mounts '24 20 253:2 /opt/etc /etc rw - ext4 /dev/vda2 rw'
expect "another directory of the same partition over a place is noticed" 1 "- OTHER: where things are mounted: /etc: /opt/etc of partition 2 inside, outside nothing"
echo '{"at": "/etc", "source": "/opt/etc", "kind": "none", "options": ["bind"], "by": "/etc/fstab"}' >outside/mounts
expect "unless the disk says that it is shown there" 0 ", 0 other"
make; after_the_first inside/answers/mounts '24 20 253:2 /etc /etc ro - ext4 /dev/vda2 rw'
expect "a directory that is only shown at its own place is the same" 0 ", 0 other"
make; after_the_first inside/answers/mounts '24 20 0:44 / /etc rw - tmpfs tmpfs rw'
expect "memory over a place is noticed" 1 "- OTHER: where things are mounted: /etc: tmpfs of tmpfs inside"
make; change inside/answers/mounts '^20 .*' '20 1 0:38 /root / rw - btrfs /dev/vda2 rw,subvol=/root'; after_the_first inside/answers/mounts '24 20 0:38 /home /home rw - btrfs /dev/vda2 rw,subvol=/home'
printf '253:1 1 vda1\n253:2 2 vda2\n' >inside/answers/partitions
change first.json '"root": 2,' '"root": 2, "root_subvolume": "root",'
echo '{"at": "/home", "source": "UUID=x", "kind": "btrfs", "options": ["subvol=home"], "by": "/etc/fstab"}' >outside/mounts
expect "parts of a btrfs are where the disk says" 0 ", 0 other"
change inside/answers/mounts '0:38 /home /home' '0:38 /old /home'
expect "and another part there is noticed" 1 "- OTHER: where things are mounted: /home: /old of partition 2 inside"
make; change inside/answers/mounts '^.*vda1.*\n' ''
expect "a partition that is not mounted is noticed" 1 "not mounted inside"
make; change inside/answers/mounts '^21 .*' '21 20 0:30 / /boot rw - autofs systemd-1 rw'
expect "one that waits for its first use is not" 0 "- said: where things are mounted: /boot"

# A small device: what is on the disk is only read, and what changes lies over
# it.
layered() {
  {
    printf '18 29 253:2 / /rom ro - squashfs /dev/root ro\n26 29 7:0 / /overlay rw - ext4 /dev/loop0 rw\n'
    printf '29 1 0:26 / / rw - overlay overlayfs:/overlay rw,lowerdir=/,upperdir=/overlay/upper,workdir=/overlay/work\n21 29 253:1 / /boot rw - vfat /dev/vda1 rw\n'
  } >inside/answers/mounts
}
make; layered
expect "a root that is put together lies where its lowest layer does" 0 "| where things are mounted | 3 | 0 | 0 | 0 | 0 | 0 |"
make; layered; finding /etc/site.key /overlay/upper/etc/site.key; printf '1001\t/etc/site.key\t/etc/site.key\n' >inside/answers/changed
expect "what is shown a second time is said to be" 0 "- twice: what the rules say: no-secrets-on-disk: only inside:  /overlay/upper/etc/site.key"
make; layered; finding /rom/etc/site.key
expect "what is there under its second name alone is noticed" 1 "- OTHER: what the rules say: no-secrets-on-disk: only inside:  /rom/etc/site.key"
make; layered; finding /overlay/upper/etc/site.key; printf '1001\t/overlay/upper/etc/site.key\t/overlay/upper/etc/site.key\n' >inside/answers/changed
expect "what the start made is that under its second name alone, too" 0 "- new: what the rules say: no-secrets-on-disk: only inside:  /overlay/upper/etc/site.key"
make; layered; finding /overlay/upper/etc/site.key; printf '999\t/overlay/upper/etc/site.key\t/overlay/upper/etc/site.key\n' >inside/answers/changed
expect "and what is older than the start is not" 1 "- OTHER: what the rules say: no-secrets-on-disk: only inside:  /overlay/upper/etc/site.key"

make; change inside/answers/settings 'protected_symlinks\t1' 'protected_symlinks\t0'
expect "a setting that is not what a row held is noticed" 1 "- OTHER: settings of the running kernel: links: good outside, bad inside"
make; change first.json '"links", ' '"links", "redirects", '
printf 'net/ipv4/conf/all/forwarding\t%s\nnet/ipv4/conf/all/accept_redirects\t0\nnet/ipv4/conf/default/accept_redirects\t1\n' 1 >>inside/answers/settings
expect "whoever passes on packets is told no other way" 0 "settings of the running kernel"
change inside/answers/settings 'forwarding\t1' 'forwarding\t0'
expect "whoever does not is" 1 "- OTHER: settings of the running kernel: redirects: good outside, bad inside"
make; change inside/answers/settings 'kptr_restrict\t0' 'kptr_restrict\t1'
expect "and one that a row was wrong to blame" 1 "kernel-pointers: bad outside, good inside"
make; printf 'kernel/osrelease\t6.12.1\nkernel/perf_event_paranoid\t1\n' >>inside/answers/settings
expect "whoever may measure the kernel gets its addresses" 0 "settings of the running kernel"
change inside/answers/settings 'paranoid\t1' 'paranoid\t2'
expect "and nobody else does since 4.15" 1 "kernel-pointers: bad outside, good inside"
change inside/answers/settings '^.*paranoid.*\n' ''
expect "nor where a kernel cannot be measured at all" 1 "kernel-pointers: bad outside, good inside"
change inside/answers/settings 'osrelease\t6.12.1' 'osrelease\t4.14.9'
expect "but before that everybody did" 0 "settings of the running kernel"
make; change inside/answers/sshd '^maxauthtries 6' 'maxauthtries 3'
expect "the SSH server says for itself what holds" 1 "- OTHER: settings of the SSH server: MaxAuthTries: bad outside, good inside"
make; change first.json '"StrictModes", ' '"StrictModes", "PermitEmptyPasswords", '
printf 'permitemptypasswords yes\npasswordauthentication yes\n' >>inside/answers/sshd
expect "a server that takes empty passwords is noticed" 1 "- OTHER: settings of the SSH server: PermitEmptyPasswords: good outside, bad inside"
printf 'authenticationmethods publickey\n' >>inside/answers/sshd
expect "one that takes none at all takes no empty ones" 0 "settings of the SSH server"

make; rm inside/answers/finished
expect "a system that did not start is no result" 2 "did not start"
make; rm outside/starts
expect "neither is a disk that was not read" 2 "was not read"
make; : >inside/answers/processes
expect "nor a list with nothing in it" 2 "processes: nothing is in it"
make; : >inside/answers/units; : >inside/answers/units-more
expect "nor services that nobody wrote down" 2 "systemd did not say which services it has started"
make; echo '{}' >first.json
expect "nor a look without a report" 2 "there is no report in it"

printf '\nSUMMARY %d passed, %d failed\n' "$GOOD" "$BAD"
[ "$BAD" -eq 0 ]
