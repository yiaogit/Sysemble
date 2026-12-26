#!/usr/bin/env bash
# How tools/generality/summary.py reads results: made-up ones, good and bad.
# What was not done, and what cannot be said, never counts as done. No system
# was looked at for this; only the names are those of the plan.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
summary=$here/../generality/summary.py
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cat >"$work/make.py" <<'PY'
import json, os, sys

root, how = sys.argv[1:3]
IDS = 20


def rule(n, outcome="pass", exam="noticed", planted=59, noticed=59, count=0):
    return dict(id="r%d" % n, outcome=outcome, exam=exam, planted=planted, noticed=noticed, count=count, findings=[])


def system(name, rules, wrong=0, judged=76, again="same", renamed="PASS again: x\nPASS renamed: x\n",
           absent=(), more=(), verdict="fail", outsider=None, compared="SUMMARY 9 the same, 0 other\n", inside="", made=(), read=None):
    keep = os.path.join(root, name)
    os.makedirs(keep)
    report = dict(disk=dict(files=1000), took_ms=dict(rules=1), rules=rules, limits=[])
    for file in ("first.json", "declared.json"):
        write(keep, file, dict(data=dict(result=dict(report=report, verdict=verdict))))
    write(keep, "disk.json", dict(version="1"))
    with open(os.path.join(keep, "again.txt"), "w") as file:
        file.write(again)
    with open(os.path.join(keep, "renamed.txt"), "w") as file:
        file.write(renamed)
    with open(os.path.join(keep, "compared.txt"), "w") as file:
        file.write(compared)
    with open(os.path.join(keep, "inside.txt"), "w") as file:
        file.write(inside)
    with open(os.path.join(keep, "to-read.json"), "w") as file:
        json.dump([dict(n=n, what=what) for n, what in enumerate(made, 1)], file)
    if read is not None:
        with open(os.path.join(keep, "read.json"), "w") as file:
            json.dump(read, file)
    write(keep, "absent.json", [dict(rule=a, judged=j) for a, j in absent])
    write(keep, "judged.json", [dict(rule="r0", what=str(i), judged="wrong" if i < wrong else "true") for i in range(judged)] + list(more))
    if outsider:
        write(keep, "outsider.json", outsider)


def write(keep, name, value):
    with open(os.path.join(keep, name), "w") as file:
        json.dump(value, file)


