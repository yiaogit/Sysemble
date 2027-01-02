#!/usr/bin/env python3
"""A table of what run.sh found, read the way docs/plan/generality-test.md
says it is read (its parts 4 and 5).

    python3 -I tools/generality/summary.py <results>

What programs found stands in <results>/<system>/first.json, declared.json,
again.txt, renamed.txt and compared.txt. What takes people stands beside it, and without it
nothing is claimed:

  judged.json   the findings that were judged, a list of {"rule", "what",
                "judged": "true" | "wrong" | "not_meant" | "on_purpose",
                "why", "counted": true for the ones drawn by lot, false for
                those looked at besides}
  absent.json   for each rule that said it does not apply, whether that is
                so: a list of {"rule", "judged": "true" | "wrong", "why"}
  outsider.json the mistakes somebody else put on the disk: a list of
                {"rule", "what", "seen": true | false}; those without a rule
                are about none of ours and are not counted here
"""
import json
import os
import sys

GROUPS = {
    "debian": "work", "ubuntu": "work", "fedora": "work", "alpine": "work", "openwrt": "work",
    "rocky": "work", "raspios": "work", "flatcar": "work",
    "amazon": "work", "gentoo": "work", "yocto": "work", "openeuler": "work",
    "arch": "held", "opensuse": "held", "void": "held", "haos": "held", "nixos": "held",
}
HELD = [name for name, group in GROUPS.items() if group == "held"]
SEEN_WANTED, FALSE_ALLOWED, CONFIDENCE = 0.90, 0.10, 0.05
# So many are judged, and so many of them may be wrong, for the sentence that
# at most a tenth of the findings are (docs/design/0039-method.md, theorem 6).
JUDGED, WRONG_ALLOWED = 76, 3
# Of a rule that was not drawn so many are looked at besides.
BESIDES = 5
OUTSIDER, OUTSIDER_ALLOWED = 61, 2
JUDGEMENTS = ("true", "wrong", "not_meant", "on_purpose")
# Where more than half of what is found is how the system is meant to be,
# people stop reading.
ON_PURPOSE_ALLOWED = 0.5


def upper(wrong, judged):
    """The largest share that is still compatible with `wrong` of `judged`, at
    95 % (Clopper and Pearson, one-sided)."""
    from math import comb
    low, high = wrong / judged, 1.0
    for _ in range(60):
        middle = (low + high) / 2
        chance = sum(comb(judged, i) * middle ** i * (1 - middle) ** (judged - i) for i in range(wrong + 1))
        low, high = (middle, high) if chance > CONFIDENCE else (low, middle)
    return high


def load(*parts):
    path = os.path.join(*parts)
    if not os.path.exists(path) or os.path.getsize(path) == 0:
        return None
    with open(path, encoding="utf-8") as file:
        try:
            return json.load(file)
        except ValueError:
            return None


def result(answer):
    return ((answer or {}).get("data") or {}).get("result") or {}


def text(*parts):
    path = os.path.join(*parts)
    if not os.path.exists(path):
        return ""
    with open(path, encoding="utf-8", errors="replace") as file:
        return file.read().strip()


def checked(keep, name):
    """What same-answers.sh says of one of its checks; None when nothing."""
    said = [line.split(":")[0] for line in text(keep, "renamed.txt").splitlines()]
    return False if "FAIL " + name in said else True if "PASS " + name in said else None


def seen(report, wrongly_absent):
    """The rules that see, and those that apply. One that said it does not
    apply where it does is among those that apply and did not see."""
    applicable = [r for r in report["rules"] if r["outcome"] != "not_applicable" or r["id"] in wrongly_absent]
    noticed = [r for r in applicable
               if r["exam"] == "noticed" and r["outcome"] not in ("not_answered", "not_applicable")]
    return noticed, applicable


def judgement(line, judged):
    # The same finding twice is one.
    judged = list({(one["rule"], one.get("row"), one["what"], one.get("n")): one for one in judged}.values())
    # Whoever answers with another word has not answered.
    judged = [j for j in judged if j["judged"] in JUDGEMENTS]
    counted = [j for j in judged if j.get("counted", True)]
    wrong = [j for j in counted if j["judged"] in ("wrong", "not_meant")]
    line["judged"] = (len(wrong), len(counted), upper(len(wrong), len(counted)) if counted else 1.0)
    line["on_purpose"] = sum(j["judged"] == "on_purpose" for j in counted)
    # A rule that is wrong everywhere drowns among the others when it has few.
    by_rule = {}
    for one in judged:
        by_rule.setdefault(one["rule"], []).append(one["judged"] in ("wrong", "not_meant"))
    line["bad_rules"] = sorted(rule for rule, all_of in by_rule.items() if len(all_of) >= 3 and sum(all_of) * 2 > len(all_of))
    # Fewer than three say little; they are written out all the same.
    line["few_and_wrong"] = sorted("%s (%d)" % (rule, len(all_of)) for rule, all_of in by_rule.items() if len(all_of) < 3 and all(all_of))
    line["unjudged"] = sorted(rule for rule, many in line["finds"].items() if len(by_rule.get(rule, [])) < min(many, BESIDES))


