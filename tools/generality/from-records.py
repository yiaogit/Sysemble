#!/usr/bin/env python3
"""The mistakes that are about no rule of ours, by lot out of what has happened
to others (docs/plan/generality-test.md, section 8.2). Whoever makes them on
the disks does not choose them: what he thinks of first is what whoever wrote
the rules thought of, too.

    from-records.py index <clone> <records.jsonl>
    from-records.py draw <records.jsonl> <tree> <system> <out.json> [<how many>]

<clone> is one of https://github.com/CVEProject/cvelistV5, the public list of
vulnerabilities; `git clone --depth 1 --no-checkout` is enough. `index` takes
out of it every record since FIRST_YEAR that is filed under a weakness of
KINDS, and says on its last line of which state of the list it is. KINDS are
those that are about how a system is put together and set (who may do what,
what is open, which secrets lie about, what is trusted) and not about an error
inside a program, which nobody puts on a disk with a script; so the general
ones for access and login (CWE-284, 285, 287, 288) are not among them: under
those are mostly web programs that forget to ask. The list was written down
before the first draw and without looking at our rules; none is left out
because we have nothing for it.

`draw` puts all of them in an order by lot (SHA-256 of tree, system and number)
and writes the first ones. He goes through them from the first on. What can be
seen in the files of a disk, and can be done on this system, he does; of each
that he passes by he writes why. So the part that can be seen on a disk at all
is known, too.
"""
import collections
import hashlib
import json
import re
import subprocess
import sys

FIRST_YEAR = 2015
KINDS = {
    "CWE-15": "settings of the system can be changed from outside",
    "CWE-16": "configuration",
    "CWE-250": "runs with more rights than it needs",
    "CWE-256": "a password is stored as it is",
    "CWE-257": "a password is stored so that it can be had back",
    "CWE-258": "an empty password in a configuration file",
    "CWE-259": "a password is written into the program",
    "CWE-260": "a password in a configuration file",
    "CWE-261": "a password is hardly hidden",
    "CWE-266": "rights given to the wrong one",
    "CWE-269": "rights are managed wrongly",
    "CWE-276": "the rights are wrong from the start",
    "CWE-277": "rights that are handed on",
    "CWE-278": "rights that are kept",
    "CWE-279": "rights that are wrong when it is installed",
    "CWE-281": "rights are not kept",
    "CWE-295": "certificates are not looked at",
    "CWE-296": "certificates are followed wrongly",
    "CWE-297": "a certificate for somebody else is taken",
    "CWE-298": "an old certificate is taken",
    "CWE-299": "a certificate that was taken back is taken",
    "CWE-306": "no login for what matters",
    "CWE-311": "what has to be hidden is not",
    "CWE-312": "secrets are stored as they are",
    "CWE-313": "secrets are in a file as they are",
    "CWE-319": "secrets are sent as they are",
    "CWE-321": "a key is written into the program",
    "CWE-326": "encryption that is too weak",
    "CWE-327": "encryption that is broken",
    "CWE-328": "a weak hash",
    "CWE-330": "chance that is not",
    "CWE-331": "too little chance",
    "CWE-345": "what comes is not looked at",
    "CWE-347": "signatures are not looked at",
    "CWE-353": "nothing says whether it was changed",
    "CWE-377": "temporary files that others can take",
    "CWE-378": "temporary files that others can read",
    "CWE-379": "temporary files in a place that others can write to",
    "CWE-426": "a program is looked for where others can put one",
    "CWE-427": "the places where it is looked for can be changed",
    "CWE-459": "what was needed once is left behind",
    "CWE-489": "a way in for those who made it is left",
    "CWE-494": "programs are fetched and not looked at",
    "CWE-506": "something bad was put in",
    "CWE-521": "weak passwords are allowed",
    "CWE-522": "passwords are not protected",
    "CWE-523": "passwords are sent unprotected",
    "CWE-532": "secrets in a log",
    "CWE-538": "secrets in a file that others can have",
    "CWE-540": "secrets in the source",
    "CWE-548": "directories are listed",
    "CWE-552": "files that others can have",
    "CWE-605": "two at one port",
    "CWE-668": "in reach of the wrong ones",
    "CWE-732": "rights of something that matters are wrong",
    "CWE-749": "something dangerous is in reach",
    "CWE-759": "a hash without salt",
    "CWE-760": "a hash with a salt that can be told",
    "CWE-778": "too little is logged",
    "CWE-798": "passwords or keys are written in",
    "CWE-829": "parts from somebody who is not trusted",
    "CWE-912": "something is in it that nobody says",
    "CWE-916": "a hash that is too quick",
    "CWE-921": "secrets stored where nobody controls access",
    "CWE-923": "the other side is not the one it should be",
    "CWE-1104": "parts that nobody looks after",
    "CWE-1188": "not safe as it comes",
    "CWE-1277": "what is built in cannot be renewed",
    "CWE-1327": "listens everywhere",
    "CWE-1328": "can be taken back to an older one",
    "CWE-1329": "a part that cannot be renewed",
    "CWE-1391": "weak passwords are used",
    "CWE-1392": "the passwords it comes with",
    "CWE-1393": "the password it comes with",
    "CWE-1394": "the key it comes with",
    "CWE-1395": "parts that are known to be broken",
}


