#!/usr/bin/env python3
"""A system without what is in its programs: enough to see again what a rule
passed by, and too little to be that system.

    python3 -I tools/generality/skeleton.py <root> <skeleton.tar.xz>

Every name, link, device, owner, right, time, capability and ACL is kept, and
so are settings, scripts, lists and the databases of packages. A program (ELF)
keeps its length and what says how it is loaded: its headers, which libraries
it wants, the names it takes from them and gives. Of all else in it only paths
of the system are left, for some programs are told apart by those; the rest is
zeros. Of other files that are no text, and of texts of more than 4 MiB, there
are the first 64 bytes. Hashes of passwords and private keys stay on the disk:
a hash is replaced by one of as many letters that nobody's password has.
"""
import io
import os
import re
import struct
import sys
import tarfile

START, LARGE, DATABASE = 64, 4 << 20, 64 << 20
KEY = re.compile(rb"(-----BEGIN [A-Z ]*PRIVATE KEY-----\n).*?(-----END [A-Z ]*PRIVATE KEY-----)", re.S)
HASH = re.compile(rb"^([^:\n]*:)(\$[^:\n]+|[A-Za-z0-9./_]{13,})(?=:|$)", re.M)
# What is no text and still no program: lists that the system itself keeps.
LISTS = re.compile(r"etc/ld\.so\.cache$|(usr/)?var/lib/rpm/|usr/(lib/sysimage|share)/rpm/|var/lib/(dpkg|pacman)/|(usr/)?lib/apk/|var/db/pkg/")
NAMES = re.compile(rb"/(?:bin|boot|dev|etc|lib|lib64|proc|run|sbin|sys|usr|var)/[\x21-\x7e]{1,80}|BusyBox v[0-9.]+|upstart|procd|runit")
LOADED, DYNAMIC, INTERPRETER, NOTE = 1, 2, 3, 4
# Parts that say which names there are and of which release: hashes of them,
# notes, and the lists of releases.
SAYS = (5, 6, 7, 11, 0x6ffffff6, 0x6ffffffd, 0x6ffffffe, 0x6fffffff)
# Of a dynamic table: where a table is, and how long.
STRINGS, SYMBOLS, STRINGS_LENGTH = 5, 6, 10


def outline(content):
    """A program of the same length with little but its outline in it."""
    left = bytearray(len(content))

    def keep(at, length):
        end = min(at + length, len(content))
        if 0 <= at < end:
            left[at:end] = content[at:end]

    keep(0, 64)
    if len(content) < 64 or content[4] not in (1, 2) or content[5] not in (1, 2):
        return bytes(left)
    wide, order = content[4] == 2, "<" if content[5] == 1 else ">"
    word, size = ("Q", 8) if wide else ("I", 4)
    try:
        programs, sections = struct.unpack_from(order + word * 2, content, 32 if wide else 28)
        entry, count, its, many, names = struct.unpack_from(order + "5H", content, 54 if wide else 42)
        keep(programs, entry * count)
        keep(sections, its * many)
        if names < many:
            at, length = struct.unpack_from(order + word * 2, content, sections + its * names + (24 if wide else 16))
            keep(at, length)
        for number in range(many):
            at = sections + its * number
            if struct.unpack_from(order + "I", content, at + 4)[0] in SAYS:
                keep(*struct.unpack_from(order + word * 2, content, at + (24 if wide else 16)))
        loaded, dynamic = [], None
        for number in range(count):
            at = programs + entry * number
            kind = struct.unpack_from(order + "I", content, at)[0]
            offset, address = struct.unpack_from(order + word * 2, content, at + size)
            length = struct.unpack_from(order + word, content, at + (32 if wide else 16))[0]
            if kind == LOADED:
                loaded.append((address, offset, length))
            if kind in (INTERPRETER, NOTE, DYNAMIC):
                keep(offset, length)
            if kind == DYNAMIC:
                dynamic = offset, length
        if dynamic:
            table = {}
            for at in range(dynamic[0], min(sum(dynamic), len(content) - 2 * size + 1), 2 * size):
                tag, value = struct.unpack_from(order + word * 2, content, at)
                table.setdefault(tag, value)

            def place(address):
                return next((address - start + offset for start, offset, length in loaded if start <= address < start + length), -1)

            strings = place(table.get(STRINGS, 0))
            keep(strings, table.get(STRINGS_LENGTH, 0))
            symbols = place(table.get(SYMBOLS, 0))
            if 0 <= symbols < strings:
                # The names come right behind the table of them.
                keep(symbols, strings - symbols)
    except struct.error:
        pass
    for name in NAMES.finditer(content):
        keep(name.start(), name.end() - name.start())
    return bytes(left)


def kept(path, name, size):
    """What of a file goes into the skeleton."""
    with open(path, "rb") as file:
        start = file.read(4)
        file.seek(0)
        if start == b"\x7fELF":
            return outline(file.read())
        if LISTS.match(name) and size <= DATABASE:
            return file.read()
        content = file.read(LARGE + 1)
    if len(content) > LARGE or b"\0" in content[:4096] or content.startswith((b"\x1f\x8b", b"\xfd7zXZ", b"\x28\xb5\x2f\xfd", b"BZh", b"PK\x03\x04")):
        return content[:START]
    content = KEY.sub(rb"\1KEPT-ON-THE-DISK\n\2", content)
    if re.match(r"(usr/)?etc/g?shadow", name):
        content = HASH.sub(lambda one: one[1] + b"$6$" + b"x" * max(13, len(one[2]) - 3), content)
    return content


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    root, out = os.fsencode(sys.argv[1]), sys.argv[2]
    files = 0
    with tarfile.open(out, "w:xz", format=tarfile.PAX_FORMAT, preset=3) as tar:
        for top, directories, names in os.walk(root):
            directories.sort()
            for entry in ([b""] if top == root else []) + sorted(directories + names):
                path = os.path.join(top, entry) if entry else root
                name = os.fsdecode(os.path.relpath(path, root))
                info = tar.gettarinfo(os.fsdecode(path), arcname=name)
                # A socket has no place in an archive.
                if info is None:
                    continue
                if not info.issym():
                    for key in os.listxattr(path, follow_symlinks=False):
                        value = os.getxattr(path, key, follow_symlinks=False)
                        info.pax_headers["SCHILY.xattr." + os.fsdecode(key)] = value.decode("utf-8", "surrogateescape")
                if not info.isreg():
                    tar.addfile(info)
                    continue
                files += 1
                content = kept(path, name, info.size)
                info.size = len(content)
                tar.addfile(info, io.BytesIO(content))
    print("skeleton: %d files, %d bytes" % (files, os.path.getsize(out)))


if __name__ == "__main__":
    main()
