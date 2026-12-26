#!/usr/bin/env python3
"""Which findings are judged, and what came out of it (docs/plan/
generality-test.md, part 4). Nothing here is left to anybody's choice: the
same findings give the same sample.

    judging.py draw <results>/<system> [<rules.json>]
    judging.py join <results>/<system>
    judging.py read <results>/<system>
    judging.py absent <results>/<system>

`draw` reads findings.jsonl, every finding of the first look, and
others/tree.txt, all files of the disk with their rights (or files.txt, some of
their paths). It writes to-judge.json, for those who judge: 76 findings drawn
by lot (all, when there are fewer), five more of each rule that was not drawn,
and eight made up, of files that have nothing wrong. A made up one looks like a
real one: it lies in the same directory as something its rule did find, and is
of the same kind. Which is which stands only in key.json, and the judges do not
get that. With rules.json, what `sysemble audit --rules --json` prints, each
has the sentence of its rule beside it.

`join` reads judge-1.json and judge-2.json, lists of {"n", "judged", "why"},
made by two who did not talk to each other, with judged one of `true`,
`wrong`, `not_meant`, `on_purpose`. Where they differ it asks for judge-3.json,
which decides. It writes judged.json for summary.py and says how often the two
differed and how many of the made up ones each of them saw through.

`read` is about to-read.json, what the start made or changed (compare.py). Of
that no program can say whether the report should have known it, so the same two
read it: read-1.json and read-2.json, with judged one of `fine` (what the
report says of the disk is right all the same) and `wrong`. When one of them
says `wrong` it is. It writes read.json for summary.py.

`absent` is about to-absent.json, which `draw` writes from declared.json: the
rules that said there is nothing they are about. In absent-1.json and
absent-2.json judged is `true`, or `wrong` when there is such a thing on the
disk; why then names it. Here, too, one is enough. It writes absent.json.
"""
import collections
import hashlib
import json
import os
import sys

COUNTED, BESIDES, MADE_UP = 76, 5, 8
ANSWERS = ("true", "wrong", "not_meant", "on_purpose")


def lot(name, *parts):
    """Where something stands in a row that nobody has chosen."""
    return hashlib.sha256("\0".join([name, *map(str, parts)]).encode("utf-8", "surrogateescape")).hexdigest()


def lines(path):
    with open(path, encoding="utf-8", errors="surrogateescape") as file:
        return [line.rstrip("\n") for line in file if line.strip()]


def write(path, value):
    with open(path, "w", encoding="utf-8") as file:
        json.dump(value, file, ensure_ascii=False, indent=1)
        file.write("\n")


def findings(keep):
    found = [json.loads(line) for line in lines(os.path.join(keep, "findings.jsonl"))]
    cut = [one["rule"] for one in found if "not_listed" in one]
    if cut:
        sys.exit("judging: the list has not every finding of %s; no sample can be drawn from it" % ", ".join(cut))
    return found


def tree(keep):
    """What stands at each path: `f`, whether it can be run, and its last
    letters behind a dot. Nothing but the path where there is no list of all."""
    listed = os.path.join(keep, "others", "tree.txt")
    if os.path.exists(listed):
        found = {}
        for line in lines(listed):
            rights, _, _, _, path = line.split(" ", 4)
            if rights[0] == "-":
                found[path] = ("x" in rights[1:], os.path.splitext(path)[1])
        return found
    listed = os.path.join(keep, "files.txt")
    return dict.fromkeys(lines(listed), None) if os.path.exists(listed) else {}


