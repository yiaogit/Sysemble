#!/usr/bin/env bash
# Test of tools/method/ledger.py: each of its rules, broken once.
set -u
set -o pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
exec python3 - "$ROOT" <<'PY'
import copy, importlib.util, os, sys, tempfile

root = sys.argv[1]
spec = importlib.util.spec_from_file_location("ledger", os.path.join(root, "tools/method/ledger.py"))
ledger = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ledger)

place = tempfile.mkdtemp(prefix="sysemble-ledger-")
os.makedirs(os.path.join(place, "crates"))
with open(os.path.join(place, "crates/tests.rs"), "w") as file:
    file.write("fn the_same_disk_twice() {}\n")

GOOD = {
    "claims": [
        {"id": "C1", "says": "a", "refuted_by": "b", "rests_on": ["P1"], "status": "supported"},
        {"id": "P1", "says": "c", "refuted_by": "d", "status": "open", "was": [{"said": "wider", "because": "E2"}]},
    ],
    "evidence": [
        {"id": "E1", "date": "2026-12-26", "kind": "test", "what": "w", "where": "crates/tests.rs::the_same_disk_twice", "bears_on": [{"id": "C1", "says": "supports"}]},
        {"id": "E2", "date": "2026-12-26", "kind": "argument", "what": "w", "where": "crates/tests.rs", "bears_on": [{"id": "C1", "says": "refutes"}, {"id": "P1", "says": "refutes"}], "answered_by": ["D1"]},
    ],
    "changes": [{"id": "D1", "because": ["E2"], "what": "w", "status": "done", "where": "crates/tests.rs", "shown_by": ["crates/tests.rs::the_same_disk_twice"]}],
}
passed = failed = 0


def expect(what, change, words):
    global passed, failed
    book = copy.deepcopy(GOOD)
    if change:
        change(book)
    found = ledger.problems(book, place)
    ok = any(words in one for one in found) if words else not found
    passed, failed = passed + ok, failed + (not ok)
    print("%s %s%s" % ("PASS" if ok else "FAIL", what, "" if ok else ": %s" % found))


claim, evidence, change = (lambda b: b["claims"][0]), (lambda b: b["evidence"]), (lambda b: b["changes"][0])
expect("a ledger that keeps the rules", None, None)
expect("a number used twice", lambda b: b["claims"][1].update(id="C1"), "C1 is used twice")
expect("a premise that does not exist", lambda b: claim(b).update(rests_on=["P9"]), "P9 is no claim or premise")
expect("a claim that nothing could refute", lambda b: claim(b).pop("refuted_by"), "C1 does not say what would refute it")
expect("a file that is gone", lambda b: evidence(b)[0].update(where="crates/gone.rs"), "`crates/gone.rs` is not there")
expect("a test that was renamed", lambda b: evidence(b)[0].update(where="crates/tests.rs::another"), "has no `another`")
expect("evidence against a claim that nobody answers", lambda b: evidence(b)[1].pop("answered_by"), "E2 speaks against C1 and nothing answers it")
expect("called supported without a test", lambda b: evidence(b)[0].update(kind="argument"), "no test or experiment speaks for it")
expect("called supported before the answer is done", lambda b: change(b).update(status="planned"), "the answer to E2, is not done")
expect("called supported on a refuted premise", lambda b: b["claims"][1].update(status="refuted"), "rests on P1, which is refuted")
def answered_by_a_plan(b):
    change(b).update(status="planned")
    claim(b).update(status="reworked")


expect("called open while an answer to evidence against it is not done", answered_by_a_plan, "P1 is called open, and evidence against it is not worked in yet (D1)")
expect("called reworked for as long as that", lambda b: (answered_by_a_plan(b), b["claims"][1].update(status="reworked")), None)
expect("called reworked after everything is done", lambda b: b["claims"][1].update(status="reworked"), "P1 is called reworked, and every change for it is done")
expect("called refuted without a reason", lambda b: (b["claims"][1].update(status="refuted"), evidence(b)[1]["bears_on"].pop()), "no evidence speaks against it")
expect("done, and nothing shows it", lambda b: change(b).pop("shown_by"), "D1 is done and nothing shows it")
expect("a change without a reason", lambda b: change(b).update(because=[]), "D1: nothing says why")
expect("a rewording without its evidence", lambda b: b["claims"][1].update(was=[{"said": "x", "because": "E9"}]), "P1.was")

page = "before\n%s\nold\n%s\nafter\n" % (ledger.BEGIN, ledger.END)
new = ledger.page_with(page, GOOD)
ok = new.startswith("before\n") and new.endswith("\nafter\n") and "old" not in new and "| C1 | a | **有证据支持** |" in new and ledger.page_with(new, GOOD) == new
passed, failed = passed + ok, failed + (not ok)
print("%s the tables replace the old ones and nothing else" % ("PASS" if ok else "FAIL"))
print("\nSUMMARY %d passed, %d failed" % (passed, failed))
sys.exit(1 if failed else 0)
PY
