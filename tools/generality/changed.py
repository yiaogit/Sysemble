#!/usr/bin/env python3
"""Run a command on the system at $ROOT and say what it changed there.

    ROOT=<root> changed.py <command>...

One line for each place: what is new, gone, or another kind, mode, owner, link
or content than before. Whoever made the mistake says what he did; this says
what is on the disk. A `chmod 4755` with a `chown` behind it leaves nothing:
the kernel takes the mark away again, and nobody would notice that there is no
mistake to be noticed. Ends as the command does, and with 3 where that ended
well and nothing is otherwise. The time at which something was changed, alone,
is no change.
"""
import os
import stat
import subprocess
import sys

MOST = 200


def kind(mode):
    for name, is_one in (("file", stat.S_ISREG), ("directory", stat.S_ISDIR), ("link", stat.S_ISLNK), ("device", stat.S_ISCHR),
                         ("disk", stat.S_ISBLK), ("pipe", stat.S_ISFIFO), ("socket", stat.S_ISSOCK)):
        if is_one(mode):
            return name
    return "thing"


def marks(path):
    """Capabilities and access lists."""
    try:
        return sorted((name, os.getxattr(path, name, follow_symlinks=False)) for name in os.listxattr(path, follow_symlinks=False))
    except OSError:
        return []


def listed(root):
    found = {}
    for top, directories, files in os.walk(root, onerror=lambda error: sys.exit("changed: %s" % error)):
        for name in [""] + files + [one for one in directories if os.path.islink(os.path.join(top, one))]:
            path = os.path.join(top, name) if name else top
            one = os.lstat(path)
            is_file = stat.S_ISREG(one.st_mode)
            found[path[len(root):] or "/"] = {
                "kind": kind(one.st_mode),
                "mode": "%04o" % stat.S_IMODE(one.st_mode) if not stat.S_ISLNK(one.st_mode) else "",
                "owner": "%d:%d" % (one.st_uid, one.st_gid),
                "link": os.readlink(path) if stat.S_ISLNK(one.st_mode) else "",
                "device": one.st_rdev,
                "marks": marks(path),
                "content": (one.st_size, one.st_mtime_ns) if is_file else None,
            }
    return found


def said(path, before, after):
    if before is None:
        more = " to %s" % after["link"] if after["link"] else " of %d bytes" % after["content"][0] if after["content"] else ""
        return "%s: new, a %s%s, %s, of %s" % (path, after["kind"], more, after["mode"] or "-", after["owner"])
    if after is None:
        return "%s: gone, a %s" % (path, before["kind"])
    words = ["%s %s, was %s" % (what, after[what] or "-", before[what] or "-") for what in ("kind", "mode", "owner", "link") if before[what] != after[what]]
    words += ["another %s" % what for what in ("device", "marks") if before[what] != after[what]]
    if before["content"] != after["content"] and before["kind"] == after["kind"]:
        words.append("other content (%d bytes, was %d)" % (after["content"][0], before["content"][0]))
    return "%s: %s" % (path, "; ".join(words))


def main():
    root = os.path.realpath(os.environ.get("ROOT") or "")
    if len(sys.argv) < 2 or not os.environ.get("ROOT") or root == "/":
        sys.exit(__doc__)
    before = listed(root)
    ended = subprocess.run(sys.argv[1:], check=False).returncode
    after = listed(root)
    changed = [path for path in sorted(set(before) | set(after)) if before.get(path) != after.get(path)]
    sys.stdout.flush()
    for path in changed[:MOST]:
        print("changed: " + said(path, before.get(path), after.get(path)))
    if len(changed) > MOST:
        print("changed: and %d more" % (len(changed) - MOST))
    if ended == 0 and not changed:
        print("changed: nothing")
        sys.exit(3)
    sys.exit(ended if ended >= 0 else 128 - ended)


if __name__ == "__main__":
    main()