def made_up(name, found, files):
    """Files that were not found, each said to be what its rule found in the
    same directory or, when there is none left, elsewhere."""
    by_rule = collections.defaultdict(list)
    for one in found:
        if one["what"].startswith("/"):
            by_rule[one["rule"]].append(one)
    rules = sorted(by_rule, key=lambda rule: lot(name, "rule", rule))
    taken = {one["what"].rstrip("/") for one in found}

    def is_found(path):
        while path:
            if path in taken:
                return True
            path = path.rpartition("/")[0]
        return False

    free = [path for path in sorted(files, key=lambda path: lot(name, "file", path)) if not is_found(path)]
    beside = collections.defaultdict(list)
    for path in free:
        beside[os.path.dirname(path)].append(path)
    out, used = [], set()

    def like(one):
        """The first by lot of those that lie beside this one and are of its kind."""
        its = one["what"].rstrip("/")
        near = [path for path in beside[os.path.dirname(its)] if path not in used]
        return next((path for path in near if files[path] == files.get(its)), None)

    def add(rule, path, why):
        used.add(path)
        out.append({"rule": rule, "what": path, "why": why})

    # One of each rule in turn, as long as any has something beside a real one.
    left = list(rules)
    while left and len(out) < MADE_UP:
        rule = left.pop(0)
        real = sorted(by_rule[rule], key=lambda one: lot(name, "beside", len(out), one["what"], one["why"]))
        pair = next(((one, path) for one in real for path in [like(one)] if path), None)
        if pair:
            add(rule, pair[1], pair[0]["why"])
            left.append(rule)
    # The rest lies elsewhere, of rules that find files and not directories.
    of_files = [rule for rule in rules if any(one["what"] in files for one in by_rule[rule])] or rules
    for path in free:
        if len(out) == MADE_UP or not of_files:
            break
        if path not in used:
            rule = of_files[len(out) % len(of_files)]
            add(rule, path, collections.Counter(one["why"] for one in by_rule[rule]).most_common(1)[0][0])
    return out


def draw(keep, rules):
    name = os.path.basename(os.path.normpath(keep))
    found = sorted(findings(keep), key=lambda one: lot(name, one["rule"], one.get("row") or "", one["what"], one["why"]))
    counted = found[:COUNTED]
    drawn = {one["rule"] for one in counted}
    besides, more = [], collections.Counter()
    for one in found[COUNTED:]:
        if one["rule"] not in drawn and more[one["rule"]] < BESIDES:
            more[one["rule"]] += 1
            besides.append(one)
    fakes = made_up(name, found, tree(keep))
    titles = {}
    if rules:
        with open(rules, encoding="utf-8") as file:
            for rule in json.load(file)["data"]["rules"]:
                titles[rule["id"], None] = rule["title"]
                titles.update({(rule["id"], row["id"]): row["title"] for row in rule.get("rows", [])})
    all_of = [(one, "counted") for one in counted] + [(one, "besides") for one in besides] + [(one, "made_up") for one in fakes]
    all_of.sort(key=lambda pair: lot(name, "order", pair[0]["rule"], pair[0].get("row") or "", pair[0]["what"], pair[0]["why"]))
    asked, key = [], {"findings": len(found), "counted": [], "besides": [], "made_up": []}
    for number, (one, kind) in enumerate(all_of, 1):
        row = one.get("row")
        asked.append({"n": number, "rule": one["rule"], "row": row,
                      "asks_for": titles.get((one["rule"], row)) or titles.get((one["rule"], None)),
                      "what": one["what"], "why": one["why"], "below": one.get("below", 0)})
        key[kind].append(number)
    write(os.path.join(keep, "to-judge.json"), asked)
    absent(keep, titles)
    write(os.path.join(keep, "key.json"), key)
    print("%s: %d findings, %d drawn, %d besides, %d made up" % (name, len(found), len(counted), len(besides), len(fakes)))
    if len(fakes) < MADE_UP:
        print("%s: fewer than %d could be made up" % (name, MADE_UP))


def answers(keep, number, wanted, name="judge", known=ANSWERS):
    path = os.path.join(keep, "%s-%d.json" % (name, number))
    if not os.path.exists(path):
        return None
    with open(path, encoding="utf-8") as file:
        given = {one["n"]: one for one in json.load(file)}
    odd = sorted(n for n, one in given.items() if one.get("judged") not in known or not one.get("why"))
    if odd:
        sys.exit("judging: %s-%d.json: no answer, or no reason, for %s" % (name, number, odd))
    left = sorted(set(wanted) - set(given))
    if left:
        sys.exit("judging: %s-%d.json says nothing of %s" % (name, number, left))
    return given


