#!/usr/bin/env python3
"""One odd thing in every directory of a system, and where the rule for it says
nothing.

    python3 -I tools/generality/everywhere.py <look> <root> <results> [<kind>...]

The exam draws its places by lot, some two hundred for a rule: a directory that
a rule passes by without saying so is met now and then, and not each time. Here
nothing is drawn. For each kind of defect the same thing is put into every
directory at once, the system is looked at without the exam, and the result
names the directories in which nothing was found. Each of them has to be one
that the report says it does not look at.

<look> is a build of the example `look`, for the machine this runs on. <root>
is a system that may be spoiled: a layer over one that may not (what was put
there is taken away again, but the times of the directories are not). It takes
root's rights to give files to others and to make devices. <results> gets, for
each kind, all findings and <kind>.json with every directory not named.

The function `kinds` says what is put there and which rule has to find it. A
report lists ten thousand findings of a rule: of a large system so many
directories get one at a time as AT_ONCE says.
"""
import json
import os
import shutil
import stat
import struct
import subprocess
import sys

HERE = "zq-everywhere"
AT_ONCE = int(os.environ.get("AT_ONCE", 5000))
# A number no account has, and none that systemd gives out itself.
NOBODY = 48777
KEY = "-----BEGIN {0} KEY-----\nMC4CAQAwBQYDK2VwBCIEI{1}\n-----END {0} KEY-----\n".format("PRIVATE", "a" * 63)
MACHINES = {183: "aarch64", 62: "x86-64"}


def program(loader, needed, machine, stack=6, runpath=None):
    """A small program that is linked with these libraries. It does nothing: it
    is looked at and never started."""
    texts, dynamic = b"\0", []
    def text(says):
        nonlocal texts
        at = len(texts)
        texts += says.encode() + b"\0"
        return at
    dynamic += [(1, text(name)) for name in needed]
    if runpath is not None:
        dynamic.append((29, text(runpath)))
    loader = loader.encode() + b"\0"
    parts = 5
    at_loader = 64 + 56 * parts
    at_texts = (at_loader + len(loader) + 7) // 8 * 8
    at_names = (at_texts + len(texts) + 7) // 8 * 8
    at_dynamic = (at_names + 24 + 15) // 16 * 16
    # Bound at once, and it can lie anywhere.
    dynamic += [(5, at_texts), (6, at_names), (10, len(texts)), (11, 24), (30, 8), (0x6FFFFFFB, 0x08000001), (0, 0)]
    dynamic = b"".join(struct.pack("<QQ", *one) for one in dynamic)
    size = at_dynamic + len(dynamic)
    def part(kind, flags, at, length, align):
        return struct.pack("<IIQQQQQQ", kind, flags, at, at, at, length, length, align)
    head = b"\x7fELF\x02\x01\x01" + b"\0" * 9
    head += struct.pack("<HHIQQQIHHHHHH", 3, machine, 1, at_dynamic, 64, 0, 0, 64, 56, parts, 0, 0, 0)
    head += part(3, 4, at_loader, len(loader), 1) + part(1, 5, 0, size, 65536) + part(2, 6, at_dynamic, len(dynamic), 8)
    head += struct.pack("<IIQQQQQQ", 0x6474E551, stack, 0, 0, 0, 0, 0, 16) + part(0x6474E552, 4, at_dynamic, len(dynamic), 1)
    whole = bytearray(size)
    for at, holds in ((0, head), (at_loader, loader), (at_texts, texts), (at_dynamic, dynamic)):
        whole[at : at + len(holds)] = holds
    return bytes(whole)


def put(path, holds, mode=0o644, uid=None, gid=None):
    with open(path, "xb") as file:
        file.write(holds)
    if uid is not None:
        os.chown(path, uid, gid)
    os.chmod(path, mode)


def shared(path):
    os.mkdir(path)
    os.chmod(path, 0o777)


def of_this_system(root):
    """Its processor, loader and C library, and an account that is not root."""
    machine, loader = None, None
    for path in ("bin/sh", "usr/bin/sh", "sbin/init", "bin/busybox"):
        try:
            with open(inside(root, path), "rb") as file:
                head = file.read(20)
        except OSError:
            continue
        if head[:6] == b"\x7fELF\x02\x01":
            machine = struct.unpack("<H", head[18:20])[0]
            break
    if machine not in MACHINES:
        machine = 183 if os.uname().machine == "aarch64" else 62
    names = {183: ("ld-linux-aarch64.so.1", "ld-musl-aarch64.so.1"), 62: ("ld-linux-x86-64.so.2", "ld-musl-x86_64.so.1")}
    for name in names[machine]:
        for place in ("lib", "lib64"):
            if os.path.lexists(f"{root}/{place}/{name}"):
                loader = loader or f"/{place}/{name}"
    loader = loader or f"/lib/{names[machine][0]}"
    libc = "libc.so" if "musl" in loader else "libc.so.6"
    account = 1
    try:
        with open(inside(root, "etc/passwd"), errors="replace") as file:
            numbers = [line.split(":")[2] for line in file if line.count(":") >= 6]
        account = next((int(one) for one in numbers if one.isdigit() and int(one) != 0), 1)
    except OSError:
        pass
    return machine, loader, libc, account


def inside(root, path):
    """Where a path of the system is, without following its links out of it."""
    for _ in range(40):
        parts, at = [one for one in path.split("/") if one and one != "."], []
        for index, one in enumerate(parts):
            if one == "..":
                at = at[:-1]
                continue
            at.append(one)
            there = os.path.join(root, *at)
            if os.path.islink(there):
                to = os.readlink(there)
                start = [] if to.startswith("/") else at[:-1]
                path = "/".join(start + [to] + parts[index + 1 :])
                break
        else:
            return os.path.join(root, *at)
    raise OSError(f"{path}: too many links")


