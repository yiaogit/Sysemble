#!/usr/bin/env python3
"""Which ready-made rules ask something that ours do not, and what becomes of
each (docs/design/0041-what-more-to-ask.md).

    python3 -I tools/method/ready_made.py check [--streams <folder>] [--requirements <file>]
    python3 -I tools/method/ready_made.py count
    python3 -I tools/method/ready_made.py draw <how many> [<turn> [<settled how>]]
    python3 -I tools/method/ready_made.py sort --streams <folder> --requirements <file>

The ready-made rules are those of the SCAP Security Guide 0.1.83 for four
systems (STREAMS). <folder> has its files, `ssg-rhel9-ds.xml` and so on; they
are big, and not in this repository. docs/method/ready-made-sorted.json has one
entry for every rule that one of the four has:

  rule, in     its name without the common prefix, and which of the four have it
  covered_by   our rules or rows that ask the same: `rule` or `rule/row`
  class        where nothing of ours does, one of CLASSES
  why          in one sentence; nothing where a row of ours names the rule
  proposal     the section of 0041 that would ask it, by the name in its
               heading; `left-out` where it says why nothing will
  settled      how: `row` (a row of ours names it), `name` (its name fits one
               of PATTERNS, where the whole family is the same), `read`
               (somebody read what it says)

`sort` writes the entries that a row or a name settles, keeps those that were
read, and names the rules nobody has decided about. `check` ends with 1 when
one is missing, is there twice, or says something that is not so. Without
<folder> it holds the list against how many rules each of the four has and
against the SHA-256 of all their names, which were taken down when the files
were read. <file> is our rows as `cargo run -p sysemble-audit --example look --
--requirements` prints them; without it the names are looked for in the
sources. `draw` takes rules by lot, to read them again: of all, or of those that
were settled one way.
"""
import argparse
import collections
import glob
import hashlib
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SORTED = os.path.join(ROOT, "docs/method/ready-made-sorted.json")
DESIGN = os.path.join(ROOT, "docs/design/0041-what-more-to-ask.md")
SOURCES = os.path.join(ROOT, "crates/sysemble-audit/src")
PREFIX = "xccdf_org.ssgproject.content_rule_"

# How many rules each file has, and the SHA-256 of all of them (`digest`).
STREAMS = {"rhel9": 1544, "ubuntu2204": 639, "debian13": 802, "openembedded": 447}
DIGEST = "7d7208aec9a6526653b86f2daee874a99fe673a6315598f8ff962991b8e94c69"

CLASSES = {
    "any": "说得通，盘上也答得出",
    "purpose": "看系统做什么用，要先有声明",
    "this-system": "只对一家发行版或一种产品",
    "not-on-disk": "盘上答不出",
    "old": "过时了，或者来源自己也说不该",
}
SETTLED = ("row", "name", "read")
LEFT_OUT = "left-out"

