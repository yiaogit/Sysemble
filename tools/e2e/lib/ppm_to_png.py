#!/usr/bin/env python3
"""Rewrite a binary PPM with 8 bits a colour as a PNG: ppm_to_png.py IN OUT."""

import re
import struct
import sys
import zlib


def main(source, target):
    with open(source, "rb") as handle:
        data = handle.read()
    head = re.match(rb"P6\s+(?:#.*\n\s*)*(\d+)\s+(\d+)\s+255\s", data)
    if not head:
        sys.exit("%s is not a PPM with 8 bits a colour" % source)
    width, height = int(head[1]), int(head[2])
    pixels, line = data[head.end():], width * 3
    if len(pixels) != line * height:
        sys.exit("%s has %d bytes of picture, %dx%d needs %d" % (source, len(pixels), width, height, line * height))

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    rows = b"".join(b"\0" + pixels[at:at + line] for at in range(0, len(pixels), line))
    with open(target, "wb") as handle:
        handle.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
                     + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    main(*sys.argv[1:])
