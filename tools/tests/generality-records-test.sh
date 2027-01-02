#!/usr/bin/env bash
# Test of tools/generality/from-records.py on a made-up list of records.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
exec python3 - "$here/../generality/from-records.py" <<'PY'
import json, os, subprocess, sys, tempfile

program = sys.argv[1]
place = tempfile.mkdtemp(prefix="sysemble-records-")
passed = failed = 0


def expect(what, ok, more=""):
    global passed, failed
    passed, failed = passed + bool(ok), failed + (not ok)
    print("%s %s%s" % ("PASS" if ok else "FAIL", what, "" if ok else ": %s" % (more,)))


def run(*arguments):
    ended = subprocess.run([sys.executable, "-I", program, *arguments], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    return ended.returncode, ended.stdout


def record(name, kinds, state="PUBLISHED", adp=(), **more):
    year, number = name.split("-")[1:]
    path = os.path.join(place, "list", "cves", year, number[:-3] + "xxx", name + ".json")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    of = lambda those: [{"descriptions": [{"cweId": kind, "description": kind + " words"}]} for kind in those]
    with open(path, "w", encoding="utf-8") as file:
        json.dump({"cveMetadata": {"cveId": name, "state": state}, "containers": {
            "cna": {"descriptions": [{"lang": "es", "value": "Otra"}, {"lang": "en", "value": "What  happened to %s\nthere." % name}], "problemTypes": of(kinds),
                    "affected": [{"vendor": "V", "product": "P"}], "references": [{"url": "https://example.org/" + name}], **more},
            "adp": [{"problemTypes": of(adp)}]}}, file)


for number in range(1000, 1050):
    record("CVE-2020-%d" % number, ["CWE-732"])
record("CVE-2014-1000", ["CWE-732"])
record("CVE-2021-1000", ["CWE-79"])
record("CVE-2021-1001", ["CWE-79"], adp=["CWE-798"])
record("CVE-2021-1002", ["CWE-732"], state="REJECTED")
record("CVE-2021-1003", [])
record("CVE-2021-1004", ["CWE-7320"])
git = ["git", "-C", os.path.join(place, "list"), "-c", "user.name=t", "-c", "user.email=t@example.org"]
subprocess.run(["git", "init", "-q", os.path.join(place, "list")], check=True)
subprocess.run(git + ["add", "."], check=True)
subprocess.run(git + ["commit", "-q", "-m", "list"], check=True)
records = os.path.join(place, "records.jsonl")
code, said = run("index", os.path.join(place, "list"), records)
kept = [json.loads(line) for line in open(records, encoding="utf-8")]
names = {one["id"] for one in kept}
expect("those of the kinds are kept, whoever filed them so", code == 0 and len(kept) == 51 and "CVE-2021-1001" in names, said)
expect("old ones, others, taken back ones and like-sounding ones are not", not names & {"CVE-2014-1000", "CVE-2021-1000", "CVE-2021-1002", "CVE-2021-1003", "CVE-2021-1004"}, names)
expect("how many there were is said", "55 records since 2015" not in said and "54 records since 2015, 53 filed under a weakness, 51 kept" in said, said)
expect("and of which day the list is", "the list as of " in said.splitlines()[-1], said)
expect("it says in English what happened, and where to read it", kept[0]["says"].startswith("What happened to CVE-") and kept[0]["see"][0].startswith("https://"), kept[0])
out = os.path.join(place, "out.json")
load = lambda: [one["id"] for one in json.load(open(out, encoding="utf-8"))]
run("draw", records, "a" * 40, "vega", out, "20")
first = load()
run("draw", records, "a" * 40, "vega", out, "20")
expect("the same tree and system draw the same", load() == first and len(first) == 20)
run("draw", records, "a" * 40, "azud", out, "20")
expect("another system draws others", load() != first)
run("draw", records, "b" * 40, "vega", out, "20")
expect("and so does another tree", load() != first)
run("draw", records, "a" * 40, "vega", out)
expect("no more than there are", len(load()) == 51)
expect("a number is wanted", run("draw", records, "a", "vega", out, "many")[0] == 1)
print("records: %d passed, %d failed" % (passed, failed))
sys.exit(1 if failed else 0)
PY