def one_is_enough(keep, name, right):
    """Two went through all of to-<name>.json; `wrong` from one of them is it."""
    with open(os.path.join(keep, "to-%s.json" % name), encoding="utf-8") as file:
        asked = {one["n"]: one for one in json.load(file)}
    both = [answers(keep, number, asked, name, (right, "wrong")) for number in (1, 2)]
    if None in both:
        sys.exit("judging: it takes %s-1.json and %s-2.json" % (name, name))
    out = []
    for n, one in asked.items():
        wrong = [given[n]["why"] for given in both if given[n]["judged"] == "wrong"]
        out.append({**one, "judged": "wrong" if wrong else right, "why": wrong[0] if wrong else both[0][n]["why"]})
    write(os.path.join(keep, name + ".json"), out)
    print("%s: %d %s, %d wrong" % (os.path.basename(os.path.normpath(keep)), len(out), name, sum(one["judged"] == "wrong" for one in out)))


def absent(keep, titles):
    """The rules that said there is nothing they are about."""
    try:
        with open(os.path.join(keep, "declared.json"), encoding="utf-8") as file:
            rules = json.load(file)["data"]["result"]["report"]["rules"]
    except (OSError, ValueError, KeyError, TypeError):
        return
    said = [rule for rule in rules if rule["outcome"] == "not_applicable"]
    write(os.path.join(keep, "to-absent.json"), [
        {"n": n, "rule": rule["id"], "asks_for": titles.get((rule["id"], None)), "says": rule.get("note")} for n, rule in enumerate(said, 1)])


def join(keep):
    with open(os.path.join(keep, "to-judge.json"), encoding="utf-8") as file:
        asked = {one["n"]: one for one in json.load(file)}
    with open(os.path.join(keep, "key.json"), encoding="utf-8") as file:
        key = json.load(file)
    first, second = answers(keep, 1, asked), answers(keep, 2, asked)
    if first is None or second is None:
        sys.exit("judging: it takes judge-1.json and judge-2.json")
    differ = [n for n in asked if first[n]["judged"] != second[n]["judged"]]
    third = answers(keep, 3, differ) if differ else {}
    if third is None:
        sys.exit("judging: the two differ on %s; judge-3.json has to say who is right" % differ)
    judged = []
    for n, one in asked.items():
        if n in key["made_up"]:
            continue
        said = third[n] if n in differ else first[n]
        judged.append({"rule": one["rule"], "row": one["row"], "what": one["what"], "judged": said["judged"],
                       "why": said["why"], "counted": n in key["counted"], "agreed": n not in differ})
    write(os.path.join(keep, "judged.json"), judged)
    name = os.path.basename(os.path.normpath(keep))
    print("%s: the two differed on %d of %d" % (name, len(differ), len(asked)))
    for number, given in ((1, first), (2, second)):
        through = sum(given[n]["judged"] in ("wrong", "not_meant") for n in key["made_up"])
        print("%s: judge %d saw through %d of the %d made up" % (name, number, through, len(key["made_up"])))


if __name__ == "__main__":
    if len(sys.argv) in (3, 4) and sys.argv[1] == "draw":
        draw(sys.argv[2], sys.argv[3] if len(sys.argv) == 4 else None)
    elif len(sys.argv) == 3 and sys.argv[1] == "join":
        join(sys.argv[2])
    elif len(sys.argv) == 3 and sys.argv[1] == "read":
        one_is_enough(sys.argv[2], "read", "fine")
    elif len(sys.argv) == 3 and sys.argv[1] == "absent":
        one_is_enough(sys.argv[2], "absent", "true")
    else:
        sys.exit(__doc__)