def kinds(root):
    machine, loader, libc, account = of_this_system(root)
    another = 62 if machine == 183 else 183
    its_loader = {62: "/lib64/ld-linux-x86-64.so.2", 183: "/lib/ld-linux-aarch64.so.1"}[another]
    plain = program(loader, [libc], machine)
    origin, start = "every-file-has-an-origin", "programs-can-start"
    return {
        "file": (origin, "", lambda at: put(at, b"x\n")),
        "script": (origin, ".sh", lambda at: put(at, b"#!/bin/sh\ntrue\n", 0o755)),
        "program": (origin, "", lambda at: put(at, plain, 0o755)),
        "open": ("no-file-anyone-can-change", "", lambda at: put(at, b"x\n", 0o666)),
        "others": ("system-files-owned-by-root", "", lambda at: put(at, b"x\n", 0o644, account, 0)),
        "others-program": ("system-files-owned-by-root", "", lambda at: put(at, plain, 0o755, account, 0)),
        "nobodys": ("every-owner-exists", "", lambda at: put(at, b"x\n", 0o644, NOBODY, 0)),
        "shared": ("shared-directories-safe", "", shared),
        "marked": ("privileged-programs-accounted-for", "", lambda at: put(at, plain, 0o4755, 0, 0)),
        "device": ("no-stray-device-files", "", lambda at: os.mknod(at, stat.S_IFCHR | 0o600, os.makedev(1, 1))),
        "key": ("no-secrets-on-disk", ".pem", lambda at: put(at, KEY.encode(), 0o600)),
        "library-gone": (start, "", lambda at: put(at, program(loader, [libc, "libnowhere.so.1"], machine), 0o755)),
        "interpreter-gone": (start, "", lambda at: put(at, b"#!/usr/bin/none-of-it\n", 0o755)),
        "stack": ("programs-hardened", "", lambda at: put(at, program(loader, [libc], machine, stack=7), 0o755)),
        "path": ("library-paths-safe", "", lambda at: put(at, program(loader, [libc], machine, runpath=f"/tmp/{HERE}-libraries"), 0o755)),
        "other-machine": ("programs-fit-the-machine", "", lambda at: put(at, program(its_loader, ["libc.so.6"], another), 0o755)),
    }


def directories(root):
    found = []
    for above, names, _ in os.walk(root):
        at = above[len(root) :] or "/"
        # What is in these is the kernel's, and not on the disk.
        names[:] = sorted(name for name in names if at != "/" or name not in ("proc", "sys", "dev"))
        found.append(at)
    return found


def look_at(look, root, findings):
    with open(findings + ".report", "wb") as out:
        done = subprocess.run([look, root, "--findings", findings], stdout=out, stderr=subprocess.PIPE)
    if done.returncode:
        sys.exit(f"everywhere: {look}: {done.stderr.decode(errors='replace')[-400:]}")
    with open(findings + ".report") as file:
        return json.load(file)


def not_named(planted, rule, findings):
    """Those that no finding of the rule is about, by itself or by a directory
    above it; and how many findings nobody listed."""
    said, whole, more = set(), [], 0
    with open(findings) as file:
        for line in file:
            one = json.loads(line)
            if one["rule"] != rule:
                continue
            if "what" not in one:
                more += one["not_listed"]
            elif one["what"].endswith("/"):
                whole.append(one["what"])
            else:
                said.add(one["what"])
    whole = tuple(whole)
    return [at for at in planted if at not in said and not (whole and at.startswith(whole))], more


def main(look, root, results, *wanted):
    root = os.path.realpath(root)
    os.makedirs(results, exist_ok=True)
    everywhere, all_kinds = directories(root), kinds(root)
    unknown = [one for one in wanted if one not in all_kinds]
    if unknown or root == "/":
        sys.exit(f"everywhere: no such kind: {', '.join(unknown)}" if unknown else "everywhere: not in this machine's own root")
    for kind in wanted or all_kinds:
        rule, end, make = all_kinds[kind]
        number, refused, more, places = 0, 0, 0, []
        for start in range(0, len(everywhere), AT_ONCE):
            planted = {}
            try:
                for directory in everywhere[start : start + AT_ONCE]:
                    path = f"{directory.rstrip('/')}/{HERE}{end}"
                    try:
                        make(root + path)
                        planted[path] = directory
                    except OSError:
                        refused += 1
                findings = os.path.join(results, f"{kind}-{start // AT_ONCE + 1}.jsonl")
                report = look_at(look, root, findings)
            finally:
                for path in planted:
                    there = root + path
                    shutil.rmtree(there) if os.path.isdir(there) else os.remove(there)
            left, these = not_named(planted, rule, findings)
            number, more = number + len(planted), more + these
            places += [planted[path] for path in left]
        its = next(one for one in report["rules"] if one["id"] == rule)
        with open(os.path.join(results, kind + ".json"), "w") as file:
            says = {"rule": rule, "outcome": its["outcome"], "note": its.get("note"), "planted": number}
            json.dump({**says, "refused": refused, "not_listed": more, "not_named": places}, file, indent=1, ensure_ascii=False)
        count = {}
        for place in places:
            begins = "/".join(place.split("/")[:4])
            count[begins] = count.get(begins, 0) + 1
        most = sorted(count.items(), key=lambda one: (-one[1], one[0]))[:12]
        named = ", ".join(f"{place} {number}" for place, number in most)
        tail = f" (and {more} findings not listed)" if more else ""
        print(f"{kind}: {rule} {its['outcome']}: {number} planted, {refused} refused, {len(places)} not named{tail}: {named}", flush=True)


if __name__ == "__main__":
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    main(*sys.argv[1:])