def row(results, system):
    keep = os.path.join(results, system)
    disk = load(keep, "disk.json") or {}
    first, declared = result(load(keep, "first.json")), result(load(keep, "declared.json"))
    line = {"system": system, "group": GROUPS.get(system, "other"), "version": disk.get("version", ""), "problems": []}
    report = first.get("report")
    if not report:
        line["unread"] = first.get("detail") or "no answer"
        return line
    line["files"] = report["disk"]["files"]
    line["seconds"] = sum(report["took_ms"].values()) / 1000
    line["findings"] = sum(r["count"] for r in report["rules"])
    line["finds"] = {r["id"]: r["count"] for r in report["rules"] if r["count"]}
    line["limits"] = report["limits"]
    # Three answers: done and the same, done and not the same, not done.
    line["again"], line["renamed"] = checked(keep, "again"), checked(keep, "renamed")
    again = text(keep, "again.txt")
    if again != "same":
        line["again"] = False if again else None
    # What runs is not what was read from the disk, and nobody said so.
    compared = text(keep, "compared.txt").splitlines()
    to_read = load(keep, "to-read.json")
    # One that compared nothing has not compared, and neither has one whose
    # list for the readers is not there.
    if compared and compared[-1].startswith("SUMMARY ") and not compared[-1].startswith("SUMMARY 0 ") and isinstance(to_read, list):
        line["compared"] = [one.removeprefix("- OTHER: ") for one in compared if one.startswith("- OTHER: ")]
        # What the start made, and what those said who read it.
        line["made"] = to_read
        read = {one["n"]: one for one in load(keep, "read.json") or []}
        line["made_unread"] = [one["what"] for one in line["made"] if read.get(one["n"], {}).get("what") != one["what"]]
        line["made_wrong"] = [one["what"] + ": " + one["why"] for one in read.values() if one["judged"] == "wrong"]
        line["made_unread"] += [one["what"] for one in read.values() if one["judged"] not in ("wrong", "fine")]
    line["cannot_start"] = "neither a boot loader nor a kernel" in text(keep, "inside.txt")
    if declared.get("report"):
        absent = {r["id"] for r in declared["report"]["rules"] if r["outcome"] == "not_applicable"}
        looked_at = {j["rule"]: j["judged"] for j in load(keep, "absent.json") or []}
        line["absent"] = len(absent)
        line["absent_open"] = sorted(absent - set(looked_at))
        line["absent_wrong"] = sorted(rule for rule in absent if looked_at.get(rule) == "wrong")
        # It says that there is nothing here for it, and passed over what was
        # put there: whoever judged it, that is no answer.
        both = lambda r, what: r.get(what, 0) + r.get(what + "_alone", 0)
        line["absent_missed"] = ["%s (%d of %d)" % (r["id"], both(r, "planted") - both(r, "noticed"), both(r, "planted"))
                                 for r in declared["report"]["rules"]
                                 if r["outcome"] == "not_applicable" and both(r, "noticed") < both(r, "planted")]
        noticed, applicable = seen(declared["report"], set(line["absent_wrong"]))
        line["seen"] = (len(noticed), len(applicable))
        # With those that were alone in a copy: one of them that is missed is
        # no less a miss.
        line["planted"] = (sum(both(r, "noticed") for r in applicable), sum(both(r, "planted") for r in applicable))
        line["not_seen"] = [r for r in applicable if r not in noticed]
        # A pass of a rule that did not see its plants must not be called one.
        unproven = [r for r in applicable if r["outcome"] == "pass" and r["exam"] != "noticed"]
        if unproven:
            line["problems"].append("nothing stands behind the pass of " + ", ".join(r["id"] for r in unproven))
    judged = load(keep, "judged.json")
    if judged:
        judgement(line, judged)
    line["outsider"] = load(keep, "outsider.json") or []
    return line


def few_wrong(r):
    """JUDGED were judged and at most WRONG_ALLOWED of them are wrong; or all
    there are, when there are fewer. None when it cannot be said."""
    if "judged" not in r:
        return None
    wrong, judged, _ = r["judged"]
    if r["findings"] <= JUDGED:
        return wrong <= FALSE_ALLOWED * judged if judged == r["findings"] else None
    if judged != JUDGED:
        return None
    if wrong <= WRONG_ALLOWED:
        return True
    return None if wrong <= FALSE_ALLOWED * JUDGED else False


