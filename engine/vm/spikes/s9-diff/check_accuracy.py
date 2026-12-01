#!/usr/bin/env python3
"""S9 accuracy check: compare s9diff JSON with the recorded standard answers.

Usage: check_accuracy.py <dir-with-out-json>
The JSON files are produced by running s9diff on the prepared image pairs.
"""

import json
import os
import sys

HERE = sys.argv[1] if len(sys.argv) > 1 else "."
FAILS = []
CHECKS = 0


def load(name):
    with open(os.path.join(HERE, name + ".json"), encoding="utf-8") as f:
        return json.load(f)


def check(label, cond, detail=""):
    global CHECKS
    CHECKS += 1
    if cond:
        print(f"PASS  {label}")
    else:
        print(f"FAIL  {label}  {detail}")
        FAILS.append(label)


def files_by_path(doc):
    return {f["path"]: f for f in doc["changes"]["files"]}


def expect_file_set(doc, expected):
    got = set(files_by_path(doc))
    check(
        f"file set == expected ({len(expected)})",
        got == set(expected),
        f"missing={sorted(set(expected)-got)} extra={sorted(got-set(expected))}",
    )


# ---------------------------------------------------------------- small
d = load("small")
fs = files_by_path(d)
expect_file_set(
    d,
    {
        "/etc/sysemble-test.conf",
        "/etc/debian_version",
        "/etc/ssh/sshd_config",
        "/etc/hostname",
    },
)
check("small: config added", fs["/etc/sysemble-test.conf"]["change"] == "added")
check(
    "small: config content",
    fs["/etc/sysemble-test.conf"]["diff"]["lines"][0]["text"] == "s9 test config",
)
check("small: file deleted", fs["/etc/debian_version"]["change"] == "removed")
check(
    "small: sshd_config content change",
    fs["/etc/ssh/sshd_config"]["content_changed"] is True
    and any(
        l["op"] == "+" and "PermitRootLogin no" in l["text"]
        for l in fs["/etc/ssh/sshd_config"]["diff"]["lines"]
    ),
)
check(
    "small: chmod reported as metadata only",
    fs["/etc/hostname"]["content_changed"] is False
    and fs["/etc/hostname"]["before"]["mode"] == "0644"
    and fs["/etc/hostname"]["after"]["mode"] == "0640",
)
p = d["changes"]["packages"]
check(
    "small: exactly tree package added",
    p["adapter"] == "dpkg"
    and [x["name"] for x in p["added"]] == ["tree"]
    and p["added"][0]["version"] == "2.2.1-1"
    and not p["removed"]
    and not p["upgraded"],
)
tree = p["added"][0]
check(
    "small: tree payload folded, not repeated as files",
    tree["folded_files"] >= 1
    and all("tree" not in x for x in fs)
    and not any(x.startswith("/usr/bin/tree") for x in fs),
)
s = d["changes"]["services"]
check(
    "small: service enabled",
    s["adapter"] == "systemd"
    and s["enabled"] == [{"target": "getty.target", "unit": "getty@tty2.service"}]
    and not s["disabled"],
)
a = d["changes"]["accounts"]
check(
    "small: user and group added",
    [u["name"] for u in a["users_added"]] == ["s9user"]
    and [g["name"] for g in a["groups_added"]] == ["s9user"],
)
check(
    "small: subuid/subgid range reported",
    sorted((r["file"], r["name"], r["to"]) for r in a["id_ranges"])
    == [("subgid", "s9user", "100000:65536"), ("subuid", "s9user", "100000:65536")],
)
check(
    "small: summary counts after folding",
    d["summary"]["files_added"] == 1
    and d["summary"]["files_removed"] == 1
    and d["summary"]["files_modified_content"] == 1
    and d["summary"]["files_modified_metadata_only"] == 1,
)

# ---------------------------------------------------------------- large
d = load("large")
check("large: no file changes left after folding", d["changes"]["files"] == [])
p = d["changes"]["packages"]
check(
    "large: 63 packages added, no removals/upgrades",
    p["status"] == "ok"
    and len(p["added"]) == 63
    and not p["removed"]
    and not p["upgraded"],
    f"added={len(p['added'])} removed={len(p['removed'])} upgraded={len(p['upgraded'])}",
)
check(
    "large: thousands of owned files folded",
    d["summary"]["package_files_folded"] > 9000,
    str(d["summary"]["package_files_folded"]),
)
check(
    "large: no false service/account changes",
    not d["changes"]["services"]["enabled"]
    and not d["changes"]["services"]["disabled"]
    and not d["changes"]["accounts"]["users_added"],
)

# ---------------------------------------------------------------- boot
d = load("boot")
check(
    "boot: default exclusions hide all simulated boot noise",
    d["changes"]["files"] == []
    and not d["changes"]["packages"]["added"]
    and not d["changes"]["services"]["enabled"]
    and not d["changes"]["accounts"]["users_added"],
)
check(
    "boot: exclusion table is the builtin data file",
    d["options"]["exclude_source"] == "<builtin default>"
    and d["options"]["exclude_rules"] >= 30,
    str(d["options"]),
)

