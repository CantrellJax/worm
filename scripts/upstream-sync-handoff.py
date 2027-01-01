#!/usr/bin/env python3
"""Takes merge.bundle and checks.log, and nothing else, out of the merge job's zip.

usage: python3 -I upstream-sync-handoff.py ZIP DIR

Upstream's code could have written the zip, so no name in it is ever used as a path: each file is
written under a name from LIMITS into DIR, which has to be empty.
"""

import os
import sys
import zipfile

MIB = 1024 * 1024
LIMITS = {"merge.bundle": 32 * MIB, "checks.log": MIB}
METHODS = (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)


def read(archive, entry):
    limit = LIMITS[entry.orig_filename]
    with archive.open(entry) as source:
        content = source.read(limit + 1)
    if len(content) > limit:
        raise ValueError(f"{entry.orig_filename} is over {limit} bytes")
    return content


def take(zip_path, directory):
    if os.listdir(directory):
        raise ValueError("the folder to write to is not empty")
    with zipfile.ZipFile(zip_path) as archive:
        entries = archive.infolist()
        names = [entry.orig_filename for entry in entries]
        if any(name not in LIMITS for name in names):
            raise ValueError("it holds a file nobody asked for")
        if len(set(names)) != len(names):
            raise ValueError("it holds the same name twice")
        if any(entry.compress_type not in METHODS for entry in entries):
            raise ValueError("it is packed in a way this does not read")
        contents = {entry.orig_filename: read(archive, entry) for entry in entries}
    for name, content in contents.items():
        with open(os.path.join(directory, name), "xb") as target:
            target.write(content)


if __name__ == "__main__":
    try:
        take(*sys.argv[1:])
    except Exception as error:
        sys.exit(f"::error::The merge step's files are refused: {ascii(str(error))}")
