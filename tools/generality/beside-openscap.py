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

`join` reads <results>/<system>/mistakes.json, openscap/before.<content>.json
and openscap/<n>.<content>.json, and writes openscap.json beside outsider.json:
a list of {"n", "rule", "seen", "by"}. A mistake was seen when any rule of any
content says something new; that a rule speaks of something else that the same
mistake changed is not looked into, which is in their favour.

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
    """An item that a test looked at, in words that are the same next time."""
    words = {name(one.tag): (one.text or "").strip() for one in item if (one.text or "").strip()}
    if "filepath" in words or "path" in words:
        where = words.get("filepath") or os.path.join(words["path"], words.get("filename", ""))
        rest = words.get("subexpression") or words.get("text") or ""
        return where + (": " + rest if rest else "")
    for one in ("username", "name", "port"):
        if one in words:
            return "%s %s" % (name(item.tag).replace("_item", ""), words[one])
    return "%s %s" % (name(item.tag).replace("_item", ""), " ".join("%s=%s" % pair for pair in sorted(words.items()))[:200])


def look(content, root, out):
    with tempfile.TemporaryDirectory(prefix="beside-openscap-") as work:
        said = os.path.join(work, "said.xml")
        ended = subprocess.run(
            ["timeout", str(LONGEST), "oscap", "xccdf", "eval", "--skip-validation", "--profile", "(all)", "--oval-results",
             "--results", said, os.path.abspath(content)],
            cwd=work, env=dict(os.environ, OSCAP_PROBE_ROOT=os.path.abspath(root)), stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        if not os.path.exists(said):
            sys.exit("beside-openscap: oscap gave nothing: %s" % ended.stderr.decode(errors="replace").strip()[-300:])
        # What each definition of OVAL found fault with.
        faults = {}
        for file in sorted(os.listdir(work)):
            if file != "said.xml" and file.endswith(".xml"):
                faults.update(found_fault(ET.parse(os.path.join(work, file)).getroot()))
        rules = {}
        for one in ET.parse(said).iter(XCCDF + "rule-result"):
            result = one.find(XCCDF + "result").text
            if result == "notselected":
                continue
            with_what = set()
            for reference in one.iter(XCCDF + "check-content-ref"):
                with_what |= faults.get(reference.get("name"), set())
            rules[one.get("idref").replace(RULE, "")] = {"result": result, "with": sorted(with_what) if result == "fail" else []}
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
            tests[test.get("test_id")] = {items[one.get("item_id")] for one in bad if one.get("item_id") in items}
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
    """[(rule, what it says that it did not say before)]"""
    found = []
    for rule in sorted(after):
        now, then = after[rule], before.get(rule, {"result": "", "with": []})
        if now["result"] != "fail":
            continue
        more = [one for one in now["with"] if one not in set(then["with"])]
        if then["result"] != "fail":
            found.append((rule, "fails now, and said `%s` before" % (then["result"] or "nothing")))
        elif more:
            found.append((rule, "finds fault with %s as well" % more[0]))
    return found


def join(results, system):
    keep = os.path.join(results, system, "openscap")
    contents = sorted(one[len("before."):-len(".json")] for one in os.listdir(keep) if one.startswith("before.") and one.endswith(".json"))
    if not contents:
        sys.exit("beside-openscap: %s was not looked at before the mistakes" % system)
    before = {content: load(keep, "before.%s.json" % content) for content in contents}
    out = []
    for asked in load(results, system, "mistakes.json"):
        by = []
        for content in contents:
            file = "%d.%s.json" % (asked["n"], content)
            if not os.path.exists(os.path.join(keep, file)):
                sys.exit("beside-openscap: %s: nobody looked at mistake %d with %s" % (system, asked["n"], content))
            by += ["%s: %s %s" % (content, rule, says) for rule, says in new_in(before[content], load(keep, file))]
        out.append({"n": asked["n"], "rule": asked["rule"], "seen": bool(by), "by": by})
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
    elif len(words) == 3 and words[0] == "compare":
        for rule, says in new_in(load(words[1]), load(words[2])):
            print("%s %s" % (rule, says))
    elif len(words) == 3 and words[0] == "join":
        join(*words[1:])
    else:
        sys.exit(__doc__)