# The first one that fits the whole name counts: pattern, class, proposal, why.
# A family is here only when what is true of one of them is true of all; the
# ones that are not like the rest were read, and that goes before a pattern.
PATTERNS = [
    (r"sebool_\w+", "this-system", None,
     "SELinux 一份现成策略里的开关，名字是那份策略自己起的；没有装它的系统没有这个开关"),
    (r"zipl_\S+", "this-system", None,
     "只说大型机（s390x）的启动程序 zipl；内核的启动行写了什么，不管由谁写的我们都看"),
    (r"audit_rules_\w+|audit_(access|create|delete|modify|owner_change|perm_change)_(failed|success)(_aarch64|_ppc64le)?"
     r"|audit_(module_load|service_management|ospp_general)(_aarch64|_ppc64le)?|audit_privileged_commands_\w+|auditd_\w+"
     r"|(package|service)_(audit|auditd|audit-libs|audispd-plugins|audit-audispd-plugins)_(installed|enabled)", "purpose", None,
     "要不要留审计记录、记哪些事、存多久，由用途定：说明书里还没有“留哪些记录”这一项"),
    (r"aide_\w+|package_aide_installed", "purpose", None,
     "要不要装一个定时比对文件的程序，由造的人定；根只读、整个换掉来更新的系统另有办法"),
    (r"banner_etc_\w+|sshd_enable_warning_banner(_net)?", "purpose", None,
     "登录前后显示什么话，是一个单位自己的规定；谁能改这些文件已有一行管（login-messages）"),
    (r"partition_for_\w+", "purpose", None,
     "分几个区由造的人定；分出来的该加什么限制已有一张表管（mounts-restricted）"),
    (r"(package|service|timer)_(apport|crypto-policies|dnf-automatic|iprutils|libselinux|mcafeetp|mcstrans|MFEhiplsm"
     r"|policycoreutils\S*|rhnsd|setroubleshoot\S*|subscription-manager)_(removed|disabled|installed|enabled)|dnf-automatic_\w+", "this-system", None,
     "只有一家发行版、一种产品或一份 SELinux 策略才有的软件包和服务"),
    (r"(package|service)_(firewalld|ip6tables|iptables|iptables-persistent|nftables|ufw)_(removed|disabled|installed|enabled)"
     r"|(set_|configure_|configured_|unnecessary_)?(firewalld|ufw|nftables|iptables|ip6tables)_\w+|firewalld-backend|set_(ipv6_)?loopback_traffic",
     "purpose", "protections-in-effect",
     "用哪一种包过滤、放行哪些口由用途定（说明书的 ports）；规则装在盘上、开机却没有谁装进内核，不用声明也问得出"),
    (r"(package|service|socket)_(389-ds-base|avahi|avahi-daemon|bind|cockpit|cups|cyrus-imapd|dhcp|dhcpd|dhcpd6|dnsmasq|dovecot|freeradius"
     r"|httpd|kea\w*|krb5-server|named|net-snmp|nfs|nfs-kernel-server|nfs-utils|nginx|openldap-servers|openssh-server|qpidd|quagga|rdisc"
     r"|rpcbind|rsync|rsyncd|samba|sendmail|slapd|smb|snmpd|squid|sshd|systemd-journal-remote|talk-server|tftp|tftp-server|xinetd|ypserv)"
     r"_(removed|disabled)", "purpose", "listens-as-declared",
     "这个服务该不该有由用途定：说明书写明开哪些口，一条就问完开机会听网络的每一个"),
    (r"(package|service|socket|timer)_[\w.+-]+_(removed|disabled)", "purpose", None,
     "要不要这个软件由用途定（说明书的 components）；装着不用的程序本身不是毛病"),
    (r"(package|service|socket|timer)_[\w.+-]+_(installed|enabled)", "purpose", None,
     "用不用它、用哪一种由造的人定：名单点的是一家发行版挑的那个软件包"),
    (r"kernel_module_\w+_disabled", "purpose", None,
     "这几个驱动很多系统正用着（无线、只读的根、启动分区、容器、IPv6），关不关由用途定"),
    (r"dconf_gnome_\w+", "this-system", None,
     "只对装了 GNOME 桌面的系统：它的设置库里的一个键"),
    (r"accounts_password_pam_(dcredit|lcredit|ucredit|ocredit|minclass|maxrepeat|maxclassrepeat|maxsequence)", "old", None,
     "口令里必须有哪几类字、不许几个字连着：NIST SP 800-63B-4（3.1.1.2）叫不要这样要求，改查人人会先试的口令"),
    (r"accounts_(maximum|minimum)_age_login_defs|accounts_password_(warn_age_login_defs|set_(max|min)_life_(existing|root)|set_warn_age_existing)",
     "old", None, "定期换口令的那一套（最多、最少用几天，提前几天提醒）：NIST SP 800-63B-4（3.1.1.2）叫不要定期换，有泄露的迹象才换"),
    (r"accounts_passwords?_pam_faillock_\w+|account_passwords?_pam_faillock_\w+", "any", LEFT_OUT,
     "试错太多次要挡住：问得通，可是挡的办法一家一个样；理由见 0041 第 5 节“挡住一直试口令的人”"),
    (r"accounts_password_pam_pwhistory_\w+", "purpose", None,
     "不许再用旧口令：只对在这台机器上改口令的人，先要知道有没有这样的人"),
    (r"(file|dir|directory)_(groupowner|owner|permissions|groupownerships|ownerships|group_ownership|ownership|access)_var_log\S*"
     r"|(file|dir)_(groupowner|owner|permissions)_system_journal", "any", LEFT_OUT,
     "日志谁能读、归谁：镜像里多半还没有日志；谁都能改的已有规则管（0041 第 5 节）"),
    (r"sysctl_net_ipv6_conf_(all|default)_(accept_ra\w*|autoconf|forwarding|max_addresses|router_solicitations|disable_ipv6)", "purpose", None,
     "用不用 IPv6、地址是不是由网络给、是主机还是路由器，由造的人说"),
    (r"chronyd_\w+|ntpd?_\w+|service_timesyncd_configured", "purpose", None,
     "跟谁对时、对得多勤，由用途定；没有网络的系统没有这件事"),
    (r"(usbguard|configure_usbguard)_\w+", "purpose", None,
     "许插哪些 USB 设备由用途定；做法也只有 usbguard 这一种"),
    (r"smartcard_\w+|(configure|force)_opensc_card_drivers|install_smartcard_packages", "purpose", None,
     "先要用卡登录，还要说信谁发的卡"),
    (r"(configure|harden)_\w*crypto_policy\w*|fips_\w+|crypto_policy_not_overridden", "this-system", None,
     "红帽一系用一处设置管全系统的加密，别家没有这一处"),
    (r"rsyslog_\w+|journald_\w+|systemd_journal_\w+", "purpose", None,
     "记录交给谁、存在哪里、送不送走，由用途定：说明书里还没有“留哪些记录”这一项"),
    (r"configure_(tmux|bashrc)_\w+", "purpose", None,
     "人离开以后要不要锁屏，先要知道有没有人坐在前面用"),
]


