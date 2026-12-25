#!/usr/bin/env python3
"""Name every file under a directory that contains the bytes given on
standard input.

    printf %s "$needle" | find_bytes.py <directory>

The names go to standard output, one a line. The exit code is 0 when every
file was looked at to its end, whatever was found, and 3 when one could not
be read; standard error says which.

Of a large file only what it holds is read, not the holes between: a disk
image is many gigabytes of nothing, and a search that goes by lines takes all
of it for one line. Bytes of a hole read as zero, so a needle without zeros is
in none. Where the holes are is asked after the file was flushed, because a
file system may count what it has not written yet as a hole.
Links are not followed, and what is not a plain file is left out. A file that
goes away while this runs is not there to be looked at.
"""

import errno
import os
import stat
import sys

BLOCK = 8 * 1024 * 1024
LARGE = 64 * 1024 * 1024


def pieces(descriptor, size):
    """The parts of a file that hold something, as (start, end); an end of
    None is wherever the file ends."""
    seek_data = getattr(os, "SEEK_DATA", None)
    seek_hole = getattr(os, "SEEK_HOLE", None)
    if size < LARGE or seek_data is None or seek_hole is None:
        yield 0, None
        return
    os.fsync(descriptor)
    at = 0
    while at < size:
        try:
            start = os.lseek(descriptor, at, seek_data)
        except OSError as error:
            if error.errno == errno.ENXIO:
                return  # nothing but a hole up to the end
            yield at, None  # a file system that cannot say
            return
        end = os.lseek(descriptor, start, seek_hole)
        if end <= start:
            yield start, None
            return
        yield start, end
        at = end


def holds(path, needle):
    before = len(needle) - 1
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        status = os.fstat(descriptor)
        if not stat.S_ISREG(status.st_mode):
            return False
        # The end of what was read last, and where that was: a needle may lie
        # across two blocks, or two parts with no hole between them.
        tail, reached = b"", 0
        for start, end in pieces(descriptor, status.st_size):
            if start != reached:
                tail = b""
            at = os.lseek(descriptor, start, os.SEEK_SET)
            while end is None or at < end:
                block = os.read(descriptor, BLOCK if end is None else min(BLOCK, end - at))
                if not block:
                    break
                at += len(block)
                if needle in block or needle in tail + block[:before]:
                    return True
                if before:
                    tail = (block if len(block) >= before else tail + block)[-before:]
            reached = at
        return False
    finally:
        os.close(descriptor)


def main():
    if len(sys.argv) != 2:
        print("usage: find_bytes.py <directory>  (the bytes on standard input)", file=sys.stderr)
        return 2
    root = sys.argv[1]
    needle = sys.stdin.buffer.read()
    if not needle or b"\0" in needle:
        print("find_bytes: needs bytes to look for, without a zero among them", file=sys.stderr)
        return 2
    if not os.path.isdir(root):
        print("find_bytes: not a directory: " + root, file=sys.stderr)
        return 2
    unread = []

    def cannot_list(error):
        if error.errno != errno.ENOENT:
            unread.append("%s: %s" % (error.filename, error.strerror))

    for directory, _, names in os.walk(root, onerror=cannot_list):
        for name in sorted(names):
            path = os.path.join(directory, name)
            try:
                if not stat.S_ISREG(os.lstat(path).st_mode):
                    continue
                if holds(path, needle):
                    print(path)
            except OSError as error:
                if error.errno != errno.ENOENT:
                    unread.append("%s: %s" % (path, error.strerror))
    for one in unread:
        print("find_bytes: cannot read " + one, file=sys.stderr)
    return 3 if unread else 0


if __name__ == "__main__":
    sys.exit(main())