def missing(r):
    """What a system has not done of what is asked for, in words."""
    said = []
    if "unread" in r:
        return ["it was not read"]
    if "seen" not in r:
        said.append("no look with a declaration")
    elif not r["seen"][1] or r["seen"][0] / r["seen"][1] < SEEN_WANTED:
        said.append("fewer than nine tenths of the rules see")
    few = few_wrong(r)
    if few is None:
        said.append("whether at most a tenth of the findings are wrong cannot be said")
    elif not few:
        said.append("more than a tenth of the findings are wrong")
    if "judged" in r and r["on_purpose"] > ON_PURPOSE_ALLOWED * r["judged"][1]:
        said.append("more than half of the findings are how the system is meant to be (%d of %d)" % (r["on_purpose"], r["judged"][1]))
    if r.get("unjudged"):
        said.append("too few findings were judged of " + ", ".join(r["unjudged"]))
    if r.get("bad_rules"):
        said.append("most findings are wrong of " + ", ".join(r["bad_rules"]))
    for check, name in (("again", "the same again"), ("renamed", "the same under another name")):
        if r[check] is None:
            said.append("%s was not checked" % name)
        elif not r[check]:
            said.append("it was not %s" % name)
    if r.get("compared"):
        said.append("%d things are not so when it runs, and the report does not say it" % len(r["compared"]))
    if r.get("made_unread"):
        said.append("%d things that the start made were read by nobody" % len(r["made_unread"]))
    if r.get("made_wrong"):
        said.append("the report is wrong about %d things that the start makes" % len(r["made_wrong"]))
    if "compared" not in r and not r["cannot_start"]:
        said.append("it was not started and looked at from inside")
    if r.get("absent_open"):
        said.append("nobody looked whether these do not apply: " + ", ".join(r["absent_open"]))
    if r.get("absent_wrong"):
        said.append("these do apply: " + ", ".join(r["absent_wrong"]))
    if r.get("absent_missed"):
        said.append("these said that they do not apply, and did not notice what was put there: " + ", ".join(r["absent_missed"]))
    return said + r["problems"]


def failed(r):
    """What went wrong in this run. It goes into the ledger (docs/method/)
    before what went right does; what nobody has done yet is not in it."""
    if "unread" in r:
        return ["it was not read: %s" % r["unread"]]
    said = []
    if "seen" in r and r["seen"][1] and r["seen"][0] / r["seen"][1] < SEEN_WANTED:
        said.append("fewer than nine tenths of the rules see (%d of %d, %s): not %s" % (
            *r["seen"], percent(*r["seen"]), ", ".join(rule["id"] for rule in r["not_seen"])))
    if "planted" in r and r["planted"][0] < r["planted"][1]:
        said.append("%d planted defects were not noticed" % (r["planted"][1] - r["planted"][0]))
    if r.get("absent_missed"):
        said.append("these said that they do not apply, and did not notice what was put there: " + ", ".join(r["absent_missed"]))
    if r["again"] is False:
        said.append("another look gave another answer")
    if r["renamed"] is False:
        said.append("under another name or without the package database it answers something else")
    if r.get("compared"):
        said.append("%d things are not so when it runs" % len(r["compared"]))
    if r.get("made_wrong"):
        said.append("the report is wrong about %d things that the start makes" % len(r["made_wrong"]))
    if r.get("bad_rules"):
        said.append("most findings are wrong of " + ", ".join(r["bad_rules"]))
    return said + r["problems"]


