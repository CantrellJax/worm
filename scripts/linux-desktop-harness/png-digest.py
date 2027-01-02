#!/usr/bin/env python3
"""Usage: png-digest.py <image.png>

Prints a digest of a PNG's pixel data alone, so two screenshots of the same
screen compare equal: GNOME writes the time into every PNG it saves."""
import hashlib
import struct
import sys

with open(sys.argv[1], "rb") as image:
    data = image.read()
position, digest = 8, hashlib.sha256()
while position < len(data):
    length, kind = struct.unpack(">I4s", data[position : position + 8])
    if kind == b"IDAT":
        digest.update(data[position + 8 : position + 8 + length])
    position += 12 + length
print(digest.hexdigest())