def fits(name):
    return next(({"class": kind, "proposal": proposal, "why": why} for pattern, kind, proposal, why in PATTERNS
                 if re.fullmatch(pattern, name)), None)


def of_the_streams(folder):
    """Every rule of the four files, and which of them have it."""
    found = collections.defaultdict(list)
    for stream in STREAMS:
        with open(os.path.join(folder, "ssg-%s-ds.xml" % stream), encoding="utf-8", errors="replace") as file:
            text = file.read()
        names = re.findall(r'<(?:[\w.-]+:)?Rule\s[^>]*?\bid="%s([^"]+)"' % re.escape(PREFIX), text)
        if len(names) != len(set(names)):
            sys.exit("ready_made: %s has a rule twice" % stream)
        for name in names:
            found[name].append(stream)
    return dict(found)


def digest(rules):
    """What the names of all rules, each with the systems that have it, come to."""
    lines = sorted("%s %s\n" % (name, ",".join(streams)) for name, streams in rules.items())
    return hashlib.sha256("".join(lines).encode()).hexdigest()


def read(path):
    with open(path, encoding="utf-8") as file:
        return file.read()


def named_by_rows(path):
    """From the list of our rows: what each is called, and who names which rule."""
    ours, named = set(), collections.defaultdict(list)
    for row in json.loads(read(path)):
        called = row["rule"] + ("/" + row["id"] if row.get("id") else "")
        ours.add(called)
        for name in row["upstream"]:
            named[name].append(called)
    return ours, dict(named)


def in_the_sources():
    """The rules we have, and every text that stands in the sources of the rules:
    the names of the rows and of the ready-made rules they stand for are among
    them."""
    rules = set(re.findall(r'rule!\(\s*"([a-z0-9-]+)"', read(os.path.join(SOURCES, "catalogue.rs"))))
    texts = set()
    for path in glob.glob(os.path.join(SOURCES, "rules/*.rs")):
        texts.update(re.findall(r'"([^"\\\n]{1,120})"', read(path)))
    return rules, texts


def written(entries):
    """One line for each, as it stands in the file."""
    return "[\n" + ",\n".join(json.dumps(entry, ensure_ascii=False) for entry in entries) + "\n]\n"


def sort(folder, requirements):
    rules, (_, named) = of_the_streams(folder), named_by_rows(requirements)
    was_read = {entry["rule"]: entry for entry in json.loads(read(SORTED)) if entry["settled"] == "read"}
    entries, open_ones = [], []
    for name in sorted(rules):
        entry = {"rule": name, "in": rules[name], "covered_by": None, "class": None, "why": None, "proposal": None, "settled": "row"}
        by_name = fits(name)
        if name in named:
            entry["covered_by"] = named[name]
        elif name in was_read:
            entry.update({key: was_read[name][key] for key in ("covered_by", "class", "why", "proposal")}, settled="read")
        elif by_name:
            entry.update(by_name, settled="name")
        else:
            open_ones.append(name)
            continue
        entries.append(entry)
    with open(SORTED, "w", encoding="utf-8") as file:
        file.write(written(entries))
    for name in open_ones:
        print("nobody has decided about %s" % name)
    print("ready_made: %d rules, %d of them open; the names come to %s" % (len(rules), len(open_ones), digest(rules)))
    return 1 if open_ones else 0


def tally(entries):
    """For the covered ones and for each class: how many, and settled how."""
    of = lambda entry: "covered" if entry["covered_by"] else entry["class"]
    counts = collections.Counter((of(entry), entry["settled"]) for entry in entries)
    lines = []
    for kind, says in [("covered", "我们已经问了"), *CLASSES.items()]:
        each = [counts[kind, how] for how in SETTLED]
        lines.append("| `%s` | %s | %d | %s |" % (kind, says, sum(each), " | ".join(map(str, each))))
    each = [sum(counts[kind, how] for kind in ("covered", *CLASSES)) for how in SETTLED]
    return lines + ["| 一共 | | %d | %s |" % (sum(each), " | ".join(map(str, each)))]


