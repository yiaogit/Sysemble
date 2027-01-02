#!/usr/bin/env python3
"""The table of what breadth.sh found.

    python3 -I tools/generality/breadth.py <results> [<system>]

What was missed comes first, and is put together by what was missed and not by
the system it was missed on: the same rule with the same words but for names
and numbers is one line, with every system it was seen on. Why it was missed a
program cannot say; that is for whoever writes the record. With a system only
its own line of the table is printed.
"""
import json
import os
import re
import sys


def load(*parts):
    try:
        with open(os.path.join(*parts), encoding="utf-8") as file:
            return json.load(file)
    except (OSError, ValueError):
        return None


def both(rule, what):
    """Those planted together and those alone in a copy."""
    return rule.get(what, 0) + rule.get(what + "_alone", 0)


def system_of(results, name):
    keep = os.path.join(results, name)
    line = {"system": name, "version": (load(keep, "disk.json") or {}).get("version", "")}
    answer = load(keep, "declared.json")
    if answer is None:
        line["unread"] = "not fetched" if os.path.exists(os.path.join(keep, "fetch.txt")) else "not looked at yet"
        return line
    result = (answer.get("data") or {}).get("result") or {}
    report = result.get("report")
    if not report:
        line["unread"] = "not read: " + (result.get("detail") or (answer.get("error") or {}).get("message") or "no answer")
        return line
    applicable = [r for r in report["rules"] if r["outcome"] != "not_applicable"]
    line["rules"] = report["rules"]
    line["see"] = [r for r in applicable if r["exam"] == "noticed" and r["outcome"] != "not_answered"]
    line["applicable"] = applicable
    line["planted"], line["noticed"] = (sum(both(r, what) for r in report["rules"]) for what in ("planted", "noticed"))
    line["files"] = report["disk"]["files"]
    line["seconds"] = sum(report["took_ms"].values()) / 1000
    line["findings"] = sum(r["count"] for r in report["rules"])
    return line


def missed(rule):
    return both(rule, "noticed") < both(rule, "planted") or rule["exam"] in ("missed", "not_examined")


def words(note):
    """A note without what is different on each system."""
    note = re.sub(r"`[^`]*`", "`…`", note or "nothing is said")
    return re.sub(r"\d+", "N", note)


def grouped(lines, wanted):
    groups = {}
    for line in lines:
        for rule in line.get("rules", []):
            if wanted(line, rule):
                groups.setdefault((rule["id"], words(rule.get("note"))), []).append((line, rule))
    return sorted(groups.items(), key=lambda one: (-len(one[1]), one[0]))


def table_row(line):
    if "unread" in line:
        return "| %s | %s | | | | |" % (line["system"], line["unread"].replace("|", "\\|")[:400])
    return "| %s | %d of %d | %d of %d | %d | %d | %.1f s |" % (
        line["system"], len(line["see"]), len(line["applicable"]), line["planted"] - line["noticed"],
        line["planted"], line["findings"], line["files"], line["seconds"])


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    results = sys.argv[1]
    if len(sys.argv) == 3:
        print(table_row(system_of(results, sys.argv[2])))
        return
    with open(os.path.join(results, "index.txt"), encoding="utf-8") as file:
        # A whole disk has a name alone.
        names = [one.strip() if " " not in one.strip() else "lot-" + "-".join(one.split()) for one in file if one.strip()]
    lines = [system_of(results, name) for name in names]
    read = [line for line in lines if "unread" not in line]
    print("What was missed, by what it is:\n")
    groups = grouped(read, lambda line, rule: missed(rule))
    for (rule, _), places in groups:
        line, first = places[0]
        print("- **%s**, on %d: %s" % (rule, len(places), ", ".join(one["system"] for one, _ in places)))
        print("  - %s: %d of %d not noticed (%s): %s" % (
            line["system"], both(first, "planted") - both(first, "noticed"), both(first, "planted"), first["exam"], first.get("note") or "nothing is said"))
    print("" if groups else "- nothing\n")
    print("What was tried and has no answer, by what it says:\n")
    groups = grouped(read, lambda line, rule: rule["outcome"] == "not_answered" and not missed(rule))
    for (rule, _), places in groups:
        print("- %s, on %d: %s" % (rule, len(places), ", ".join(one["system"] for one, _ in places)))
        print("  - %s: %s" % (places[0][0]["system"], places[0][1].get("note") or "nothing is said"))
    print("" if groups else "- nothing\n")
    print("| System | Rules that see, of those that apply | Planted defects missed | Findings | Files | Time |")
    print("| --- | --- | --- | --- | --- | --- |")
    for line in lines:
        print(table_row(line))
    print("\n%d systems: %d read, %d with something missed, %d not read or not there yet." % (
        len(lines), len(read), sum(any(missed(r) for r in line["rules"]) for line in read), len(lines) - len(read)))


if __name__ == "__main__":
    main()
