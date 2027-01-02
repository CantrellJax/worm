#!/usr/bin/env python3
"""Lets cargo reuse cached builds of unchanged workspace crates in CI.

Cargo decides whether a workspace crate is fresh by comparing the mtimes of
its source files with its last build. A fresh checkout gives every file the
current time, so every workspace crate would rebuild even when the Rust cache
holds an up-to-date build.

  mtime.py record <manifest>   after a build: record the git blob id of every
                               tracked file (stored inside the cached target),
                               and for every build of a workspace crate in the
                               cached target the blob ids it was built from
  mtime.py apply <manifest>    before building: drop every cached build of a
                               workspace crate whose sources differ from the
                               ones it was built from, then give files whose
                               blob id matches the manifest, and directories
                               that hold no others, an old fixed mtime, so
                               cargo sees them as unchanged; every other file
                               keeps the checkout time and its crate
                               rebuilds. With no manifest and no cached
                               build (cold build) every file gets the fixed
                               time; a cached build without a manifest is not
                               trusted, and every file gets the current time.

Only content equality is trusted, never commit times, so a stale build cannot
be reused for changed code.

The manifest alone only describes the builds the last run made. The cached
target also keeps builds of the same crate with other features, made on
earlier days from older sources, and the fixed mtime makes those look fresh
too: a run that needs one of them would link a stale crate. So each build
(one .fingerprint directory) carries its own sources in the ledger beside the
manifest: a build made by this run (fingerprint written after the start
marker apply leaves) is recorded with the current blob ids, any other keeps
its earlier entry, and a build without an entry is never trusted. An entry
also names the directories the build saw, so a file added there later counts
as a difference. Vendored crates are recorded like workspace members.
"""

import json
import os
import posixpath
import re
import shutil
import subprocess
import sys
import zlib

OLD = 946684800  # 2000-01-01
SPREAD = 10 * 365 * 24 * 3600
LEDGER = "verify-unit-sources.json"
MARKER = "verify-build-start"


def blobs():
    out = subprocess.run(
        ["git", "ls-files", "-s", "-z"], check=True, capture_output=True
    ).stdout.decode("utf-8", "surrogateescape")
    entries = {}
    for item in out.split("\0"):
        if not item:
            continue
        meta, path = item.split("\t", 1)
        entries[path] = meta.split()[1]
    # The index ids only describe the files when the work tree matches it.
    dirty = subprocess.run(
        ["git", "diff", "--name-only", "-z"], check=True, capture_output=True
    ).stdout.decode("utf-8", "surrogateescape")
    for path in filter(None, dirty.split("\0")):
        entries[path] = "dirty"
    return entries


def rel(path, roots):
    """Repo-relative '/' path, or None outside the repo. rustc writes the
    paths of workspace crates relative to the workspace root (the cwd)."""
    path = os.path.normpath(os.path.join(os.getcwd(), path))
    folded = os.path.normcase(path)
    for root in roots:
        if folded.startswith(root):
            return path[len(root):].replace(os.sep, "/")
    return None


def path_packages(current):
    """{name: directory} of every package Cargo.lock has no registry or git
    source for: the workspace members and the vendored crates."""
    if not os.path.exists("Cargo.lock"):
        return {}
    names = set()
    with open("Cargo.lock", encoding="utf-8") as f:
        for block in f.read().split("[[package]]")[1:]:
            if not re.search(r"^source = ", block, re.M):
                names.add(re.search(r'^name = "(.+)"', block, re.M).group(1))
    packages = {}
    for path in current:
        if posixpath.basename(path) != "Cargo.toml" or not os.path.isfile(path):
            continue
        with open(path, encoding="utf-8") as f:
            package = re.search(r"^\[package\]\s*$(.*?)(?=^\[|\Z)", f.read(), re.M | re.S)
        name = package and re.search(r'^name\s*=\s*"(.+?)"', package.group(1), re.M)
        if name and name.group(1) in names:
            packages[name.group(1)] = posixpath.dirname(path)
    missing = names - packages.keys()
    if missing:
        sys.exit(f"no tracked Cargo.toml for {', '.join(sorted(missing))}")
    return packages


def path_units(target, current):
    """(fingerprint dir name, package dir) of every build of a path package."""
    packages = path_packages(current)
    roots = {os.path.normcase(os.path.join(r, "")) for r in (os.getcwd(), os.path.realpath(os.getcwd()))}
    fingerprints = os.path.join(target, ".fingerprint")
    units = []
    for name in sorted(os.listdir(fingerprints)) if os.path.isdir(fingerprints) else []:
        match = re.fullmatch(r"(.+)-([0-9a-f]{16})", name)
        if match and match.group(1) in packages:
            units.append((name, packages[match.group(1)]))
    return units, roots


def under(directory, current):
    prefix = directory.rstrip("/") + "/" if directory else ""
    return {p for p in current if p == directory or p.startswith(prefix)}


def sources(target, unit, package_dir, dep_index, current, roots):
    """Tracked files a build depends on: its package plus what rustc and the
    build script reported (files outside the package, include_str! etc.)."""
    watched = {package_dir}
    files = set()
    dep_files = list(dep_index.get(unit.rsplit("-", 1)[1], ()))
    build = os.path.join(target, "build", unit)
    if os.path.isdir(build):
        dep_files += [os.path.join(build, f) for f in os.listdir(build) if f.endswith(".d")]
    for dep_file in dep_files:
        with open(dep_file, encoding="utf-8", errors="surrogateescape") as f:
            for token in re.split(r"(?<!\\)\s+", f.read()):
                path = rel(token.replace("\\ ", " ").rstrip(":"), roots) if token else None
                if path in current:
                    files.add(path)
    output = os.path.join(build, "output")
    if os.path.isfile(output):
        with open(output, encoding="utf-8", errors="surrogateescape") as f:
            for line in f:
                match = re.match(r"cargo::?rerun-if-changed=(.+)", line.strip())
                if not match:
                    continue
                path = rel(os.path.join(package_dir, match.group(1)), roots)
                if path is not None:
                    watched.add(path)
    for directory in watched:
        files |= under(directory, current)
    return {"watched": sorted(watched), "files": {path: current[path] for path in sorted(files)}}


