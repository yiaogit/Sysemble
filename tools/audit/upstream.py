#!/usr/bin/env python3
"""What a new release of the published rules would change for our tables.

    python3 -I tools/audit/upstream.py <clone> <older> <newer> [options]

<clone> is a git clone of https://github.com/ComplianceAsCode/content
(BSD-3-Clause), <older> and <newer> are two of its tags. Nothing is fetched
and nothing of the clone is run; it is only read.

The requirements of `sysemble audit` are tables of our own
(crates/sysemble-audit). A row names the published rules it comes from. This
script reads the published rules that do not depend on a distribution, and
says which are new, which are gone, and which want another value than before,
and whether a row of ours names them. What to do about it is for a person to
decide: nothing is changed here.

Options:
  --requirements <file>  our rows, as `cargo run -q -p sysemble-audit
                         --example look -- --requirements` prints them;
                         without it that command is run
  --only-in <file>       leave out rules that this data stream does not have
                         (ssg-debian13-ds.xml, for instance)
  --missing              also list every general rule of <newer> that no row
                         of ours names
  --json                 for programs
"""
import argparse
import json
import os
import re
import subprocess
import sys

# A rule is general when what decides it is one of these templates, or when it
# is written by hand in one of these places. The others hold only where some
# distribution's packages, services, audit daemon or login stack are.
TEMPLATES = {
    "sysctl": "kernel settings",
    "kernel_module_disabled": "drivers",
    "mount_option": "mount options",
    "mount": "partitions",
    "file_permissions": "permissions",
    "file_owner": "owners",
    "file_groupowner": "groups",
    "kernel_build_config": "kernel build",
    "sshd_lineinfile": "SSH",
}
PLACES = {
    "linux_os/guide/system/accounts/accounts-restrictions/": "accounts",
    "linux_os/guide/system/accounts/accounts-session/": "accounts",
    "linux_os/guide/system/permissions/files/": "files",
    "linux_os/guide/services/ssh/": "SSH",
}
# What a template asks for. Its other variables say how the rule is tested or
# are values for one distribution alone (`uid@ubuntu2404`).
WANTED = {
    "sysctlvar", "sysctlval", "operation", "kernmodule", "mountpoint", "mountoption",
    "filepath", "filemode", "file_regex", "uid", "gid", "config", "value", "variable",
    "parameter", "min_size",
}
SAME = {"uid_or_name": "uid", "fileuid": "uid", "gid_or_name": "gid", "filegid": "gid"}


def git(clone, *words, given=None):
    done = subprocess.run(["git", "-C", clone, *words], input=given, capture_output=True)
    if done.returncode != 0:
        sys.exit("git %s: %s" % (words[0], done.stderr.decode(errors="replace").strip()))
    return done.stdout


def rule_files(clone, tag):
    """The text of every rule.yml of a release, by the rule's name."""
    names = []
    for line in git(clone, "ls-tree", "-r", tag).decode(errors="replace").splitlines():
        meta, _, path = line.partition("\t")
        if path.startswith("linux_os/") and path.endswith("/rule.yml"):
            names.append((path, meta.split()[2]))
    given = "".join(blob + "\n" for _, blob in names).encode()
    answer = git(clone, "cat-file", "--batch", given=given)
    found, at = {}, 0
    for path, _ in names:
        end = answer.index(b"\n", at)
        size = int(answer[at:end].split()[2])
        found[path.split("/")[-2]] = (path, answer[end + 1:end + 1 + size].decode(errors="replace"))
        at = end + size + 2
    return found


def block(text, name):
    """The lines under a top-level key, without the lines only the build reads."""
    found = re.search(r"^%s:.*?(?=^[^\s#{]|\Z)" % name, text, re.S | re.M)
    if not found:
        return ""
    return re.sub(r"\{\{[%#].*?[%#]\}\}", "", found.group(0), flags=re.S)


def plain(value):
    return value.strip().strip("'\"")


def reading(path, text):
    """What a rule is about: its family, what it wants, and its numbers."""
    template = block(text, "template")
    name = re.search(r"^\s+name:\s*(\S+)", template, re.M)
    name = plain(name.group(1)) if name else ""
    family = TEMPLATES.get(name)
    if family is None and not name:
        family = next((what for place, what in PLACES.items() if path.startswith(place)), None)
    if family is None:
        return None
    wanted, last = {}, None
    for line in template.splitlines():
        item = re.match(r"\s+-\s+(.+?)\s*$", line)
        pair = re.match(r"\s+([a-z_]+)(@\w+)?:\s*(.*?)\s*$", line)
        if item and last:
            wanted.setdefault(last, [])
            if isinstance(wanted[last], list):
                wanted[last].append(plain(item.group(1)))
        elif pair:
            last = None
            key = SAME.get(pair.group(1), pair.group(1))
            if pair.group(2) or key not in WANTED:
                continue
            if pair.group(3):
                wanted[key] = plain(pair.group(3))
            else:
                last = key
    references = {}
    for line in block(text, "references").splitlines()[1:]:
        pair = re.match(r"\s+(nist|disa|srg|cis(?:@\w+)?|stigid(?:@\w+)?):\s*(.+?)\s*$", line)
        if pair:
            references[pair.group(1)] = plain(pair.group(2))
    severity = re.search(r"^severity:\s*(\S+)", text, re.M)
    title = re.search(r"^title:\s*(.+?)\s*$", text, re.M)
    return {
        "family": family,
        "wanted": wanted,
        "severity": plain(severity.group(1)) if severity else "",
        "title": plain(title.group(1)) if title else "",
        "references": references,
    }


