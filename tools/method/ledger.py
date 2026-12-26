#!/usr/bin/env python3
"""The ledger between the argument and the software, held to its rules.

    python3 tools/method/ledger.py check     every rule below; ends with 1 when one is broken
    python3 tools/method/ledger.py write     put the tables into docs/method/README.md

The ledger is docs/method/ledger.yaml. Its rules:

* every number is used once, and every number that is named exists;
* evidence and changes name a file that is there; with `path::name` the name
  has to occur in that file, so a test that is renamed or removed is noticed;
* evidence against a claim is answered: by a change, or by the claim saying
  something else since (`was`, with the evidence that made it);
* a claim is `reworked`, and not `open`, as long as a change that answers
  evidence against it is not done;
* a claim is `supported` only when a test or an experiment speaks for it, all
  premises it rests on are at least not refuted, and no evidence against it
  is left whose changes are not done;
* a change that is `done` names what shows it: `shown_by`, a test or a record;
* the tables in docs/method/README.md are those of the ledger.
"""
import os
import sys

import yaml

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
LEDGER = "docs/method/ledger.yaml"
PAGE = "docs/method/README.md"
BEGIN, END = "<!-- ledger: begin -->", "<!-- ledger: end -->"
STATUS = {"open": "还没检验", "reworked": "被推翻过，正在改", "supported": "有证据支持", "refuted": "被推翻"}
DONE = {"planned": "要做", "in_code": "写好了，还没验", "done": "做完了"}
SAYS = {"supports": "支持", "refutes": "推翻", "open": "没有定论"}
KINDS = {"test": "测试", "experiment": "试验", "observation": "实测", "argument": "论证", "review": "挑错"}


def place_problem(where, root):
    path, _, name = str(where).partition("::")
    full = os.path.join(root, path)
    if not os.path.exists(full):
        return "`%s` is not there" % path
    if name:
        if not os.path.isfile(full):
            return "`%s` is not a file, so nothing in it can be named" % path
        with open(full, encoding="utf-8", errors="replace") as file:
            if name not in file.read():
                return "`%s` has no `%s`" % (path, name)
    return None


def problems(ledger, root):
    found = []
    claims, evidence, changes = (ledger.get(k) or [] for k in ("claims", "evidence", "changes"))
    known = {}
    for item in claims + evidence + changes:
        if item["id"] in known:
            found.append("%s is used twice" % item["id"])
        known[item["id"]] = item
    ids = lambda items: {item["id"] for item in items}
    claim_ids, evidence_ids, change_ids = ids(claims), ids(evidence), ids(changes)

    def named(item, key, wanted, what):
        for one in item.get(key) or []:
            if one not in wanted:
                found.append("%s.%s: %s is no %s" % (item["id"], key, one, what))

    for item in claims:
        if item.get("status") not in STATUS:
            found.append("%s: `%s` is no status" % (item["id"], item.get("status")))
        if not item.get("refuted_by"):
            found.append("%s does not say what would refute it" % item["id"])
        named(item, "rests_on", claim_ids, "claim or premise")
        for one in item.get("was") or []:
            if not one.get("said") or one.get("because") not in evidence_ids:
                found.append("%s.was: what it said and the evidence that changed it" % item["id"])
    for item in evidence:
        if item.get("kind") not in KINDS:
            found.append("%s: `%s` is no kind of evidence" % (item["id"], item.get("kind")))
        if not item.get("bears_on"):
            found.append("%s bears on nothing" % item["id"])
        for one in item.get("bears_on") or []:
            if one["id"] not in claim_ids:
                found.append("%s bears on %s, which is no claim or premise" % (item["id"], one["id"]))
            if one["says"] not in SAYS:
                found.append("%s: `%s` is no answer" % (item["id"], one["says"]))
        named(item, "answered_by", change_ids, "change")
    for item in changes:
        if item.get("status") not in DONE:
            found.append("%s: `%s` is no status" % (item["id"], item.get("status")))
        named(item, "because", evidence_ids, "evidence")
        if not item.get("because"):
            found.append("%s: nothing says why" % item["id"])
        if item.get("status") == "done" and not item.get("shown_by") and not str(item.get("where", "")).startswith("docs/"):
            found.append("%s is done and nothing shows it (`shown_by`)" % item["id"])
    for item in evidence + changes:
        for where in [item.get("where")] + list(item.get("shown_by") or []):
            wrong = place_problem(where, root) if where else "it names no place"
            if wrong:
                found.append("%s: %s" % (item["id"], wrong))

    for item in claims:
        said = [(e, one["says"]) for e in evidence for one in e.get("bears_on") or [] if one["id"] == item["id"]]
        against = [e for e, says in said if says == "refutes"]
        reworded = {one.get("because") for one in item.get("was") or []}
        for e in against:
            if not e.get("answered_by") and e["id"] not in reworded:
                found.append("%s speaks against %s and nothing answers it" % (e["id"], item["id"]))
        undone = [c for e in against for c in e.get("answered_by") or [] if known.get(c, {}).get("status") != "done"]
        if item["status"] == "open" and undone:
            found.append("%s is called open, and evidence against it is not worked in yet (%s)" % (item["id"], ", ".join(sorted(set(undone)))))
        if item["status"] == "reworked" and not undone:
            found.append("%s is called reworked, and every change for it is done" % item["id"])
        if item["status"] == "supported":
            if not any(says == "supports" and e["kind"] in ("test", "experiment") for e, says in said):
                found.append("%s is called supported and no test or experiment speaks for it" % item["id"])
            for e in against:
                for change in e.get("answered_by") or []:
                    if known.get(change, {}).get("status") != "done":
                        found.append("%s is called supported while %s, the answer to %s, is not done" % (item["id"], change, e["id"]))
            for one in item.get("rests_on") or []:
                if known.get(one, {}).get("status") == "refuted":
                    found.append("%s is called supported and rests on %s, which is refuted" % (item["id"], one))
        if item["status"] == "refuted" and not against:
            found.append("%s is called refuted and no evidence speaks against it" % item["id"])
    return found