def percent(part, whole):
    return "%.1f %%" % (100 * part / whole) if whole else "—"


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    results = sys.argv[1]
    names = [s for s in list(GROUPS) + ["talos"] if os.path.isdir(os.path.join(results, s))]
    names += sorted(s for s in os.listdir(results) if os.path.exists(os.path.join(results, s, "first.json")) and s not in names)
    rows = [row(results, name) for name in names]
    print("What went wrong:\n")
    bad = [(r["system"], one) for r in rows for one in failed(r)]
    for system, one in bad:
        print("- %s: %s" % (system, one))
    print("%s\n" % ("" if bad else "- nothing"))
    print("| System | Group | Files, time | Findings | Rules that see | Planted, noticed | Wrong findings | On purpose | Same again | Same under another name | Not so when it runs | Made by the start: wrong, not read |")
    print("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
    for r in rows:
        if "unread" in r:
            print("| %s %s | %s | not read: %s | | | | | | | | | |" % (r["system"], r["version"], r["group"], r["unread"]))
            continue
        see = "%d of %d (%s)" % (*r["seen"], percent(*r["seen"])) if "seen" in r else "—"
        planted = "%d of %d" % r["planted"] if "planted" in r else "—"
        wrong, purpose = "not judged", "not judged"
        if "judged" in r:
            wrong = "%d of %d" % r["judged"][:2]
            if r["judged"][1] < r["findings"]:
                wrong += " (at most %.0f %% of all)" % (100 * r["judged"][2])
            purpose = "%d of %d" % (r["on_purpose"], r["judged"][1])
        yes = {True: "yes", False: "**no**", None: "not checked"}
        runs = str(len(r["compared"])) if "compared" in r else "not compared"
        made = "%d of %d, %d" % (len(r["made_wrong"]), len(r["made"]), len(r["made_unread"])) if "made" in r else "not compared"
        print("| %s %s | %s | %d, %.1f s | %d | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            r["system"], r["version"], r["group"], r["files"], r["seconds"], r["findings"], see, planted, wrong, purpose, yes[r["again"]], yes[r["renamed"]], runs, made))
    for r in rows:
        if "unread" in r:
            continue
        print("\n**%s**: %s" % (r["system"], ", ".join("%s %d" % one for one in r["finds"].items()) or "nothing was found"))
        for rule in r.get("not_seen", []):
            planted = "%d of %d, alone %d of %d" % tuple(rule.get(what, 0) for what in ("noticed", "planted", "noticed_alone", "planted_alone"))
            print("- not seen: %s (%s, %s, %s)%s" % (rule["id"], rule["outcome"], rule["exam"], planted, ": " + rule["note"] if rule.get("note") else ""))
        for limit in r["limits"]:
            print("- not looked at: %s" % limit)
        for other in r.get("compared", []):
            print("- **not so when it runs**: %s" % other)
        for one in r.get("made_wrong", []):
            print("- **made by the start, and the report is wrong**: %s" % one)
        for one in r.get("made_unread", []):
            print("- made by the start, and read by nobody: %s" % one)
        for problem in r["problems"]:
            print("- **PROBLEM: %s**" % problem)
    held = {r["system"]: r for r in rows if r["group"] == "held"}
    if held:
        conclusion(held, [r for r in rows if r["group"] == "work"])


def conclusion(held, work):
    """What part 5 of the plan makes of the systems that were held back. One
    without a result has not done what was asked for. The others were there to
    mend the rules on, and what went wrong on them is said as well."""
    lacks = {name: missing(held[name]) if name in held else ["there is no result of it"] for name in HELD}
    good = [name for name in HELD if not lacks[name]]
    print("\nOf the %d systems held back, %d do all that was asked for: %s" % (len(HELD), len(good), ", ".join(good) or "none"))
    for name in HELD:
        for why in lacks[name]:
            print("- %s: %s" % (name, why))
        if held.get(name, {}).get("cannot_start"):
            print("- %s has no kernel, so nobody saw it run" % name)
        if held.get(name, {}).get("few_and_wrong"):
            print("- %s: all that was judged is wrong of %s" % (name, ", ".join(held[name]["few_and_wrong"])))
    # The same one twice is one.
    others = list({(name, one.get("n"), one["rule"], one["what"]): one for name, r in held.items() for one in r.get("outsider", []) if one["rule"]}.values())
    passed = [one for one in others if not one["seen"]]
    enough = len(others) == OUTSIDER and len(passed) <= OUTSIDER_ALLOWED
    print("\nOf %d mistakes somebody else put there, %d were not seen%s" % (
        len(others), len(passed), ": at most a tenth of such ones are, with 95 % confidence" if enough else ""))
    if len(others) != OUTSIDER:
        print("- there have to be %d" % OUTSIDER)
    for one in passed:
        print("- not seen: %s, %s (%s)" % (one["rule"], one["what"], one["how"]))
    held_back = "the five systems nobody had opened before (%s)" % ", ".join(good)
    if len(good) == len(HELD) and enough:
        says = "it holds on " + held_back
    elif len(good) == len(HELD):
        says = "its own exam and its findings hold on %s; of mistakes that others make it sees too few to say so" % held_back
    elif len(good) >= 3:
        says = "it was tried on these systems, and holds on %s" % ", ".join(good)
    else:
        says = "nothing yet: something is wrong with the method itself"
    # Of the others: which have something in the list at the top.
    wrong = [r["system"] for r in work if failed(r)]
    right = [r["system"] for r in work if not failed(r)]
    if work:
        says += "; of the %d it was mended on nothing went wrong on %s" % (len(work), ", ".join(right) or "none")
        says += ", and something did on " + ", ".join(wrong) if wrong else ""
    print("\nWhat may be said: %s." % says)


if __name__ == "__main__":
    main()
