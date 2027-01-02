#!/usr/bin/env python3
"""Run every media server test file in a built image.

Each file gets its own container: several stub node modules or process state,
which would leak into whatever Bun loads next, and Bun's file order changes
from run to run. A file that passes no test fails the run, so a skip or a
filter cannot hide one.

  media_server_tests.py IMAGE [--jobs N]
"""

import argparse
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

APP = Path(__file__).resolve().parents[2] / "apps" / "media-server"

# Files that run in another step. Nothing else may be left out.
ELSEWHERE = {
    "src/__tests__/lib/media-transfer.integration.test.ts": "multi-GiB transfers, in the long recording performance step",
}


def run(image, path):
    started = time.monotonic()
    done = subprocess.run(
        ["docker", "run", "--rm", "--network", "none", "--entrypoint", "bun", image, "test", path],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    )
    passed = re.findall(r"^\s*(\d+) pass$", done.stdout, re.M)
    return path, done.returncode, int(passed[-1]) if passed else 0, time.monotonic() - started, done.stdout


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("image")
    parser.add_argument("--jobs", type=int, default=2)
    args = parser.parse_args()

    files = {str(p.relative_to(APP)): p.stat().st_size for p in APP.glob("src/**/*.test.ts")}
    missing = ELSEWHERE.keys() - files.keys()
    if missing or len(files) <= len(ELSEWHERE):
        sys.exit(f"media server tests not found: {sorted(missing) or APP}")
    # Large files are mostly the slow ones, so start with them.
    queue = sorted(files.keys() - ELSEWHERE.keys(), key=lambda path: (-files[path], path))

    failed, total = [], 0
    with ThreadPoolExecutor(args.jobs) as pool:
        for future in as_completed([pool.submit(run, args.image, path) for path in queue]):
            path, code, passed, seconds, output = future.result()
            total += passed
            ok = code == 0 and passed > 0
            print(f"::group::{'ok' if ok else 'FAILED'} {path}: {passed} passed in {seconds:.1f}s")
            print(output, end="" if output.endswith("\n") else "\n")
            print("::endgroup::", flush=True)
            if not ok:
                failed.append(path)
                print(f"::error::{path}: {'exit status ' + str(code) if code else 'ran no tests'}", flush=True)
    print(f"{len(queue)} files, {total} tests passed, {len(failed)} files failed")
    for path, reason in ELSEWHERE.items():
        print(f"not here: {path} ({reason})")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
