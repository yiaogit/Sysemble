#!/usr/bin/env python3
"""What the ready-made rules of OpenSCAP notice of a mistake somebody made
(docs/plan/generality-test.md, section 8.2), held to the measure that
outsider.py holds ours to: something is said about the copy with the mistake
that was not said about the disk as it was.

    beside-openscap.py free <content-ds.xml> <out.xml>
    beside-openscap.py look <content-ds.xml> <root> <out.json>
    beside-openscap.py compare <before.json> <after.json>
    beside-openscap.py join <results> <system>

`free` takes out of the content what holds its rules to one system: on a
system somebody made himself every one of them says "not applicable" as it is
shipped. This is not how the rules are meant to be used; it is the most they
can do there. `look` runs all rules of it, not one profile, on a mounted root
that is not running, and writes what each rule said and what it found fault
with. `compare` prints, one a line, the rules that say something new: they
fail now and did not before, or they failed before and now find fault with one
thing more.

OpenSCAP asks <root>/proc/mounts which file systems there are, and passes
every rule that looks through all of them when there is no such list, without
having looked. So `look` gives it one, as the disk reader does: that of a
process (`stand-in`) whose root is the system's, with the options that the
system's own fstab has for each. Those rules take only what is on a device, so
the root has to be a mounted disk or image and not a layer over one.

`join` reads <results>/<system>/mistakes.json, openscap/before.<content>.json
and openscap/<n>.<content>.json, and writes openscap.json beside outsider.json:
a list of {"n", "rule", "seen", "by", "said"}. A mistake was seen when any rule
of any content says something new; that a rule speaks of something else that
the same mistake changed is not looked into, which is in their favour. For the
mistakes that are about no rule of ours somebody reads what was said
(outsider.py ask).

It needs oscap (the package openscap-scanner) and root's rights, and runs
inside a workspace. beside-openscap.sh calls it for all mistakes of a system.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

XCCDF = "{http://checklists.nist.gov/xccdf/1.2}"
RESULTS = "{http://oval.mitre.org/XMLSchema/oval-results-5}"
DEFINITIONS = "{http://oval.mitre.org/XMLSchema/oval-definitions-5}"
CHARACTERISTICS = "{http://oval.mitre.org/XMLSchema/oval-system-characteristics-5}"
RULE = "xccdf_org.ssgproject.content_rule_"
LONGEST = 1500
# Of the options of an fstab, those that are in the list of mounts.
SEEN_IN_THE_LIST = ("ro", "nosuid", "nodev", "noexec", "noatime", "nodiratime", "relatime", "strictatime", "sync", "dirsync", "nosymfollow")


def name(tag):
    return tag.rsplit("}", 1)[-1]


def free(content, out):
    with open(content, "rb") as file:
        text = file.read()
    # Written out again by a library, the many names of the file would come out
    # different and its parts would no longer find each other.
    text, many = re.subn(rb"<((?:[\w.-]+:)?platform)\s+idref=\"[^\"]*\"\s*(?:/>|>\s*</\1>)", b"", text)
    with open(out, "wb") as file:
        file.write(text)
    print("%s: %d conditions taken out" % (os.path.basename(content), many))


def what_is(item):
    """The things a test looked at in this item, in words that are the same the
    next time. An item can have many values of one kind, in any order."""
    kind, words = name(item.tag).replace("_item", ""), {}
    for one in item:
        if (one.text or "").strip():
            words.setdefault(name(one.tag), []).append(one.text.strip())
    if kind == "variable":
        return {"%s: %s" % (" ".join(words.get("var_ref", [kind])), value) for value in words.get("value", [""])}
    if "filepath" in words or "path" in words:
        where = words["filepath"][0] if "filepath" in words else os.path.join(words["path"][0], words.get("filename", [""])[0])
        rest = " ".join(words.get("subexpression") or words.get("text") or [])
        return {where + (": " + rest if rest else "")}
    for one in ("username", "name", "port"):
        if one in words:
            return {"%s %s" % (kind, words[one][0])}
    return {"%s %s" % (kind, " ".join("%s=%s" % (one, "|".join(sorted(words[one]))) for one in sorted(words))[:200])}


def fstab_of(root):
    """What the system's own fstab mounts when it starts: (where, kind, options)."""
    try:
        with open(os.path.join(root, "etc/fstab"), encoding="utf-8", errors="surrogateescape") as file:
            lines = [line.split() for line in file if line.strip() and not line.lstrip().startswith("#")]
    except OSError:
        return
    for words in lines:
        options = words[3].split(",") if len(words) > 3 else []
        if len(words) >= 3 and words[1].startswith("/") and "noauto" not in options:
            yield words[1], words[2], [one for one in options if one in SEEN_IN_THE_LIST]


