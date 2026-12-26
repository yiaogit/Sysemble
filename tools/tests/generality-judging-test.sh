#!/usr/bin/env bash
# Test of tools/generality/judging.py on made-up findings.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
exec python3 - "$here/../generality/judging.py" <<'PY'
import json, os, shutil, subprocess, sys, tempfile

program = sys.argv[1]
place = tempfile.mkdtemp(prefix="sysemble-judging-")
passed = failed = 0


def expect(what, ok, more=""):
    global passed, failed
    passed, failed = passed + bool(ok), failed + (not ok)
    print("%s %s%s" % ("PASS" if ok else "FAIL", what, "" if ok else ": %s" % (more,)))


def run(*arguments):
    ended = subprocess.run([sys.executable, "-I", program, *arguments], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    return ended.returncode, ended.stdout


def read(name):
    with open(os.path.join(place, "debian", name), encoding="utf-8") as file:
        return json.load(file)


def write(name, value):
    with open(os.path.join(place, "debian", name), "w", encoding="utf-8") as file:
        json.dump(value, file)


def system(found, files=300):
    keep = os.path.join(place, "debian")
    os.makedirs(keep, exist_ok=True)
    for name in os.listdir(keep):
        path = os.path.join(keep, name)
        shutil.rmtree(path) if os.path.isdir(path) else os.remove(path)
    with open(os.path.join(keep, "findings.jsonl"), "w", encoding="utf-8") as file:
        file.writelines(json.dumps(one) + "\n" for one in found)
    with open(os.path.join(keep, "files.txt"), "w", encoding="utf-8") as file:
        file.writelines("/usr/share/fine/%d\n" % n for n in range(files))
        file.write("/usr/bad/below/x\n/usr/lib/open3\n")
    return keep


big = [{"rule": "big", "what": "/usr/lib/open%d" % n, "why": "open"} for n in range(400)]
small = [{"rule": "small", "what": "/usr/bad/", "why": "strange", "below": 7}]
table = [{"rule": "table", "row": "CONFIG_%d" % n, "what": "CONFIG_%d" % n, "why": "off"} for n in range(9)]

keep = system(big + small + table)
code, said = run("draw", keep)
key, asked = read("key.json"), read("to-judge.json")
rules = lambda kind: [asked[n - 1]["rule"] for n in key[kind]]
expect("76 of many are drawn", code == 0 and len(key["counted"]) == 76 and key["findings"] == 410, said)
expect("a rule that was not drawn is looked at besides, five at most",
       all((rule in rules("counted")) != (rule in rules("besides")) for rule in ("small", "table")) and rules("besides").count("table") <= 5, key)
expect("eight are made up, of files where nothing was found", len(key["made_up"]) == 8 and all(asked[n - 1]["what"].startswith("/usr/share/fine/") for n in key["made_up"]))
expect("the judges are not told which", all(set(one) == {"n", "rule", "row", "asks_for", "what", "why", "below"} for one in asked)
       and [one["n"] for one in asked] == list(range(1, len(asked) + 1)) and min(key["made_up"]) <= len(asked) - 8, key["made_up"])
before = asked
run("draw", keep)
expect("the same findings give the same sample", read("to-judge.json") == before)

# With a list of all files a made up one lies beside a real one, and is of its kind.
keep = system([{"rule": "programs", "what": "/usr/bin/open%d" % n, "why": "open"} for n in range(9)] + [{"rule": "mounts", "what": "/tmp", "why": "without nosuid"}])
os.mkdir(os.path.join(keep, "others"))
with open(os.path.join(keep, "others", "tree.txt"), "w", encoding="utf-8") as file:
    file.writelines("-rwxr-xr-x 1 0:0 9 /usr/bin/open%d\n" % n for n in range(9))
    file.writelines("-rwxr-xr-x 1 0:0 9 /usr/bin/fine %d\n" % n for n in range(5))
    file.writelines("-rw-r--r-- 1 0:0 9 /usr/bin/%d.txt\n-rwxr-xr-x 1 0:0 9 /usr/share/tool%d\nlrwxrwxrwx 1 0:0 9 /usr/bin/link%d -> x\n" % (n, n, n) for n in range(40))
run("draw", keep)
key, asked = read("key.json"), read("to-judge.json")
fakes = [asked[n - 1]["what"] for n in key["made_up"]]
expect("a made up one lies beside a real one and is of its kind, as long as there are such",
       len(fakes) == 8 and sum(fake.startswith("/usr/bin/fine ") for fake in fakes) == 5 and not any("link" in fake for fake in fakes), fakes)
expect("no file is said to be mounted badly", all(asked[n - 1]["rule"] == "programs" for n in key["made_up"]), [asked[n - 1] for n in key["made_up"]])

keep = system(small + table)
run("draw", keep)
key = read("key.json")
expect("of few all are judged", len(key["counted"]) == 10 and key["besides"] == [])
asked = read("to-judge.json")
fine = [{"n": one["n"], "judged": "wrong" if one["n"] in key["made_up"] else "true", "why": "seen"} for one in asked]
write("judge-1.json", fine)
code, said = run("join", keep)
expect("one judge is not enough", code != 0 and "it takes judge-1.json and judge-2.json" in said, said)
write("judge-2.json", fine[:-1])
code, said = run("join", keep)
expect("everything has to be judged", code != 0 and "says nothing of [%d]" % len(asked) in said, said)
other = [dict(one) for one in fine]
first = key["counted"][0]
other[first - 1]["judged"] = "on_purpose"
other[key["made_up"][0] - 1]["judged"] = "true"
write("judge-2.json", other)
code, said = run("join", keep)
expect("where two differ a third decides", code != 0 and "judge-3.json has to say who is right" in said, said)
write("judge-3.json", [{"n": first, "judged": "not_meant", "why": "looked again"}, {"n": key["made_up"][0], "judged": "wrong", "why": "nothing there"}])
code, said = run("join", keep)
judged = read("judged.json")
expect("the made up ones do not count", code == 0 and len(judged) == 10 and all(one["counted"] for one in judged), said)
expect("the third one's word stands", [one["judged"] for one in judged if not one["agreed"]] == ["not_meant"], judged)
expect("how many each saw through is said", "judge 1 saw through 8 of the 8" in said and "judge 2 saw through 7 of the 8" in said and "differed on 2 of 18" in said, said)
write("judge-2.json", [dict(one, why="") for one in fine])
code, said = run("join", keep)
expect("an answer without a reason is none", code != 0 and "no reason" in said, said)

keep = system(big + [{"rule": "big", "not_listed": 12}])
code, said = run("draw", keep)
expect("from a list that was cut nothing is drawn", code != 0 and "not every finding of big" in said, said)
keep = system([])
code, said = run("draw", keep)
expect("a system without findings has nothing to judge", code == 0 and read("to-judge.json") == [], said)
# What the start made is read by the same two, and one of them is enough.
keep = system(small)
write("to-read.json", [{"n": 1, "what": "files: /a"}, {"n": 2, "what": "files: /b"}])
fine = [{"n": n, "judged": "fine", "why": "seen"} for n in (1, 2)]
write("read-1.json", fine)
code, said = run("read", keep)
expect("one who read it is not enough", code != 0 and "it takes read-1.json and read-2.json" in said, said)
write("read-2.json", [fine[0], {"n": 2, "judged": "wrong", "why": "it opens the door"}])
code, said = run("read", keep)
expect("one who says wrong is enough", code == 0 and "2 read, 1 wrong" in said and [one["judged"] for one in read("read.json")] == ["fine", "wrong"]
       and read("read.json")[1]["why"] == "it opens the door", said)
write("read-2.json", [{"n": 1, "judged": "true", "why": "x"}, fine[1]])
expect("there are two answers and no other", run("read", keep)[0] != 0)

# The same for the rules that said there is nothing they are about.
keep = system(small)
rules = [{"id": "small", "outcome": "fail"}, {"id": "ssh", "outcome": "not_applicable", "note": "no server"}, {"id": "fstab", "outcome": "not_applicable"}]
write("declared.json", {"data": {"result": {"report": {"rules": rules}}}})
run("draw", keep)
expect("those are written down to be looked at", [(one["n"], one["rule"], one["says"]) for one in read("to-absent.json")] == [(1, "ssh", "no server"), (2, "fstab", None)], read("to-absent.json"))
both = [{"n": 1, "judged": "true", "why": "none"}, {"n": 2, "judged": "true", "why": "none"}]
write("absent-1.json", both)
write("absent-2.json", [{"n": 1, "judged": "wrong", "why": "/opt/sshd"}, both[1]])
code, said = run("absent", keep)
expect("one who found such a thing is enough", code == 0 and "2 absent, 1 wrong" in said
       and [(one["rule"], one["judged"], one["why"]) for one in read("absent.json")] == [("ssh", "wrong", "/opt/sshd"), ("fstab", "true", "none")], said)
print("\nSUMMARY %d passed, %d failed" % (passed, failed))
sys.exit(1 if failed else 0)
PY