# ---------------------------------------------------------------- alpine
d = load("alpine")
fs = files_by_path(d)
p = d["changes"]["packages"]
check(
    "alpine: apk adapter recognised and tree added",
    p["adapter"] == "apk"
    and p["status"] == "ok"
    and [(x["name"], x["version"]) for x in p["added"]] == [("tree", "2.1.1-r0")],
    str(p["added"]),
)
check(
    "alpine: openrc adapter recognised, service enabled",
    d["changes"]["services"]["adapter"] == "openrc"
    and d["changes"]["services"]["enabled"]
    == [{"target": "default", "unit": "s9dummy"}],
    str(d["changes"]["services"]),
)
check(
    "alpine: user added", [u["name"] for u in d["changes"]["accounts"]["users_added"]] == ["s9user"]
)
check(
    "alpine: only hand changes remain as files",
    set(fs) == {"/etc/hostname", "/etc/sysemble-alpine.conf"},
    str(sorted(fs)),
)

# ---------------------------------------------------------------- minimal
d = load("minimal")
fs = files_by_path(d)
check(
    "minimal: package database honestly not recognised",
    d["changes"]["packages"]["status"] == "skipped"
    and "no package database recognised" in d["changes"]["packages"]["detail"],
    str(d["changes"]["packages"]),
)
check(
    "minimal: service manager honestly not recognised",
    d["changes"]["services"]["status"] == "skipped"
    and "no systemd" in d["changes"]["services"]["detail"],
    str(d["changes"]["services"]),
)
check(
    "minimal: only file + account changes",
    set(fs) == {"/etc/sysemble-min.conf", "/root/hello.txt", "/etc/hostname"}
    and [u["name"] for u in d["changes"]["accounts"]["users_added"]] == ["s9user"],
    str(sorted(fs)),
)

# ---------------------------------------------------------------- edge cases
d = load("edge")
fs = files_by_path(d)
check(
    "edge: exact change set",
    set(fs)
    == {
        "/capfile",
        "/fifo",
        "/hard-a",
        "/hard-b",
        "/hidden.txt",
        "/newline\\nname.txt",
        "/nonutf8-\\xff.txt",
        "/socket",
        "/space name.txt",
        "/to-symlink",
        "/touchme.txt",
        "/xattr.txt",
    },
    str(sorted(fs)),
)
h = fs["/hidden.txt"]
check(
    "edge: same size+mtime content change caught via ctime",
    h["content_changed"] is True
    and h["before"]["size"] == h["after"]["size"]
    and (h["before"]["mtime"], h["before"]["mtime_ns"])
    == (h["after"]["mtime"], h["after"]["mtime_ns"])
    and h["trigger"] == "ctime",
    str(h["trigger"]),
)
check(
    "edge: mtime-only change is content-identical",
    fs["/touchme.txt"]["reasons"] == ["mtime"]
    and fs["/touchme.txt"]["content_changed"] is False
    and fs["/touchme.txt"]["sha256_before"] == fs["/touchme.txt"]["sha256_after"],
)
check(
    "edge: file -> symlink type change",
    fs["/to-symlink"]["reasons"] == ["type"]
    and fs["/to-symlink"]["before"]["kind"] == "file"
    and fs["/to-symlink"]["after"]["kind"] == "symlink"
    and fs["/to-symlink"]["after"]["target"] == "/etc/hostname",
)
check(
    "edge: fifo -> char device type change",
    fs["/fifo"]["before"]["kind"] == "fifo"
    and fs["/fifo"]["after"]["kind"] == "char_device"
    and fs["/fifo"]["after"]["rdev"] == "1:5",
)
check(
    "edge: hardlink content change reports both names",
    fs["/hard-a"]["content_changed"] is True
    and fs["/hard-a"]["hardlinks"] == ["/hard-b"]
    and fs["/hard-b"]["change"] == "removed"
    and fs["/hard-b"]["hardlinks"] == ["/hard-a"],
)
check(
    "edge: xattr change",
    "xattr" in fs["/xattr.txt"]["reasons"] and fs["/xattr.txt"]["content_changed"] is False,
)
check(
    "edge: file capability decoded",
    "capability" in fs["/capfile"]["reasons"]
    and fs["/capfile"]["after"]["capabilities"] == "net_raw+e",
)
check(
    "edge: non-UTF-8 name has exact path_hex",
    fs["/nonutf8-\\xff.txt"]["path_hex"] == "2f6e6f6e757466382dff2e747874",
)
check(
    "edge: unix socket removed, device node unchanged",
    fs["/socket"]["change"] == "removed"
    and fs["/socket"]["kind"] == "socket"
    and "/special/zero" not in fs,
)

print()
if FAILS:
    print(f"{len(FAILS)} of {CHECKS} checks FAILED")
    sys.exit(1)
print(f"all {CHECKS} checks passed")