def stand_in(root):
    """A process that has the system's root, and its mounts with the options of
    its fstab, and does nothing: only its /proc/<number>/mounts is wanted. It
    runs in a list of mounts of its own (unshare), so nobody else sees them."""
    def mount(*words):
        return subprocess.run(["mount", *words], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False).returncode == 0
    if not os.path.ismount(root):
        mount("--bind", root, root)
    # This machine's own options are not the system's; a root without a line has none.
    mount("-o", "remount,bind,rw", root)
    for at, kind, options in fstab_of(root):
        there = os.path.join(root, at.strip("/"))
        if os.path.islink(there) or not os.path.isdir(there):
            continue
        if kind == "tmpfs":
            mount("-t", "tmpfs", "-o", ",".join(options + ["size=4k"]), "tmpfs", there)
        elif os.path.ismount(there):
            mount("-o", ",".join(["remount", "bind"] + options), there)
        # Any other is not mounted here: then it is not in the list, as it was not looked at.
    os.chroot(root)
    os.chdir("/")
    print("ready", flush=True)
    sys.stdin.read()


def look(content, root, out):
    root = os.path.realpath(root)
    if not os.path.isdir(os.path.join(root, "proc")):
        sys.exit("beside-openscap: %s has no directory proc, so the list of its mounts has no place" % root)
    with tempfile.TemporaryDirectory(prefix="beside-openscap-") as work:
        said = os.path.join(work, "said.xml")
        instead = subprocess.Popen(["unshare", "--mount", sys.executable, "-I", os.path.abspath(__file__), "stand-in", root],
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        try:
            if instead.stdout.readline() != b"ready\n":
                sys.exit("beside-openscap: no process stands in for the system")
            # Its list of mounts is there for this one program, and gone with it.
            # It cannot write to the system either: it makes a package database
            # where there is none, and that is there for whoever looks next.
            ended = subprocess.run(
                ["unshare", "--mount", "sh", "-c",
                 'mount --rbind "$2" "$2" && mount -o remount,bind,ro "$2" && '
                 'mount -t tmpfs -o size=64k tmpfs "$2/proc" && : >"$2/proc/mounts" && mount --bind "/proc/$1/mounts" "$2/proc/mounts" || exit 9\n'
                 'shift 2; exec "$@"', "-", str(instead.pid), root,
                 "timeout", str(LONGEST), "oscap", "xccdf", "eval", "--skip-validation", "--profile", "(all)", "--oval-results",
                 "--results", said, os.path.abspath(content)],
                cwd=work, env=dict(os.environ, OSCAP_PROBE_ROOT=root), stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        finally:
            instead.stdin.close()
            instead.wait()
        if not os.path.exists(said):
            sys.exit("beside-openscap: oscap gave nothing: %s" % ended.stderr.decode(errors="replace").strip()[-300:])
        # What each definition of OVAL found fault with.
        faults = {}
        for file in sorted(os.listdir(work)):
            if file != "said.xml" and file.endswith(".xml"):
                faults.update(found_fault(ET.parse(os.path.join(work, file)).getroot()))
        rules, results = {}, ET.parse(said).getroot()
        titles = {rule.get("id"): " ".join("".join(rule.find(XCCDF + "title").itertext()).split())
                  for rule in results.iter(XCCDF + "Rule") if rule.find(XCCDF + "title") is not None}
        for one in results.iter(XCCDF + "rule-result"):
            result = one.find(XCCDF + "result").text
            if result == "notselected":
                continue
            with_what = set()
            for reference in one.iter(XCCDF + "check-content-ref"):
                with_what |= faults.get(reference.get("name"), set())
            rules[one.get("idref").replace(RULE, "")] = {"result": result, "with": sorted(with_what) if result == "fail" else []}
            if result == "fail":
                rules[one.get("idref").replace(RULE, "")]["title"] = titles.get(one.get("idref"), "")
    with open(out, "w", encoding="utf-8") as file:
        json.dump(rules, file, ensure_ascii=False, indent=0, sort_keys=True)
        file.write("\n")
    counts = {}
    for one in rules.values():
        counts[one["result"]] = counts.get(one["result"], 0) + 1
    print("%d rules: %s" % (len(rules), ", ".join("%s %d" % pair for pair in sorted(counts.items()))))


def found_fault(tree):
    """{definition: the things its tests did not like}, out of a file of
    results. A test that wants something to be there has nothing to name when
    it is not."""
    faults = {}
    for system in tree.iter(RESULTS + "system"):
        items = {}
        for data in system.iter(CHARACTERISTICS + "system_data"):
            for item in data:
                items[item.get("id")] = what_is(item)
        tests = {}
        for test in system.iter(RESULTS + "test"):
            tested = list(test.iter(RESULTS + "tested_item"))
            bad = [one for one in tested if one.get("result") == "false"]
            # One that wants nothing to be there finds fault with all it finds.
            if not bad and test.get("result") == "false":
                bad = tested
            tests[test.get("test_id")] = set().union(*(items.get(one.get("item_id"), set()) for one in bad))
        inside = {}
        for definition in system.iter(RESULTS + "definition"):
            inside[definition.get("definition_id")] = (
                [one.get("test_ref") for one in definition.iter(RESULTS + "criterion")],
                [one.get("definition_ref") for one in definition.iter(RESULTS + "extend_definition")])

        def all_of(definition, seen):
            if definition in seen or definition not in inside:
                return set()
            own, others = inside[definition]
            out = set().union(*(tests.get(test, set()) for test in own)) if own else set()
            for other in others:
                out |= all_of(other, seen | {definition})
            return out

        for definition in inside:
            faults[definition] = all_of(definition, frozenset())
    return faults


def load(*parts):
    with open(os.path.join(*parts), encoding="utf-8") as file:
        return json.load(file)


def new_in(before, after):
    """[(rule, what it says that it did not say before, the things it found
    fault with that it did not name before)]"""
    found = []
    for rule in sorted(after):
        now, then = after[rule], before.get(rule, {"result": "", "with": []})
        if now["result"] != "fail":
            continue
        more = [one for one in now["with"] if one not in set(then["with"])]
        if then["result"] != "fail":
            found.append((rule, "fails now, and said `%s` before" % (then["result"] or "nothing"), more))
        elif more:
            found.append((rule, "finds fault with %s as well" % more[0], more))
    return found


def join(results, system):
    keep = os.path.join(results, system, "openscap")
    contents = sorted(one[len("before."):-len(".json")] for one in os.listdir(keep) if one.startswith("before.") and one.endswith(".json"))
    if not contents:
        sys.exit("beside-openscap: %s was not looked at before the mistakes" % system)
    before = {content: load(keep, "before.%s.json" % content) for content in contents}
    out = []
    for asked in load(results, system, "mistakes.json"):
        by, said = [], {}
        for content in contents:
            file = "%d.%s.json" % (asked["n"], content)
            if not os.path.exists(os.path.join(keep, file)):
                sys.exit("beside-openscap: %s: nobody looked at mistake %d with %s" % (system, asked["n"], content))
            after = load(keep, file)
            for rule, says, things in new_in(before[content], after):
                by.append("%s: %s %s" % (content, rule, says))
                # The same rule out of two contents says it once.
                said.setdefault((after[rule].get("title") or rule, ", ".join(things[:3])), rule)
        out.append({"n": asked["n"], "rule": asked["rule"], "seen": bool(by), "by": by,
                    "said": [{"title": title, "with": things} for title, things in sorted(said)]})
    with open(os.path.join(results, system, "openscap.json"), "w", encoding="utf-8") as file:
        json.dump(out, file, ensure_ascii=False, indent=1)
        file.write("\n")
    for said, those in (("", [one for one in out if one["rule"]]), (" about no rule of ours", [one for one in out if not one["rule"]])):
        if those:
            print("%s: OpenSCAP noticed %d of %d%s" % (system, sum(one["seen"] for one in those), len(those), said))
    for one in out:
        print("  %d: %s" % (one["n"], "; ".join(one["by"][:3]) + (" and %d more" % (len(one["by"]) - 3) if len(one["by"]) > 3 else "") if one["by"] else "not noticed"))


if __name__ == "__main__":
    words = sys.argv[1:]
    if len(words) == 3 and words[0] == "free":
        free(*words[1:])
    elif len(words) == 4 and words[0] == "look":
        look(*words[1:])
    elif len(words) == 2 and words[0] == "stand-in":
        stand_in(words[1])
    elif len(words) == 3 and words[0] == "compare":
        for rule, says, _ in new_in(load(words[1]), load(words[2])):
            print("%s %s" % (rule, says))
    elif len(words) == 3 and words[0] == "join":
        join(*words[1:])
    else:
        sys.exit(__doc__)