def stale(entry, current):
    if entry is None or "watched" not in entry:
        return True
    files = entry["files"]
    return any(b == "dirty" or current.get(p) != b for p, b in files.items()) or any(
        under(directory, current) - files.keys() for directory in entry["watched"]
    )


def newest(directory):
    return max((e.stat().st_mtime_ns for e in os.scandir(directory)), default=0)


def record_units(target, current):
    ledger_path = os.path.join(target, LEDGER)
    marker = os.path.join(target, MARKER)
    start = os.stat(marker).st_mtime_ns if os.path.exists(marker) else None
    old = {}
    if os.path.exists(ledger_path):
        with open(ledger_path, encoding="utf-8") as f:
            old = json.load(f)
    units, roots = path_units(target, current)
    # rustc's dep-info of a build: deps/<crate>-<hash>.d, hash as in .fingerprint.
    dep_index = {}
    deps = os.path.join(target, "deps")
    for name in os.listdir(deps) if os.path.isdir(deps) else []:
        if name.endswith(".d"):
            dep_index.setdefault(name[:-2].rsplit("-", 1)[-1], []).append(os.path.join(deps, name))
    ledger = {}
    built = 0
    for unit, package_dir in units:
        if start is not None and newest(os.path.join(target, ".fingerprint", unit)) >= start:
            ledger[unit] = sources(target, unit, package_dir, dep_index, current, roots)
            built += 1
        elif unit in old:
            ledger[unit] = old[unit]
    with open(ledger_path, "w", encoding="utf-8") as f:
        json.dump(ledger, f, separators=(",", ":"), sort_keys=True)
    print(f"recorded the sources of {len(ledger)} workspace crate builds ({built} built by this run)")


def drop_stale_units(target, current):
    ledger_path = os.path.join(target, LEDGER)
    ledger = {}
    if os.path.exists(ledger_path):
        with open(ledger_path, encoding="utf-8") as f:
            ledger = json.load(f)
    else:
        print(f"no {LEDGER} beside the cached build: rebuilding every workspace crate")
    units, _ = path_units(target, current)
    dropped = 0
    for unit, _ in units:
        if stale(ledger.get(unit), current):
            shutil.rmtree(os.path.join(target, ".fingerprint", unit))
            dropped += 1
    print(f"{len(units) - dropped} cached workspace crate builds kept, {dropped} not built from these sources dropped")


def mark_start(target):
    os.makedirs(target, exist_ok=True)
    with open(os.path.join(target, MARKER), "w", encoding="utf-8"):
        pass


def parents(paths):
    found = set()
    for path in paths:
        while (path := posixpath.dirname(path)) and path not in found:
            found.add(path)
    return found


def set_old(path):
    # Each path gets a time of its own. For a build script without
    # rerun-if-changed, cargo records the name of the newest file in the
    # package. Among equal times that is whichever the directory lists first,
    # which differs between checkouts.
    time = OLD + zlib.crc32(path.encode("utf-8", "surrogateescape")) % SPREAD
    os.utime(path, (time, time))


def main():
    if len(sys.argv) != 3 or sys.argv[1] not in ("record", "apply"):
        sys.exit(__doc__)
    command, manifest = sys.argv[1], sys.argv[2]
    target = os.path.dirname(os.path.abspath(manifest))
    current = blobs()
    if command == "record":
        os.makedirs(target, exist_ok=True)
        with open(manifest, "w", encoding="utf-8", errors="surrogateescape") as f:
            for path, blob in sorted(current.items()):
                f.write(f"{blob} {path}\n")
        print(f"recorded {len(current)} files in {manifest}")
        record_units(target, current)
        return
    saved = None
    if os.path.exists(manifest):
        saved = {}
        with open(manifest, encoding="utf-8", errors="surrogateescape") as f:
            for line in f:
                blob, _, path = line.rstrip("\n").partition(" ")
                saved[path] = blob
        drop_stale_units(target, current)
    elif os.path.isdir(target) and os.listdir(target):
        # A cached build saved without a manifest: nothing says which sources
        # it was built from, and the fixed time would make cargo reuse all of
        # it. Every file gets the current time, so every crate rebuilds.
        print(f"no manifest at {manifest} beside a cached build: rebuilding every crate")
        for path in current:
            if os.path.isfile(path) and not os.path.islink(path):
                os.utime(path, None)
        mark_start(target)
        return
    else:
        # Cold build: give every file the fixed time too. Build scripts
        # without rerun-if-changed fingerprint the newest mtime of their
        # package by equality, so the build that gets cached must see the
        # same times the next run will set.
        print(f"no manifest at {manifest}: cold build, normalising every file")
    same, changed = set(), set()
    for path, blob in current.items():
        if not os.path.isfile(path) or os.path.islink(path):
            continue
        unchanged = blob != "dirty" and (saved is None or saved.get(path) == blob)
        (same if unchanged else changed).add(path)
    # rerun-if-changed on a directory also reads the directory's own time.
    for path in same | (parents(same) - parents(changed)):
        set_old(path)
    print(f"{len(same)} files unchanged since the cached build, {len(changed)} changed or new")
    mark_start(target)


if __name__ == "__main__":
    main()
