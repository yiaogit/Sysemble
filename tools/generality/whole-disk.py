#!/usr/bin/env python3
"""A whole disk out of a system that somebody built as directories, so that the
reader machine can look at it as at any other disk.

    sudo python3 -I tools/generality/whole-disk.py <product directory> <disk.raw> [--as-it-is]

The directory has `root/`, a `part-<number>/` for every other partition with
files, and `disk.json`: the kind of table, which partition the root is, and of
each partition its number, file system, size, names and UUIDs. A partition
without a file system stays empty. Owners, rights, capabilities, device files
and links are kept.

The sizes are only as large as the files need, because no rule asks for a size;
with --as-it-is they are those of `disk.json`, in a file with holes. There is no
boot code: the disk is there to be looked at, not to be started.

Needs sfdisk, and of mkfs.ext4, mksquashfs, mkfs.vfat with mcopy, and mkfs.btrfs
those that the system uses.
"""
import json
import math
import os
import subprocess
import sys
import tempfile

MIB = 1 << 20
LINUX, EFI, DATA = "0FC63DAF-8483-4772-8E79-3D69D8477DE4", "C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"


def run(*command, **more):
    done = subprocess.run([str(word) for word in command], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, **more)
    if done.returncode:
        sys.exit("whole-disk: `%s` failed: %s" % (" ".join(str(word) for word in command)[:200], done.stdout.strip()[-600:]))
    return done.stdout


def needs(tree):
    """How many MiB the files of a tree take, and how many there are."""
    total = count = 0
    for top, directories, files in os.walk(tree):
        count += len(directories) + len(files)
        for name in files:
            try:
                total += math.ceil(os.lstat(os.path.join(top, name)).st_size / 4096) * 4096
            except OSError:
                pass
    return math.ceil(total / MIB), count


def file_system(part, tree, image, size):
    """Makes `image`, of `size` MiB at most, with the files of `tree` in it."""
    kind, label, uuid = part["filesystem"], part.get("label") or "", part.get("uuid") or ""
    if kind == "squashfs":
        run("mksquashfs", tree, image, "-noappend", "-no-progress", "-quiet", "-xattrs")
        return
    with open(image, "wb") as file:
        file.truncate(size * MIB)
    if kind in ("ext2", "ext3", "ext4"):
        # What a file system keeps of its own is not one of the system's files.
        run("mkfs." + kind, "-q", "-F", "-m", "0", "-d", tree, *(["-L", label] if label else []), *(["-U", uuid] if uuid else []), image)
    elif kind in ("vfat", "msdos"):
        number = uuid.replace("-", "")
        run("mkfs.vfat", *(["-n", label] if label else []), *(["-i", number] if len(number) == 8 else []), image)
        for name in sorted(os.listdir(tree)):
            run("mcopy", "-s", "-Q", "-i", image, os.path.join(tree, name), "::/", env={**os.environ, "MTOOLS_SKIP_CHECK": "1"})
    elif kind == "btrfs":
        run("mkfs.btrfs", "-q", "-f", "--rootdir", tree, *(["-L", label] if label else []), *(["-U", uuid] if uuid else []), image)
    else:
        sys.exit("whole-disk: partition %s has `%s`, and this does not make one" % (part["number"], kind))


def main():
    words = [word for word in sys.argv[1:] if word != "--as-it-is"]
    if len(words) != 2 or os.geteuid() != 0:
        sys.exit(__doc__)
    product, out = words
    as_it_is = "--as-it-is" in sys.argv[1:]
    with open(os.path.join(product, "disk.json"), encoding="utf-8") as file:
        disk = json.load(file)
    parts = sorted(disk["partitions"], key=lambda part: part["number"])
    gpt = disk["table"] == "gpt"
    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(out))) as work:
        at, lines, made = 1, [], []
        if gpt:
            lines += ["label: gpt"]
        else:
            lines += ["label: dos"]
            number = (parts[0].get("partuuid") or "").split("-")[0]
            lines += ["label-id: 0x" + number] if len(number) == 8 else []
        for part in parts:
            tree = os.path.join(product, "root" if part["number"] == disk["root"] else "part-%d" % part["number"])
            own, image = max(1, math.ceil((part.get("bytes") or MIB) / MIB)), None
            size = own if as_it_is else 1
            if part["filesystem"]:
                empty = os.path.join(work, "empty")
                if not os.path.isdir(tree):
                    os.makedirs(empty, exist_ok=True)
                    tree = empty
                large, count = needs(tree)
                least = {"vfat": 40, "msdos": 16, "btrfs": 256}.get(part["filesystem"], 16)
                size = own if as_it_is else max(least, int(large * 1.3) + count // 2000 + 24)
                image = os.path.join(work, "part-%d" % part["number"])
                file_system(part, tree, image, size)
                size = max(size if part["filesystem"] != "squashfs" or as_it_is else 1, math.ceil(os.path.getsize(image) / MIB))
            fat = part["filesystem"] in ("vfat", "msdos")
            efi = fat and image and os.path.isdir(tree) and any(name.lower() in ("efi", "loader") for name in os.listdir(tree))
            line = ["%d:" % part["number"] if gpt else "", "start=%dMiB" % at, "size=%dMiB" % size]
            line += ["type=" + ((EFI if efi else DATA if fat else LINUX) if gpt else ("c" if fat else "83"))]
            if gpt:
                line += ['uuid="%s"' % part["partuuid"]] if part.get("partuuid") else []
                line += ['name="%s"' % part["partlabel"]] if part.get("partlabel") else []
            lines.append((line[0] + " " if line[0] else "") + ", ".join(line[1:]))
            made.append((at, image))
            at += size
        with open(out, "wb") as file:
            file.truncate((at + 1) * MIB)
        run("sfdisk", "--quiet", out, input="\n".join(lines) + "\n")
        for start, image in made:
            if image:
                run("dd", "if=" + image, "of=" + out, "bs=1M", "seek=%d" % start, "conv=notrunc,sparse", "status=none")
    print("whole-disk: %d partitions, %d MiB" % (len(parts), at + 1))


if __name__ == "__main__":
    main()