def general(clone, tag, only):
    found = {}
    for name, (path, text) in rule_files(clone, tag).items():
        if only is not None and name not in only:
            continue
        rule = reading(path, text)
        if rule is not None:
            found[name] = rule
    return found


def our_rows(path):
    if path:
        with open(path, encoding="utf-8") as file:
            rows = json.load(file)
    else:
        root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        done = subprocess.run(
            ["cargo", "run", "-q", "-p", "sysemble-audit", "--example", "look", "--", "--requirements"],
            cwd=root, capture_output=True, text=True)
        if done.returncode != 0:
            sys.exit("the list of our rows: %s" % done.stderr.strip()[-600:])
        rows = json.loads(done.stdout)
    named = {}
    for row in rows:
        for name in row.get("upstream", []):
            named.setdefault(name, []).append("%s/%s" % (row["rule"], row["id"]) if row.get("id") else row["rule"])
    return len(rows), named


def built(value):
    """Whether a value is only known once the rules are built for some distribution."""
    return "{{{" in (" ".join(value) if isinstance(value, list) else value)


def compared(older, newer, named):
    changed, by_build = [], []
    for name in sorted(set(older) & set(newer)):
        before, after = older[name]["wanted"], newer[name]["wanted"]
        # A value that one of the two does not write is another way of
        # writing the rule, not another requirement.
        keys = [key for key in sorted(set(before) & set(after)) if before[key] != after[key]]
        if any(built(before[key]) or built(after[key]) for key in keys):
            by_build.append(name)
        elif keys:
            changed.append({"rule": name, "ours": named.get(name, []),
                            "before": {k: before[k] for k in keys}, "after": {k: after[k] for k in keys}})
    listed = lambda names, rules: [
        {"rule": n, "ours": named.get(n, []), **rules[n]} for n in sorted(names, key=lambda n: (rules[n]["family"], n))]
    return {
        "new": listed(set(newer) - set(older), newer),
        "gone": listed(set(older) - set(newer), older),
        "changed": changed,
        "by_build": by_build,
    }


def words(wanted):
    return ", ".join("%s=%s" % (k, " ".join(v) if isinstance(v, list) else v) for k, v in sorted(wanted.items()))


def main():
    parser = argparse.ArgumentParser(usage=__doc__, add_help=True)
    parser.add_argument("clone")
    parser.add_argument("older")
    parser.add_argument("newer")
    parser.add_argument("--requirements")
    parser.add_argument("--only-in")
    parser.add_argument("--missing", action="store_true")
    parser.add_argument("--json", action="store_true")
    given = parser.parse_args()
    only = None
    if given.only_in:
        with open(given.only_in, encoding="utf-8", errors="replace") as file:
            only = set(re.findall(r'<(?:[\w.-]+:)?Rule\s[^>]*id="xccdf_org\.ssgproject\.content_rule_([^"]+)"', file.read()))
        if not only:
            sys.exit("%s has no rules" % given.only_in)
    count, named = our_rows(given.requirements)
    older, newer = (general(given.clone, tag, only) for tag in (given.older, given.newer))
    answer = compared(older, newer, named)
    answer["general"] = len(newer)
    answer["covered"] = sorted(n for n in newer if n in named)
    answer["missing"] = [{"rule": n, "family": newer[n]["family"], "wanted": newer[n]["wanted"], "severity": newer[n]["severity"], "title": newer[n]["title"]}
                         for n in sorted(newer, key=lambda n: (newer[n]["family"], n)) if n not in named]
    # A row that names a rule which is in neither release has a spelling
    # mistake, or its rule was gone before.
    answer["unknown"] = sorted(n for n in named if n not in older and n not in newer)
    if given.json:
        print(json.dumps(answer, indent=2, ensure_ascii=False))
        return
    print("%s -> %s: %d general rules, %d of them named by our %d rows" % (given.older, given.newer, len(newer), len(answer["covered"]), count))
    for what, title in (("new", "New"), ("gone", "Gone")):
        print("\n%s: %d" % (title, len(answer[what])))
        for rule in answer[what]:
            print("  %-13s %s [%s]%s%s" % (rule["family"], rule["rule"], rule["severity"],
                                         "  " + words(rule["wanted"]) if rule["wanted"] else "  " + rule["title"],
                                         "  = " + ", ".join(rule["ours"]) if rule["ours"] else ""))
    print("\nAnother value than before: %d" % len(answer["changed"]))
    for rule in answer["changed"]:
        print("  %s: %s -> %s%s" % (rule["rule"], words(rule["before"]), words(rule["after"]),
                                    "  = " + ", ".join(rule["ours"]) if rule["ours"] else "  (no row of ours)"))
    if answer["by_build"]:
        print("\nWritten with a name that only the build knows, so not compared: %s" % ", ".join(answer["by_build"]))
    families = {}
    for name, rule in newer.items():
        have = families.setdefault(rule["family"], [0, 0])
        have[0] += name in named
        have[1] += 1
    print("\nNamed by our rows, by family: %s" % ", ".join("%s %d of %d" % (f, a, b) for f, (a, b) in sorted(families.items())))
    if given.missing:
        print("\nNo row of ours: %d" % len(answer["missing"]))
        for rule in answer["missing"]:
            print("  %-13s %s [%s]  %s" % (rule["family"], rule["rule"], rule["severity"], words(rule["wanted"]) or rule["title"]))
    if answer["unknown"]:
        print("\nNamed by our rows and in neither release: %s" % ", ".join(answer["unknown"]))


if __name__ == "__main__":
    main()
