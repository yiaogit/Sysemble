#!/usr/bin/env bash
# Test of tools/generality/outsider.py on made-up results.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
exec python3 - "$here/../generality/outsider.py" <<'PY'
import json, os, subprocess, sys, tempfile

program = sys.argv[1]
place = tempfile.mkdtemp(prefix="sysemble-outsider-")
passed = failed = 0
SYSTEMS = ["arch", "opensuse", "void", "haos", "nixos"]


def expect(what, ok, more=""):
    global passed, failed
    passed, failed = passed + bool(ok), failed + (not ok)
    print("%s %s%s" % ("PASS" if ok else "FAIL", what, "" if ok else ": %s" % (more,)))


def run(*arguments):
    ended = subprocess.run([sys.executable, "-I", program, *arguments], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    return ended.returncode, ended.stdout


def write(value, *parts):
    os.makedirs(os.path.join(place, *parts[:-1]), exist_ok=True)
    with open(os.path.join(place, *parts), "w", encoding="utf-8") as file:
        if parts[-1].endswith("jsonl"):
            file.writelines(json.dumps(one) + "\n" for one in value)
        else:
            json.dump(value, file)


def read(*parts):
    with open(os.path.join(place, *parts), encoding="utf-8") as file:
        return json.load(file)


def look(outcomes):
    return {"data": {"result": {"report": {"rules": [{"id": name, "outcome": outcome} for name, outcome in outcomes.items()]}}}}


names = ["rule-%d" % n for n in range(9)]
rules = [{"id": name, "title": "Sentence of " + name} for name in names]
rules[3]["rows"] = [{"id": "row-%d" % n, "title": "Row %d" % n} for n in range(5)]
write({"data": {"rules": rules}}, "rules.json")
outcomes = {name: "pass" for name in names}
outcomes["rule-8"] = "not_applicable"
for system in SYSTEMS:
    write(look(outcomes), system, "first.json")
commit = "a" * 40
code, said = run("draw", place, commit, *SYSTEMS)
drawn = {system: read(system, "mistakes.json") for system in SYSTEMS}
all_of = [one for system in SYSTEMS for one in drawn[system]]
expect("61 are drawn, twelve or thirteen of each system", code == 0 and [one["n"] for one in all_of] == list(range(1, 62))
       and sorted(map(len, drawn.values())) == [12, 12, 12, 12, 13], said)
expect("a rule that does not apply is not drawn, every other one is", {one["rule"] for one in all_of} == set(names) - {"rule-8"})
table = [one for one in all_of if one["rule"] == "rule-3"]
expect("of a table one row is meant, and not always the same", all(one["row"] and one["asks_for"].endswith(one["row"].replace("row-", "Row ")) for one in table)
       and len({one["row"] for one in table}) > 1, table)
run("draw", place, commit, *SYSTEMS)
expect("the same commit draws the same", all(read(system, "mistakes.json") == drawn[system] for system in SYSTEMS))
run("draw", place, "b" * 40, *SYSTEMS)
expect("another one draws others", any(read(system, "mistakes.json") != drawn[system] for system in SYSTEMS))

# So many of each system, and some that are about no rule of ours.
code, said = run("draw", "--each", "12", "--free", "6", place, commit, "void", "haos")
each = {system: read(system, "mistakes.json") for system in ("void", "haos")}
expect("so many of each system, and so many about none", code == 0 and all(
    [one["rule"] is None for one in those] == [False] * 12 + [True] * 6 for those in each.values()), said)
expect("they are numbered through", [one["n"] for system in ("void", "haos") for one in each[system]] == list(range(1, 37)))
expect("what is about none says no sentence of a rule", not any(rule["title"] in one["asks_for"] for one in each["void"][12:] for rule in rules))
expect("without that the 61 are what they were", run("draw", place, commit, *SYSTEMS)[0] == 0
       and all(read(system, "mistakes.json") == drawn[system] for system in SYSTEMS))
expect("a number is wanted", run("draw", "--free", "many", place, commit, "void")[0] == 1)

ask = lambda n, rule: {"n": n, "rule": rule, "row": None, "asks_for": "x"}
old = {"rule": "rule-1", "what": "/etc/old", "why": "It is open, and 3 below it."}
write([ask(n, rule) for n, rule in ((1, "rule-1"), (2, "rule-1"), (3, "rule-2"), (4, "rule-4"), (5, "rule-1"), (6, "rule-5"), (7, "rule-1"))], "void", "mistakes.json")
write([old], "void", "findings.jsonl")
write(look({**outcomes, "rule-5": "not_answered"}), "void", "first.json")


def made(n, where, found, **changed):
    """What somebody did, and the look at the disk with that alone."""
    write({"what": "mistake %d" % n, "after": "a report", "where": where}, "void", "mistakes", "%d.json" % n)
    write([old, *found], "void", "mistakes", "%d.look.jsonl" % n)
    write(look({**outcomes, "rule-5": "not_answered", **{rule.replace("_", "-"): said for rule, said in changed.items()}}), "void", "mistakes", "%d.look.json" % n)


made(1, ["/etc/new"], [{"rule": "rule-1", "what": "/etc/new", "why": "It is open."}])
made(2, ["/etc/old"], [])
made(3, ["/etc/ssh/more.conf"], [{"rule": "rule-7", "what": "PermitRootLogin", "why": "`/etc/ssh/more.conf` says yes."}])
made(4, ["/nowhere"], [], rule_4="not_answered")
# Something else was found; it does not name this one.
made(5, ["/etc/hidden"], [{"rule": "rule-1", "what": "/etc/another", "why": "It is open."}])
made(6, ["/etc/silent"], [])
# The same old finding with another number in its sentence.
made(7, ["/etc/old"], [{**old, "why": "It is open, and 4 below it."}])
code, said = run("join", place, "void")
seen = {one["n"]: (one["seen"], one["how"]) for one in read("void", "outsider.json")}
expect("what is found anew was seen", seen[1] == (True, "its rule names it"), seen)
expect("what was found before does not count", seen[2] == (False, "passed over"), seen)
expect("what only another rule says is not what this one is about", seen[3] == (False, "passed over; only named by rule-7"), seen)
expect("an answer that is taken back is not passed over", seen[4] == (True, "its rule says now that it has no answer"), seen)
expect("the rest is passed over and named", seen[5][0] is False and "not seen: 5, rule-1: mistake 5" in said, said)
expect("a rule that never had an answer has not seen it", seen[6] == (False, "its rule had no answer before either"), seen)
expect("an old finding that counts one more is not new", seen[7] == (False, "passed over"), seen)
write(read("void", "mistakes.json") + [ask(8, None), ask(9, None)], "void", "mistakes.json")
made(8, ["/etc/free"], [{"rule": "rule-6", "what": "/etc/free", "why": "It is open."}])
made(9, ["/etc/unheard"], [{"rule": "rule-6", "what": "/etc/free", "why": "It is open."}])
code, said = run("join", place, "void")
seen = {one["n"]: (one["seen"], one["how"]) for one in read("void", "outsider.json")}
expect("what is about no rule is seen when any rule names it", seen[8] == (True, "named by rule-6") and seen[9] == (False, "passed over"), seen)
expect("and is counted by itself", code == 0 and "void: 2 of 7 were seen" in said and "void: 1 of 2 about no rule were seen" in said, said)
write(read("void", "mistakes.json")[:7], "void", "mistakes.json")
os.remove(os.path.join(place, "void", "mistakes", "7.look.json"))
code, said = run("join", place, "void")
expect("a mistake that was not made stops it", code == 1 and "mistake 7 was not made" in said, said)
made(7, ["/etc/old"], [])
write({"what": "mistake", "after": "a report", "where": ["/"]}, "void", "mistakes", "5.json")
expect("a word that is everywhere is refused", run("join", place, "void")[0] == 1)
print("outsider: %d passed, %d failed" % (passed, failed))
sys.exit(1 if failed else 0)
PY