def check(folder, requirements):
    wrong = []
    entries = json.loads(read(SORTED))
    names = [entry["rule"] for entry in entries]
    twice = [name for name, many in collections.Counter(names).items() if many > 1]
    wrong += ["%s is there twice" % name for name in twice]
    if names != sorted(names):
        wrong.append("the rules are not in the order of their names")
    there = {entry["rule"]: entry["in"] for entry in entries}
    for stream, many in STREAMS.items():
        have = sum(stream in streams for streams in there.values())
        if have != many:
            wrong.append("%s has %d rules, and %d are here" % (stream, many, have))
    if digest(there) != DIGEST:
        wrong.append("the names come to %s, and those of the files came to %s" % (digest(there), DIGEST))
    if folder:
        rules = of_the_streams(folder)
        wrong += ["%s is missing" % name for name in sorted(set(rules) - set(there))]
        wrong += ["%s is in none of the files" % name for name in sorted(set(there) - set(rules))]
        wrong += ["%s: other systems have it than it says" % name for name in sorted(set(rules) & set(there)) if rules[name] != there[name]]

    rules_of_ours, texts = in_the_sources()
    ours, named = named_by_rows(requirements) if requirements else (None, None)
    design = read(DESIGN)
    sections = set(re.findall(r"^#+ .*?`([a-z-]+)`", design, re.M))
    for entry in entries:
        name, by, kind, proposal, how = (entry[key] for key in ("rule", "covered_by", "class", "proposal", "settled"))
        say = lambda what: wrong.append("%s: %s" % (name, what))
        if how not in SETTLED:
            say("settled by `%s`" % how)
        if bool(by) == bool(kind):
            say("it has to be either covered or in a class")
        if kind and kind not in CLASSES:
            say("there is no class `%s`" % kind)
        if how != "row" and not entry["why"]:
            say("it does not say why")
        if proposal and proposal not in sections:
            say("0041 has no section `%s`" % proposal)
        if kind == "any" and not proposal:
            say("it makes sense for any system, and nothing says what becomes of it")
        for one in by or []:
            rule, _, row = one.partition("/")
            if (one not in ours) if ours else (rule not in rules_of_ours or row and row not in texts):
                say("we have no `%s`" % one)
        # A row of ours names it, or none does.
        by_a_row = named.get(name) if named else name in texts
        if bool(by_a_row) != (how == "row"):
            say("a row of ours names it" if by_a_row else "no row of ours names it")
        elif named and by_a_row and by_a_row != by:
            say("it is named by %s" % ", ".join(by_a_row))
        if how == "name" and {key: entry[key] for key in ("class", "why", "proposal")} != fits(name):
            say("its name says something else")
    for line in tally(entries):
        if line not in design:
            wrong.append("0041 does not have this line: %s" % line)
    for what in wrong:
        print("ready_made: %s" % what)
    if not wrong:
        ways = collections.Counter(entry["settled"] for entry in entries)
        print("ready_made: ok (%d rules: %s%s)" % (len(entries), ", ".join("%d by %s" % (ways[how], how) for how in SETTLED),
                                                    "; held against the files" if folder else ""))
    return 1 if wrong else 0


def count():
    entries = json.loads(read(SORTED))
    print("| | 说的是 | 条数 | 行里写着 | 照名字 | 读过 |\n| --- | --- | --- | --- | --- | --- |")
    print("\n".join(tally(entries)))
    proposals = collections.Counter(entry["proposal"] for entry in entries if entry["proposal"])
    print()
    for proposal, many in proposals.most_common():
        print("%4d  %s" % (many, proposal))


def draw(many, turn="0", how=None):
    entries = [entry for entry in json.loads(read(SORTED)) if how in (None, entry["settled"])]
    lot = lambda entry: hashlib.sha256("\0".join((DIGEST, turn, entry["rule"])).encode()).hexdigest()
    for entry in sorted(entries, key=lot)[:many]:
        says = ", ".join(entry["covered_by"]) if entry["covered_by"] else entry["class"]
        print("\t".join((entry["rule"], entry["settled"], says, entry["proposal"] or "-", entry["why"] or "-")))


def main():
    parser = argparse.ArgumentParser(usage=__doc__, add_help=True)
    parser.add_argument("what", choices=["check", "count", "draw", "sort"])
    parser.add_argument("rest", nargs="*")
    parser.add_argument("--streams")
    parser.add_argument("--requirements")
    given = parser.parse_args()
    if given.what == "sort":
        if not (given.streams and given.requirements):
            sys.exit(__doc__)
        return sort(given.streams, given.requirements)
    if given.what == "check":
        return check(given.streams, given.requirements)
    if given.what == "count":
        return count()
    if not given.rest:
        sys.exit(__doc__)
    return draw(int(given.rest[0]), *given.rest[1:3])


if __name__ == "__main__":
    sys.exit(main())