def tables(ledger):
    out = ["", "### 主张与前提", "", "| 编号 | 说的是 | 现在 | 什么会推翻它 | 靠着 |", "| --- | --- | --- | --- | --- |"]
    for item in ledger["claims"]:
        was = "".join("（原来写的是“%s”，因 %s 改）" % (one["said"], one["because"]) for one in item.get("was") or [])
        out.append("| %s | %s%s | **%s** | %s | %s |" % (item["id"], item["says"], was, STATUS[item["status"]], item["refuted_by"], "、".join(item.get("rests_on") or []) or "—"))
    out += ["", "### 构造给出的证据", "", "| 编号 | 日期 | 哪一种 | 看到了什么 | 对哪一条说了什么 | 因此改了 |", "| --- | --- | --- | --- | --- | --- |"]
    for item in ledger["evidence"]:
        bears = "、".join("%s %s" % (SAYS[one["says"]], one["id"]) for one in item["bears_on"])
        out.append("| %s | %s | %s | %s | %s | %s |" % (item["id"], item["date"], KINDS[item["kind"]], item["what"], bears, "、".join(item.get("answered_by") or []) or "—"))
    out += ["", "### 论证要求的改动", "", "| 编号 | 改什么 | 因为 | 到哪一步 | 怎样看得出来 |", "| --- | --- | --- | --- | --- |"]
    for item in ledger["changes"]:
        shown = "、".join("`%s`" % one for one in item.get("shown_by") or []) or "—"
        out.append("| %s | %s | %s | %s | %s |" % (item["id"], item["what"], "、".join(item["because"]), DONE[item["status"]], shown))
    return "\n".join(out + [""])


def page_with(page, ledger):
    before, _, rest = page.partition(BEGIN)
    _, _, after = rest.partition(END)
    return before + BEGIN + "\n" + tables(ledger) + "\n" + END + after


def main(arguments, root=ROOT):
    if arguments not in (["check"], ["write"]):
        print(__doc__)
        return 2
    with open(os.path.join(root, LEDGER), encoding="utf-8") as file:
        ledger = yaml.safe_load(file)
    path = os.path.join(root, PAGE)
    with open(path, encoding="utf-8") as file:
        page = file.read()
    found = problems(ledger, root)
    if arguments == ["write"] and not found:
        with open(path, "w", encoding="utf-8") as file:
            file.write(page_with(page, ledger))
        print("%s written" % PAGE)
        return 0
    if BEGIN not in page or END not in page:
        found.append("%s has no place for the tables" % PAGE)
    elif not found and page_with(page, ledger) != page:
        found.append("%s is not what the ledger says: run `python3 tools/method/ledger.py write`" % PAGE)
    for one in found:
        print("ledger: %s" % one)
    if not found:
        counts = {}
        for item in ledger["claims"]:
            counts[item["status"]] = counts.get(item["status"], 0) + 1
        print("ledger: ok (%d claims and premises: %s; %d pieces of evidence, %d changes)" % (
            len(ledger["claims"]), ", ".join("%d %s" % (n, s) for s, n in sorted(counts.items())), len(ledger["evidence"]), len(ledger["changes"])))
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
