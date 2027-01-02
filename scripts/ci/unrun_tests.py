#!/usr/bin/env python3
"""Fail when a test file is run by no workflow.

A test file counts as run when a workflow names it outside a paths filter, or
when a row of SUITES covers it and that workflow still holds the row's command.
What runs nowhere is listed in NOT_RUN with the reason.
"""

import re
import subprocess
import sys
from fnmatch import fnmatchcase
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github" / "workflows"

# fnmatch pattern, workflow, command that runs the files it matches
SUITES = [
    ("apps/chrome-extension/src/*", "ci.yml", "bun run --cwd apps/chrome-extension test"),
    ("apps/chrome-extension/e2e/*", "chrome-extension-e2e.yml", "playwright test"),
    ("apps/discord-bot/*", "ci.yml", "bun run --cwd apps/discord-bot test"),
    ("apps/media-server/*", "docker-build-media-server.yml", "scripts/ci/media_server_tests.py"),
    ("apps/render-farm/*", "ci.yml", "bun test apps/render-farm"),
    ("apps/status/tests/*", "status.yml", "bun run --cwd apps/status test"),
    ("apps/web/__tests__/unit/*", "ci.yml", "bun run --cwd apps/web test __tests__/unit"),
    ("apps/web/__tests__/integration/transcribe*", "ci.yml", "__tests__/integration/transcribe"),
    ("apps/web/__tests__/integration/*-database.test.ts", "infra-database.yml", "vitest run __tests__/integration/*-database.test.ts"),
    ("packages/infra-mcp/*", "ci.yml", "bun run --cwd packages/infra-mcp test"),
    ("packages/recorder-core/*", "ci.yml", "bun run --cwd packages/recorder-core test"),
    ("packages/sdk-embed/*", "ci.yml", "bun run --cwd packages/sdk-embed test"),
    ("packages/sdk-recorder/*", "ci.yml", "bun --no-install test packages/sdk-recorder"),
    ("scripts/proof/test_*.py", "proof-baseline.yml", "discover -s tools/scripts/proof -p 'test_*.py'"),
]

NOT_RUN = {
    "apps/web/__tests__/e2e/*": "need a local web server and database, or paid provider keys",
    "apps/web/__tests__/integration/desktop-recording-production-replay.test.ts": "needs a private folder of recordings",
    "scripts/loops/database.test.ts": "needs a database branch that no longer exists",
}

TEST_FILE = re.compile(r"\.(test|spec)\.[cm]?[jt]sx?$|(^|/)test[-_][^/]*\.py$|-test\.sh$")


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout.splitlines()


def main():
    workflows = {p.name: p.read_text() for p in WORKFLOWS.glob("*.yml")}
    # Entries of a paths filter start a job; they do not run a file.
    commands = "\n".join(
        line for text in workflows.values() for line in text.splitlines() if not re.match(r"""\s*(- ["']|#)""", line)
    )
    problems = [
        f"scripts/ci/unrun_tests.py: {name} no longer runs `{command}`"
        for _, name, command in SUITES
        if command not in workflows.get(name, "")
    ]
    excused = set()

    def excuse(path):
        hits = [pattern for pattern in NOT_RUN if fnmatchcase(path, pattern)]
        excused.update(hits)
        return bool(hits)

    files = [path for path in git("ls-files") if TEST_FILE.search(path)]
    for path in files:
        if not (path in commands or any(fnmatchcase(path, pattern) for pattern, _, _ in SUITES) or excuse(path)):
            problems.append(f"{path}: no workflow runs this test file")
    problems += [f"scripts/ci/unrun_tests.py: NOT_RUN matches nothing: {p}" for p in NOT_RUN if p not in excused]

    for problem in problems:
        print(f"::error::{problem}")
    print(f"{len(files)} test files checked, {len(problems)} problems")
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