def lot(*parts):
    return hashlib.sha256("\0".join(map(str, parts)).encode()).hexdigest()


def kinds_of(record):
    """The weaknesses a record is filed under, by whoever published it and by
    those who added to it."""
    found = set()
    for container in [record["containers"].get("cna") or {}] + (record["containers"].get("adp") or []):
        for kind in container.get("problemTypes") or []:
            for one in kind.get("descriptions") or []:
                found.update(re.findall(r"CWE-\d+", "%s %s" % (one.get("cweId") or "", one.get("description") or "")))
    return sorted(found, key=lambda kind: int(kind[4:]))


def short(record):
    cna = record["containers"]["cna"]
    words = [one["value"] for one in cna.get("descriptions") or [] if one.get("lang", "").lower().startswith("en")]
    return {
        "id": record["cveMetadata"]["cveId"],
        "title": cna.get("title") or "",
        "says": " ".join((words or [""])[0].split())[:1500],
        "kinds": kinds_of(record),
        "what": sorted({"%s %s" % (one.get("vendor") or "", one.get("product") or "") for one in cna.get("affected") or []})[:8],
        "see": [one["url"] for one in cna.get("references") or [] if one.get("url")][:6],
    }


def index(clone, out):
    git = ["git", "-C", clone]
    state = subprocess.run(git + ["log", "-1", "--format=%H %cI"], stdout=subprocess.PIPE, text=True, check=True).stdout.strip()
    names = []
    for line in subprocess.run(git + ["ls-tree", "-r", "HEAD", "cves"], stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines():
        about, path = line.split("\t", 1)
        year = re.match(r"cves/(\d{4})/.*/CVE-\d+-\d+\.json$", path)
        if year and int(year.group(1)) >= FIRST_YEAR:
            names.append(about.split()[2])
    reader = subprocess.Popen(git + ["cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    kept, seen = 0, collections.Counter()
    with open(out, "w", encoding="utf-8") as file:
        for name in names:
            reader.stdin.write(name.encode() + b"\n")
            reader.stdin.flush()
            size = int(reader.stdout.readline().split()[2])
            record = json.loads(reader.stdout.read(size + 1))
            if record["cveMetadata"].get("state") != "PUBLISHED":
                continue
            seen["published"] += 1
            kinds = kinds_of(record)
            seen["filed under something"] += bool(kinds)
            if set(kinds) & set(KINDS):
                kept += 1
                file.write(json.dumps(short(record), ensure_ascii=False) + "\n")
    reader.stdin.close()
    reader.wait()
    print("%d records since %d, %d filed under a weakness, %d kept" % (seen["published"], FIRST_YEAR, seen["filed under something"], kept))
    print("the list as of %s" % state)


def draw(records, tree, system, out, many):
    with open(records, encoding="utf-8") as file:
        found = [json.loads(line) for line in file]
    found.sort(key=lambda one: lot(tree, system, one["id"]))
    with open(out, "w", encoding="utf-8") as file:
        json.dump([dict(one, at=at + 1) for at, one in enumerate(found[:many])], file, ensure_ascii=False, indent=1)
        file.write("\n")
    print("%s: the first %d of %d by lot" % (system, min(many, len(found)), len(found)))


if __name__ == "__main__":
    words = sys.argv[1:]
    if len(words) == 3 and words[0] == "index":
        index(*words[1:])
    elif len(words) in (5, 6) and words[0] == "draw" and all(one.isdigit() for one in words[5:]):
        draw(*words[1:5], int(words[5]) if words[5:] else 200)
    else:
        sys.exit(__doc__)