FIVE = [("arch", 12), ("opensuse", 12), ("void", 12), ("haos", 12), ("nixos", 13)]
found = [rule(0, "fail", count=197)]
all_see = found + [rule(n) for n in range(1, IDS)]
away = rule(IDS, "not_applicable", "not_examined", 0, 0)
made = {
    "good": lambda: system("arch", all_see + [away], 3, absent=[("r20", "true")]),
    "few-all-judged": lambda: system("arch", [rule(0, "fail", count=20)] + all_see[1:], 2, 20),
    "too-many-wrong": lambda: system("arch", all_see, 8),
    "cannot-be-said": lambda: system("arch", all_see, 7),
    "only-five-judged": lambda: system("arch", all_see, 0, 5),
    "not-checked": lambda: system("arch", all_see, renamed="nothing to look with, so neither the same again nor under another name was checked\n"),
    "other-again": lambda: system("arch", all_see, renamed="FAIL again: 1\nPASS renamed: x\n"),
    "mostly-absent": lambda: system("arch", found + [rule(n) for n in range(1, 3)] + [rule(n, "not_applicable", "not_examined", 0, 0) for n in range(3, 25)]),
    "absent-and-passed-over": lambda: system("arch", all_see + [rule(IDS, "not_applicable", "missed", 10, 0)], absent=[("r20", "true")]),
    "wrongly-absent": lambda: system("arch", all_see + [away], absent=[("r20", "wrong")]),
    "not-examined": lambda: system("arch", all_see[:-3] + [rule(n, exam="not_examined", planted=0, noticed=0) for n in (17, 18, 19)]),
    "unproven-pass": lambda: system("arch", [rule(0, "fail", count=197)] + all_see[1:-1] + [rule(19, exam="not_examined", planted=0, noticed=0)], verdict="pass"),
    "missed-alone": lambda: system("arch", all_see[:-1] + [{**rule(19, "not_answered", "missed"), "planted_alone": 5, "noticed_alone": 4}]),
    "one-rule-all-wrong": lambda: system("arch", all_see[:-1] + [rule(19, "fail", count=3)], more=[dict(rule="r19", what=str(i), judged="not_meant", counted=False) for i in range(3)]),
    "not-compared": lambda: system("arch", all_see, compared="not started, so not compared\n"),
    "has-no-kernel": lambda: system("void", all_see, compared="compare: it did not start\n", inside="from-inside: void has neither a boot loader nor a kernel, so it does not start\n"),
    "same-one-judged": lambda: system("arch", all_see, 0, 1, more=[dict(rule="r0", what="0", judged="true")] * 75),
    "a-rule-unjudged": lambda: system("arch", all_see[:-1] + [rule(19, "fail", count=30)], more=[dict(rule="r19", what=str(i), judged="true", counted=False) for i in range(4)]),
    "two-all-wrong": lambda: system("arch", all_see[:-1] + [rule(19, "fail", count=2)], more=[dict(rule="r19", what=str(i), judged="wrong", counted=False) for i in range(2)]),
    "five": lambda: [system(name, all_see, outsider=[dict(rule="r1", what=str(i), seen=True, how="found by r1") for i in range(many)]) for name, many in FIVE],
    "five-and-two": lambda: [system(name, all_see, outsider=[dict(rule="r1", what=str(i), seen=True, how="x") for i in range(many)]) for name, many in FIVE]
                            + [system("debian", all_see), system("flatcar", all_see[:-3] + [rule(n, exam="missed", noticed=0) for n in (17, 18, 19)])],
    "five-outsider-bad": lambda: [system(name, all_see, outsider=[dict(rule="r1", what=str(i), seen=i > 0, how="passed over") for i in range(many)]) for name, many in FIVE],
    "three-of-five": lambda: [system(name, all_see) for name, _ in FIVE[:3]],
    "two-of-five": lambda: [system(name, all_see) for name, _ in FIVE[:2]],
    "runs-the-same": lambda: system("arch", all_see, compared="- new: files: /a\n\nSUMMARY 9 the same, 0 other\n"),
    "runs-another": lambda: system("arch", all_see, compared="- OTHER: files: /a: 1\n\nSUMMARY 9 the same, 1 other\n"),
    "made-unread": lambda: system("arch", all_see, made=["files: /a", "files: /b"], read=[dict(n=1, what="files: /a", judged="fine", why="x")]),
    "nothing-compared": lambda: system("arch", all_see, compared="SUMMARY 0 the same, 0 other\n"),
    "all-on-purpose": lambda: system("arch", all_see, 0, 0, more=[dict(rule="r0", what=str(i), judged="on_purpose") for i in range(39)] + [dict(rule="r0", what=str(i), judged="true") for i in range(39, 76)]),
    "unsure": lambda: system("arch", all_see, 0, 75, more=[dict(rule="r0", what="75", judged="unsure")]),
    "read-unsure": lambda: system("arch", all_see, made=["files: /a"], read=[dict(n=1, what="files: /a", judged="unsure", why="x")]),
    "one-many-times": lambda: system("arch", all_see, outsider=[dict(n=1, rule="r1", what="x", seen=True, how="x")] * 61),
    "made-another": lambda: system("arch", all_see, made=["files: /b"], read=[dict(n=1, what="files: /a", judged="fine", why="x")]),
    "made-wrong": lambda: system("arch", all_see, made=["files: /a"], read=[dict(n=1, what="files: /a", judged="wrong", why="it opens the door")]),
    "made-read": lambda: system("arch", all_see, made=["files: /a"], read=[dict(n=1, what="files: /a", judged="fine", why="x")]),
    "outsider-good": lambda: system("arch", all_see, outsider=[dict(rule="r1", what=str(i), seen=i >= 2, how="passed over") for i in range(61)]),
    "outsider-bad": lambda: system("arch", all_see, outsider=[dict(rule="r1", what=str(i), seen=i >= 3, how="passed over") for i in range(61)]),
    "outsider-few": lambda: system("arch", all_see, outsider=[dict(rule="r1", what=str(i), seen=True, how="found by r1") for i in range(13)]),
}
made[how]()
PY

