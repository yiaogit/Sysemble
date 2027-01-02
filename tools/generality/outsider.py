#!/usr/bin/env python3
"""The mistakes that somebody who has not seen the rules' code puts on the
disks (docs/plan/generality-test.md, section 3, step 6).

    outsider.py draw [--each <n>] [--free <n>] <results> <tree> <system>...
    outsider.py join <results> <system>

`draw` says what each of the 61 is about: rules that speak on that system
without a declaration, by lot, and of a rule that is a table one row. It
writes <results>/<system>/mistakes.json, a list of {"n", "asks_for", "rule",
"row"}. The outsider gets the sentences and the names, nothing else. With
`--each` every system has so many instead of its share of the 61 (a round,
section 8.2 of the plan).

`--free` adds so many that are about no rule of ours: whoever makes them takes
what has happened to others on such a system, before he has read one of our
sentences. The first kind says whether a rule notices what it is there for;
only these say what the list of the rules has not in it. They have "rule":
null, and are counted by themselves.

He puts <n>.sh and <n>.json into <results>/<system>/mistakes/: a script that
makes the mistake in the system at $ROOT, and {"what": what he did, "after":
where it happened to somebody, "where": words of which a finding about it has
to name one}. outsider.sh makes each mistake on a copy of its own and looks at
it: <n>.look.json and <n>.look.jsonl.

`join` compares each with the look at the disk as it was (first.json and
findings.jsonl) and writes outsider.json for summary.py. A mistake was seen
when a finding of the rule it is about that was not there before names it, or
when that rule had an answer before and says now that it has none. A rule
without an answer before and after has not seen it. Where only another rule
names it, that says something else about the same file (a private key that also
belongs to no package): it was passed over, and `how` says who spoke of it.
"""
import hashlib
import json
import os
import re
import sys

MISTAKES = 61


def lot(*parts):
    return hashlib.sha256("\0".join(map(str, parts)).encode()).hexdigest()


def load(*parts):
    with open(os.path.join(*parts), encoding="utf-8", errors="surrogateescape") as file:
        return json.load(file)


def write(value, *parts):
    with open(os.path.join(*parts), "w", encoding="utf-8") as file:
        json.dump(value, file, ensure_ascii=False, indent=1)
        file.write("\n")


def report(results, system, name):
    said = load(results, system, name)["data"]["result"]["report"]
    if not said:
        sys.exit("outsider: %s of %s has no report" % (name, system))
    return said


FREE = ("whatever you would look for first on a system like this one, because it has happened to others: "
        "something wrong in what is stored on the disk, that makes the system easier to attack or to break")


def draw(results, tree, systems, each=None, free=0):
    rules = {rule["id"]: rule for rule in load(results, "rules.json")["data"]["rules"]}
    # Whoever comes first by lot has what does not divide.
    order = sorted(systems, key=lambda system: lot(tree, system))
    many = {system: each or MISTAKES // len(systems) + (at < MISTAKES % len(systems)) for at, system in enumerate(order)}
    number = 0
    for system in systems:
        speaks = [rule["id"] for rule in report(results, system, "first.json")["rules"] if rule["outcome"] != "not_applicable"]
        if not speaks:
            sys.exit("outsider: no rule speaks on %s" % system)
        speaks.sort(key=lambda rule: lot(tree, system, rule))
        asked = []
        for at in range(many[system]):
            rule = rules[speaks[at % len(speaks)]]
            # Of a table one row, and another one each time round.
            rows = sorted(rule.get("rows") or [], key=lambda row: lot(tree, system, rule["id"], row["id"]))
            row = rows[at // len(speaks) % len(rows)] if rows else None
            number += 1
            asked.append({"n": number, "rule": rule["id"], "row": row and row["id"],
                          "asks_for": rule["title"] + (": " + row["title"] if row else "")})
        about = len({one["rule"] for one in asked})
        for _ in range(free):
            number += 1
            asked.append({"n": number, "rule": None, "row": None, "asks_for": FREE})
        write(asked, results, system, "mistakes.json")
        print("%s: %d mistakes, about %d rules%s" % (system, len(asked) - free, about, ", and %d about none" % free if free else ""))


def lines(*parts):
    with open(os.path.join(*parts), encoding="utf-8", errors="surrogateescape") as file:
        found = [json.loads(line) for line in file if line.strip()]
    if any("not_listed" in one for one in found):
        sys.exit("outsider: the list has not every finding")
    return found


def join(results, system):
    def key(one):
        # An old finding whose sentence counts one more is no new one.
        return one["rule"], one.get("row"), one["what"], re.sub("[0-9]+", "#", one["why"])

    before = {key(one) for one in lines(results, system, "findings.jsonl")}
    silent = {rule["id"] for rule in report(results, system, "first.json")["rules"] if rule["outcome"] == "not_answered"}
    out = []
    for asked in load(results, system, "mistakes.json"):
        his = load(results, system, "mistakes", "%d.json" % asked["n"])
        words = his["where"]
        if not words or any(len(word) < 3 for word in words):
            sys.exit("outsider: %s: %d.json does not say what a finding has to name" % (system, asked["n"]))
        look = "%d.look.json" % asked["n"]
        if not os.path.exists(os.path.join(results, system, "mistakes", look)):
            sys.exit("outsider: %s: mistake %d was not made, or nobody looked at it" % (system, asked["n"]))
        new = [one for one in lines(results, system, "mistakes", look + "l") if key(one) not in before]
        after = {rule["id"]: rule["outcome"] for rule in report(results, system, os.path.join("mistakes", look))["rules"]}
        by = sorted({one["rule"] for one in new if any(word in one["what"] or word in one["why"] for word in words)})
        if asked["rule"] is None:
            out.append({"n": asked["n"], "rule": None, "row": None, "what": his["what"], "after": his["after"],
                        "seen": bool(by), "how": "named by " + ", ".join(by) if by else "passed over"})
            continue
        its = asked["rule"] in by
        no_answer = after[asked["rule"]] == "not_answered"
        lost = no_answer and asked["rule"] not in silent
        how = ("its rule names it" if its else "its rule says now that it has no answer" if lost
               else "its rule had no answer before either" if no_answer else "passed over")
        others = [rule for rule in by if rule != asked["rule"]]
        if others and not its:
            how += "; only named by " + ", ".join(others)
        out.append({"n": asked["n"], "rule": asked["rule"], "row": asked["row"], "what": his["what"], "after": his["after"],
                    "seen": its or lost, "how": how})
    write(out, results, system, "outsider.json")
    for said, those in (("", [one for one in out if one["rule"]]), (" about no rule", [one for one in out if not one["rule"]])):
        if those:
            print("%s: %d of %d%s were seen" % (system, sum(one["seen"] for one in those), len(those), said))
    for one in out:
        if not one["seen"]:
            print("  not seen: %d, %s: %s (%s)" % (one["n"], one["rule"] or "about no rule", one["what"], one["how"]))


if __name__ == "__main__":
    words, numbers = sys.argv[1:], {"each": None, "free": 0}
    while len(words) > 2 and words[1] in ("--each", "--free"):
        if not words[2].isdigit():
            sys.exit("outsider: %s wants a number" % words[1])
        numbers[words[1][2:]] = int(words[2])
        del words[1:3]
    if len(words) >= 4 and words[0] == "draw":
        draw(words[1], words[2], words[3:], **numbers)
    elif len(words) == 3 and words[0] == "join":
        join(words[1], words[2])
    else:
        sys.exit(__doc__)
