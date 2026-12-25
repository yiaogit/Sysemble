#!/usr/bin/env python3
"""Write a 1 MiB disk whose boot sector says one line on the serial port and
halts: a system to judge that needs nothing from anywhere.

usage: serial-disk.py FILE TEXT
"""
import sys

CODE = bytes([
    0xFA, 0xFC,              # cli; cld
    0x31, 0xC0, 0x8E, 0xD8,  # ds = 0
    0xBE, 0x17, 0x7C,        # si = the text, at 0x7c17
    0xBA, 0xF8, 0x03,        # dx = the first serial port
    0xAC,                    # next: al = [si++]
    0x84, 0xC0, 0x74, 0x03,  # nothing left: to the end
    0xEE, 0xEB, 0xF8,        # say it; next
    0xF4, 0xEB, 0xFD,        # end: hlt, for ever
])
text = b"\r\n" + sys.argv[2].encode("ascii") + b"\r\n\0"
sector = (CODE + text).ljust(510, b"\0") + b"\x55\xaa"
if len(sector) != 512:
    sys.exit("the text is too long for a boot sector")
with open(sys.argv[1], "wb") as disk:
    disk.write(sector)
    disk.truncate(1 << 20)
