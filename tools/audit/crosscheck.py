#!/usr/bin/env python3
"""Our requirements beside the published rules they come from, on one disk.

    python3 -I tools/audit/crosscheck.py <report.json> [<results.xml>] [options]

<report.json> is the report of a look at a disk (`audit.json` of a sealed
verdict, or what the example `look` of crates/sysemble-audit prints).
<results.xml> is what `oscap xccdf eval --results` or `--results-arf` wrote
about the same disk; without it the report's own `openscap` part is used.

A row of ours names the published rules it comes from. Where those gave an
answer for this disk, the two answers are held against each other: a row
holds when all of them pass. Rows for which the two have nothing to compare
are counted apart; they are not agreement.

Options:
  --requirements <file>  our rows, as `cargo run -q -p sysemble-audit
                         --example look -- --requirements` prints them;
                         without it that command is run
  --known <file>         differences somebody has looked at: a JSON object
                         from a row (`rule/id`) to one sentence, or to
                         {"ours": "pass", "because": one sentence}, which is
                         about that answer of ours and no other
  --json                 for programs

Ends with 0 when every difference is a known one, 1 when one is not.
"""
import argparse
import json
import os
import subprocess
import sys
import xml.etree.ElementTree as ElementTree

PREFIX = "xccdf_org.ssgproject.content_rule_"
WORDS = {"pass": "pass", "fixed": "pass", "fail": "fail", "notapplicable": "not_applicable"}


def rows_of(path):
    if path:
        with open(path, encoding="utf-8") as file:
            return json.load(file)
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    done = subprocess.run(
        ["cargo", "run", "-q", "-p", "sysemble-audit", "--example", "look", "--", "--requirements"],
        cwd=root, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit("the list of our rows: %s" % done.stderr.strip()[-600:])
    return json.loads(done.stdout)


def theirs(report, results):
    """Outcome by published rule."""
    if results is None:
        scap = report.get("openscap")
        if not scap:
            sys.exit("the report has no part of OpenSCAP and no results file was given")
        return {rule["id"]: rule["outcome"] for rule in scap["rules"]}
    found = {}
    for _, element in ElementTree.iterparse(results):
        if element.tag.rpartition("}")[2] != "rule-result":
            continue
        name = element.get("idref", "")
        answer = next((c.text for c in element if c.tag.rpartition("}")[2] == "result"), "")
        # A rule that no profile chose was not asked.
        if name.startswith(PREFIX) and answer != "notselected":
            found[name[len(PREFIX):]] = WORDS.get(answer, "not_answered")
    return found


def ours(report):
    """Outcome by row, and by rule for a rule that is not a table."""
    found, short = {}, []
    for rule in report["rules"]:
        name = rule["id"]
        found[name] = rule["outcome"]
        for row in rule.get("held", []):
            found["%s/%s" % (name, row)] = "pass"
        for row in rule.get("unanswered", []):
            found["%s/%s" % (name, row)] = "not_answered"
        for finding in rule["findings"]:
            if finding.get("row"):
                found["%s/%s" % (name, finding["row"])] = "fail"
        if rule["count"] > len(rule["findings"]):
            short.append(name)
    return found, short


def compared(rows, mine, published):
    answer = {"both_hold": [], "both_fail": [], "differ": [], "apart": []}
    for row in rows:
        if not row.get("upstream"):
            continue
        name = "%s/%s" % (row["rule"], row["id"]) if row.get("id") else row["rule"]
        # A row that the report does not name did not apply to this system.
        our = mine.get(name, "not_applicable")
        said = {rule: published[rule] for rule in row["upstream"] if rule in published}
        decided = {rule: word for rule, word in said.items() if word in ("pass", "fail")}
        entry = {"row": name, "ours": our, "theirs": said}
        if our not in ("pass", "fail") or not decided:
            answer["apart"].append(entry)
        elif our == ("fail" if "fail" in decided.values() else "pass"):
            answer["both_fail" if our == "fail" else "both_hold"].append(entry)
        else:
            answer["differ"].append(entry)
    return answer


def why(known, our):
    """What somebody said of this difference, when it is the same one."""
    if isinstance(known, dict):
        return known.get("because") if known.get("ours") == our else None
    return known


def main():
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("report")
    parser.add_argument("results", nargs="?")
    parser.add_argument("--requirements")
    parser.add_argument("--known")
    parser.add_argument("--json", action="store_true")
    given = parser.parse_args()
    with open(given.report, encoding="utf-8") as file:
        report = json.load(file)
    # What the example prints is the report itself; an answer of the command
    # line has it deeper.
    for key in ("data", "result", "report"):
        report = report.get(key, report)
    known = {}
    if given.known:
        with open(given.known, encoding="utf-8") as file:
            known = json.load(file)
    mine, short = ours(report)
    answer = compared(rows_of(given.requirements), mine, theirs(report, given.results))
    for entry in answer["differ"]:
        entry["known"] = why(known.get(entry["row"]), entry["ours"])
    unknown = [entry for entry in answer["differ"] if not entry["known"]]
    answer["not_written_out"] = short
    if given.json:
        print(json.dumps(answer, indent=2, ensure_ascii=False))
        return 1 if unknown else 0
    held, failed, differ = (len(answer[key]) for key in ("both_hold", "both_fail", "differ"))
    compared_rows = held + failed + differ
    print("%d rows compared: %d agree (%d hold, %d do not), %d differ; for %d there was nothing to compare" % (
        compared_rows, held + failed, held, failed, differ, len(answer["apart"])))
    for entry in answer["differ"]:
        print("  %s: ours %s, theirs %s%s" % (
            entry["row"], entry["ours"], ", ".join("%s %s" % pair for pair in sorted(entry["theirs"].items())),
            "\n    known: " + entry["known"] if entry["known"] else ""))
    if short:
        print("The report does not write out all findings of: %s" % ", ".join(short))
    return 1 if unknown else 0


if __name__ == "__main__":
    sys.exit(main())