passed=0 failed=0
# reads <how> <words that must be there> [<words that must not>]
reads() {
  rm -rf "$work/results"
  mkdir "$work/results"
  python3 -I "$work/make.py" "$work/results" "$1"
  local said
  said=$(python3 -I "$summary" "$work/results")
  if ! grep -qF -- "$2" <<<"$said"; then
    echo "FAIL $1: no \"$2\" in"; sed 's/^/  /' <<<"$said"; failed=$((failed + 1)); return
  fi
  if [ -n "${3:-}" ] && grep -qF -- "$3" <<<"$said"; then
    echo "FAIL $1: \"$3\" in"; sed 's/^/  /' <<<"$said"; failed=$((failed + 1)); return
  fi
  passed=$((passed + 1))
}
reads good "1 do all that was asked for: arch"
reads few-all-judged "1 do all that was asked for: arch"
reads too-many-wrong "arch: more than a tenth of the findings are wrong" "1 do all"
reads cannot-be-said "arch: whether at most a tenth of the findings are wrong cannot be said" "1 do all"
reads only-five-judged "arch: whether at most a tenth of the findings are wrong cannot be said" "1 do all"
reads not-checked "arch: the same under another name was not checked" "1 do all"
reads not-checked "arch: the same again was not checked"
reads other-again "arch: it was not the same again" "1 do all"
reads mostly-absent "arch: nobody looked whether these do not apply: r10, r11" "1 do all"
reads wrongly-absent "20 of 21 (95.2 %)" "1 do all"
reads absent-and-passed-over "arch: these said that they do not apply, and did not notice what was put there: r20 (10 of 10)" "1 do all"
reads absent-and-passed-over "- arch: these said that they do not apply" "- nothing"
reads not-examined "arch: fewer than nine tenths of the rules see" "1 do all"
reads unproven-pass "PROBLEM: nothing stands behind the pass of r19" "1 do all"
reads missed-alone "- arch: 1 planted defects were not noticed"
reads missed-alone "r19 (not_answered, missed, 59 of 59, alone 4 of 5)"
reads one-rule-all-wrong "arch: most findings are wrong of r19" "1 do all"
reads not-compared "| yes | yes | not compared |"
reads not-compared "arch: it was not started and looked at from inside" "1 do all"
reads has-no-kernel "void has no kernel, so nobody saw it run"
reads has-no-kernel "1 do all that was asked for: void"
reads same-one-judged "arch: whether at most a tenth of the findings are wrong cannot be said" "1 do all"
reads a-rule-unjudged "arch: too few findings were judged of r19" "1 do all"
reads two-all-wrong "arch: all that was judged is wrong of r19 (2)"
reads good "opensuse: there is no result of it"
reads good "What may be said: nothing yet"
reads five "5 do all that was asked for: arch, opensuse, void, haos, nixos"
reads five "What may be said: it holds on the five systems nobody had opened before (arch, opensuse, void, haos, nixos)."
reads five-and-two "nothing went wrong on debian, and something did on flatcar."
reads five-outsider-bad "too few to say so" "What may be said: it holds on"
reads three-of-five "3 do all that was asked for"
reads three-of-five "What may be said: it was tried on these systems, and holds on arch, opensuse, void."
reads two-of-five "What may be said: nothing yet"
reads runs-the-same "| yes | yes | 0 |" "not so when it runs"
reads runs-another "- **not so when it runs**: files: /a: 1"
reads runs-another "arch: 1 things are not so when it runs, and the report does not say it" "1 do all"
reads made-read "- nothing"
reads other-again "- arch: another look gave another answer" "- nothing"
reads runs-another "- arch: 1 things are not so when it runs"
reads not-examined "- arch: fewer than nine tenths of the rules see (17 of 20, 85.0 %): not r17, r18, r19"
reads unproven-pass "- arch: nothing stands behind the pass of r19"
reads made-unread "arch: 1 things that the start made were read by nobody" "1 do all"
reads made-unread "| 0 of 2, 1 |"
reads made-another "arch: 1 things that the start made were read by nobody" "1 do all"
reads made-wrong "arch: the report is wrong about 1 things that the start makes" "1 do all"
reads made-wrong "- **made by the start, and the report is wrong**: files: /a: it opens the door"
reads made-read "1 do all that was asked for: arch"
reads nothing-compared "arch: it was not started and looked at from inside" "1 do all"
reads all-on-purpose "arch: more than half of the findings are how the system is meant to be (39 of 76)" "1 do all"
reads unsure "arch: whether at most a tenth of the findings are wrong cannot be said" "1 do all"
reads read-unsure "arch: 1 things that the start made were read by nobody" "1 do all"
reads one-many-times "Of 1 mistakes somebody else put there"
reads outsider-good "Of 61 mistakes somebody else put there, 2 were not seen: at most a tenth"
reads outsider-bad "3 were not seen" "at most a tenth of such ones"
reads outsider-few "there have to be 61" "at most a tenth of such ones"
echo "generality-summary-test: $passed passed, $failed failed"
[ "$failed" = 0 ]
