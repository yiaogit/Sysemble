#!/usr/bin/env python3
"""A system without what is in its programs: enough to see again what a rule
passed by, and too little to be that system.

    python3 -I tools/generality/skeleton.py <root> <skeleton.tar.xz>

Every name, link, device, owner, right, time, capability and ACL is kept, and
so are settings, scripts and lists. Of a file that a program is in (ELF, or
packed, or with zeros in its beginning) only the first 64 bytes are kept: what
kind it is can be told by them. Files of more than 4 MiB are cut the same way.
Hashes of passwords and private keys stay on the disk: a hash is replaced by
one of as many letters that nobody's password has.
"""
import io
import os
import re
import stat
import sys
import tarfile

START, LARGE = 64, 4 << 20
PACKED = (b"\x1f\x8b", b"\xfd7zXZ", b"\x28\xb5\x2f\xfd", b"BZh", b"PK\x03\x04")
KEY = re.compile(rb"(-----BEGIN [A-Z ]*PRIVATE KEY-----\n).*?(-----END [A-Z ]*PRIVATE KEY-----)", re.S)
HASH = re.compile(rb"^([^:\n]*:)(\$[^:\n]+|[A-Za-z0-9./_]{13,})(?=:|$)", re.M)


def kept(path, name, size):
    """What of a file goes into the skeleton."""
    with open(path, "rb") as file:
        if size > LARGE:
            return file.read(START)
        content = file.read()
    if content.startswith(b"\x7fELF") or content.startswith(PACKED) or b"\0" in content[:4096]:
        return content[:START]
    content = KEY.sub(rb"\1KEPT-ON-THE-DISK\n\2", content)
    if re.match(r"(etc|usr/etc)/g?shadow", name):
        content = HASH.sub(lambda one: one[1] + b"$6$" + b"x" * max(13, len(one[2]) - 3), content)
    return content


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    root, out = os.fsencode(sys.argv[1]), sys.argv[2]
    files = cut = 0
    with tarfile.open(out, "w:xz", format=tarfile.PAX_FORMAT) as tar:
        for top, directories, names in os.walk(root):
            directories.sort()
            for entry in sorted(directories + names) if top != root else [b""] + sorted(directories + names):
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
                cut += len(content) < info.size
                info.size = len(content)
                tar.addfile(info, io.BytesIO(content))
    print("skeleton: %d files, of %d only the beginning; %d bytes" % (files, cut, os.path.getsize(out)))


if __name__ == "__main__":
    main()
