#!/usr/bin/env python3
"""The mistakes that somebody who has not seen the rules' code puts on the
disks (docs/plan/generality-test.md, section 3, step 6, and section 8.2).

    outsider.py draw [--each <n>] [--free <n>] [--turn <n>] <results> <tree> <system>...
    outsider.py join <results> <system>
    outsider.py ask <results> <system>
    outsider.py four <results> <system>...

`draw` says what each mistake is about: rules that have an answer on that
system without a declaration, and of a rule that is a table one row. One that
has none is not drawn: it is already counted as one that does not see. All
rules stand in one row, by lot, the same for every system, and each system goes
on where the one before it stopped, so none is left out as long as it has an
answer where its turn comes. It writes <results>/<system>/mistakes.json, a list
of {"n", "asks_for", "rule", "row"}. The outsider gets the sentences and the
names, nothing else. There are 61 for all systems together; with `--each` every
system has so many (a round). The systems of one round are on two computers:
`--turn` says how many of them come before the first one named here.

`--free` adds so many that are about no rule of ours: which ones is not left to
whoever makes them, they come by lot out of public records (from-records.py).
The first kind says whether a rule notices what it is there for; only these say
what the list of the rules has not in it. They have "rule": null, and are
counted by themselves.

He puts <n>.sh and <n>.json into <results>/<system>/mistakes/: a script that
makes the mistake in the system at $ROOT, and {"what": what he did, "after":
where it happened to somebody, "where": words of which a finding about it has
to name one}. outsider.sh makes each mistake on a copy of its own and looks at
it: <n>.look.json and <n>.look.jsonl.

`join` compares each with the look at the disk as it was (first.json and
findings.jsonl) and writes outsider.json for summary.py. A mistake was seen
when a finding of the rule it is about that was not there before names it, or
when that rule had an answer before and says now that it has none. Where only
another rule names it, that says something else about the same file (a private
key that also belongs to no package): it was passed over, and `how` says who
spoke of it. Of those about no rule it can only say that something named them;
whether it says what is wrong there, somebody has to read.

`ask` prepares that. Before it, somebody who wrote no rule has to say of each
mistake whether it is one in this system: judged.json, a list of {"n",
"mistake": true or false, "why"}. Then it writes to-read.json: of each that is
about no rule, what was done and every sentence that our rules or those of
OpenSCAP (beside-openscap.py join) say anew, in an order by lot, without who
said it; that stands only in read-key.json. He answers in read.json, a list of
{"n", "about": [names of the sentences that say what is wrong there], "why"}.
`four` then counts: noticed by both, only by ours, only by OpenSCAP, by none.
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


FREE = ("the next one of the public records that can be seen in what is stored on a disk, on a system like this one; "
        "say of each that you passed by why")


def draw(results, tree, systems, each=None, free=0, turn=0):
    rules = {rule["id"]: rule for rule in load(results, "rules.json")["data"]["rules"]}
    in_turn = sorted(rules, key=lambda rule: lot(tree, rule))
    # Whoever comes first by lot has what does not divide.
    order = sorted(systems, key=lambda system: lot(tree, system))
    many = {system: each or MISTAKES // len(systems) + (at < MISTAKES % len(systems)) for at, system in enumerate(order)}
    number = at = 0
    for place, system in enumerate(systems):
        answers = {rule["id"] for rule in report(results, system, "first.json")["rules"] if rule["outcome"] in ("pass", "fail")}
        if not answers & set(rules):
            sys.exit("outsider: no rule has an answer on %s" % system)
        if each:
            # The other computer cannot know how many were passed by here.
            at = (turn + place) * each
        asked = []
        while len(asked) < many[system]:
            rule, around = rules[in_turn[at % len(in_turn)]], at // len(in_turn)
            at += 1
            if rule["id"] not in answers:
                continue
            # Of a table one row, and another one each time round.
            rows = sorted(rule.get("rows") or [], key=lambda row: lot(tree, rule["id"], row["id"]))
            row = rows[around % len(rows)] if rows else None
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
                        "seen": bool(by), "how": "named by " + ", ".join(by) if by else "passed over",
                        "new": [{"rule": one["rule"], "what": one["what"], "why": one["why"]} for one in new]})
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
            print("%s: %d of %d%s were %s" % (system, sum(one["seen"] for one in those), len(those), said, "named" if said else "seen"))
    for one in out:
        if not one["seen"]:
            print("  not seen: %d, %s: %s (%s)" % (one["n"], one["rule"] or "about no rule", one["what"], one["how"]))


def about_none(results, system):
    """The mistakes about no rule, as `join` left them, and what was said of
    each before anybody looked: is it a mistake here?"""
    judged = {one["n"]: one["mistake"] for one in load(results, system, "judged.json")}
    those = [one for one in load(results, system, "outsider.json") if one["rule"] is None]
    missing = [str(one["n"]) for one in those if judged.get(one["n"]) not in (True, False)]
    if missing:
        sys.exit("outsider: %s: judged.json does not say whether %s is a mistake" % (system, ", ".join(missing)))
    return those, judged


def ask(results, system):
    those, judged = about_none(results, system)
    titles = {rule["id"]: rule["title"] for rule in load(results, "rules.json")["data"]["rules"]}
    theirs = {one["n"]: one.get("said") or [] for one in load(results, system, "openscap.json")}
    out, key = [], {}
    for one in those:
        if not judged[one["n"]]:
            continue
        said = {}
        for who, sentences in (("ours", ["%s (%s: %s)" % (titles[new["rule"]].rstrip("."), new["what"], new["why"]) for new in one["new"]]),
                               ("openscap", ["%s (%s)" % (new["title"].rstrip("."), new["with"]) if new["with"] else new["title"] for new in theirs[one["n"]]])):
            for sentence in sentences:
                said.setdefault(sentence, set()).add(who)
        row = sorted(said, key=lambda sentence: lot(system, one["n"], sentence))
        out.append({"n": one["n"], "what": one["what"], "after": one["after"], "sentences": {str(at + 1): sentence for at, sentence in enumerate(row)}})
        key[str(one["n"])] = {str(at + 1): sorted(said[sentence]) for at, sentence in enumerate(row)}
    write(out, results, system, "to-read.json")
    write(key, results, system, "read-key.json")
    print("%s: %d mistakes to read, %d sentences; not a mistake: %s" % (
        system, len(out), sum(len(one["sentences"]) for one in out),
        ", ".join(str(one["n"]) for one in those if not judged[one["n"]]) or "none"))


def four(results, systems):
    cells = {"both": [], "only ours": [], "only OpenSCAP": [], "none": []}
    for system in systems:
        key, read = load(results, system, "read-key.json"), {str(one["n"]): one["about"] for one in load(results, system, "read.json")}
        out = []
        for one in load(results, system, "to-read.json"):
            number = str(one["n"])
            if number not in read:
                sys.exit("outsider: %s: nobody has read %s" % (system, number))
            unknown = [name for name in map(str, read[number]) if name not in key[number]]
            if unknown:
                sys.exit("outsider: %s: %s has no sentence %s" % (system, number, ", ".join(unknown)))
            who = {who for name in map(str, read[number]) for who in key[number][name]}
            cell = "both" if len(who) == 2 else "only ours" if "ours" in who else "only OpenSCAP" if who else "none"
            cells[cell].append((system, one["n"], one["what"]))
            out.append({"n": one["n"], "what": one["what"], "after": one["after"], "noticed": cell})
        write(out, results, system, "free.json")
    print("of %d about no rule: %s" % (sum(map(len, cells.values())), ", ".join("%s %d" % (cell, len(those)) for cell, those in cells.items())))
    for cell in ("none", "only OpenSCAP"):
        for system, number, what in cells[cell]:
            print("  noticed by %s: %s %d: %s" % ("nobody" if cell == "none" else "OpenSCAP alone", system, number, what))


if __name__ == "__main__":
    words, numbers = sys.argv[1:], {"each": None, "free": 0, "turn": 0}
    while len(words) > 2 and words[1] in ("--each", "--free", "--turn"):
        if not words[2].isdigit():
            sys.exit("outsider: %s wants a number" % words[1])
        numbers[words[1][2:]] = int(words[2])
        del words[1:3]
    if len(words) >= 4 and words[0] == "draw":
        draw(words[1], words[2], words[3:], **numbers)
    elif len(words) == 3 and words[0] in ("join", "ask"):
        (join if words[0] == "join" else ask)(words[1], words[2])
    elif len(words) >= 3 and words[0] == "four":
        four(words[1], words[2:])
    else:
        sys.exit(__doc__)
