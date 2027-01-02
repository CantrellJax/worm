#!/usr/bin/env python3
"""Splits the engine-verify cases of one platform over its CI jobs by their
measured time (scripts/verify/shard-weights.tsv).

  shards.py plan --platform P --tier T --suites a,b --shards N
      Prints "<shard><TAB><case id or glob>" lines for every known case.
      cap_verify_expect::case_selected reads them (CAP_VERIFY_SHARD_PLAN). A
      case without a line (new, or too short to list) goes to the shard its id
      hashes to, so every case runs in exactly one shard, listed or not.
  shards.py show --platform P --tier T --suites a,b [--shards N]
      The expected test time of each shard.
  shards.py weights RUN_DIR... > scripts/verify/shard-weights.tsv
      Measures again. Each RUN_DIR holds one green run's verify-report-*
      artifacts (`gh run download RUN -p 'verify-report-*' -D RUN_DIR`); the
      median over the runs is kept. Pass FAST and FULL runs together.
  shards.py test
      Self-test.

Old weights only make the shards less even; they never change what runs.
"""

import argparse
import collections
import glob
import json
import os
import statistics
import sys
import xml.etree.ElementTree as ET

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
WEIGHTS = os.path.join(ROOT, "scripts", "verify", "shard-weights.tsv")
LANES = ["macos", "macos-vt", "linux", "windows"]
TIERS = ["full", "fast"]
# Cases under this many seconds everywhere are summed per test in a `*` row
# and spread by the hash of their id.
LISTED_SECS = 1.0

# Tests .config/nextest.toml runs with the whole machine to themselves.
ALONE = {"crash:crash_safety", "playback:realtime_loop"}
ALONE_MACOS_BINARIES = {"playback", "seek"}
# Tests that share the machine: seconds of test per second of clock, measured
# on the runners in suites.json.
PARALLEL = {"macos": 2.6, "macos-vt": 2.5, "linux": 3.8, "windows": 6.1}
# Cases that read a fixture recorded in real time, and the seconds one shard
# spends recording it first (prepare_recorded_fixtures in
# crates/verify/tests/export.rs, which names these groups). Each group stays
# on one shard, new cases included.
GROUPS = [
    (("export/rec-studio/*", "playback/rec-studio/*"), 13.0),
    (("export/instant*",), 48.0),
]
# The guard sentinels run in this shard too (engine-verify-os.yml).
FIRST_SHARD_SECS = {"linux": 32.0}
# A case that writes no report record, timed by its test.
UNREPORTED = {
    "export:camera_blur_exports_twice_in_one_process": "export/multi-segment/camera-blur-twice",
}


def load_suites():
    with open(os.path.join(ROOT, "scripts", "verify", "suites.json"), encoding="utf-8") as f:
        return {s["name"]: s for s in json.load(f)["suites"]}


def load_weights(path=WEIGHTS):
    """{(platform, tier): {(test, case): seconds}}"""
    out = collections.defaultdict(dict)
    with open(path, encoding="utf-8") as f:
        columns = f.readline().rstrip("\n").split("\t")[2:]
        for line in f:
            case, test, *values = line.rstrip("\n").split("\t")
            for column, value in zip(columns, values):
                if value:
                    platform, tier = column.rsplit("-", 1)
                    out[platform, tier][test, case] = float(value)
    return out


def alone(platform, test):
    return test in ALONE or (
        platform.startswith("macos") and test.split(":")[0] in ALONE_MACOS_BINARIES
    )


def group_of(case):
    return next(
        (i for i, (globs, _) in enumerate(GROUPS) if any(case.startswith(g[:-1]) for g in globs)),
        None,
    )


class Shard:
    """One job's test time: tests that run alone one after another, then the
    others side by side. The cases of one test always run in sequence."""

    def __init__(self, platform, fixed):
        self.parallel = PARALLEL[platform]
        self.solo = fixed
        self.shared = 0.0
        self.tests = collections.Counter()

    def seconds(self, solo=0.0, tests=None):
        tests = tests or {}
        longest = max([self.tests[t] + s for t, s in tests.items()] + list(self.tests.values()) + [0.0])
        return self.solo + solo + max((self.shared + sum(tests.values())) / self.parallel, longest)

    def add(self, solo, tests):
        self.solo += solo
        self.shared += sum(tests.values())
        self.tests.update(tests)


def pack(weights, platform, tier, suites, count):
    """({case id or glob: shard}, [seconds per shard]): longest first, each on
    the shard it leaves the shortest."""
    prefixes = tuple(s["cases"]["prefix"] for s in suites if s.get("cases"))
    shards = [Shard(platform, FIRST_SHARD_SECS.get(platform, 0.0) if i == 0 else 0.0) for i in range(count)]
    items = {}
    for index, (globs, secs) in enumerate(GROUPS):
        if any(g.startswith(prefixes) for g in globs):
            items[index] = ([g for g in globs if g.startswith(prefixes)], [secs, collections.Counter()])
    for (test, case), secs in sorted(weights.get((platform, tier), {}).items()):
        if not case.startswith(prefixes):
            continue
        if case.endswith("*"):
            for shard in shards:
                if alone(platform, test):
                    shard.add(secs / count, {})
                else:
                    shard.add(0.0, {test: secs / count})
            continue
        group = group_of(case)
        key = case if group is None else group
        _, cost = items.setdefault(key, ([case], [0.0, collections.Counter()]))
        if alone(platform, test):
            cost[0] += secs
        else:
            cost[1][test] += secs

    def length(item):
        solo, tests = item[1][1]
        return solo + max([sum(tests.values()) / PARALLEL[platform]] + list(tests.values()))

    plan = {}
    for _, (names, (solo, tests)) in sorted(items.items(), key=lambda i: (-length(i), str(i[0]))):
        best = min(range(count), key=lambda i: (shards[i].seconds(solo, tests), shards[i].seconds(), i))
        shards[best].add(solo, tests)
        for name in names:
            plan[name] = best + 1
    return plan, [s.seconds() for s in shards]


def shard_count(weights, platform, tier, suites, limit, target):
    """The fewest shards expected to finish within `target` seconds, at most
    `limit`. A suite nobody has timed yet gets them all."""
    known = [case for _, case in weights.get((platform, tier), {})]
    for suite in suites:
        cases = suite.get("cases")
        if cases and not any(case.startswith(cases["prefix"]) for case in known):
            return limit
    for count in range(1, limit):
        if max(pack(weights, platform, tier, suites, count)[1]) <= target:
            return count
    return limit


def report_cases(directory):
    """{case: (test or None, seconds)} of a report; a retry's times replace
    those of the stalled attempt before it."""
    out = {}
    for attempt in (directory, os.path.join(directory, "retry")):
        # Windows reuses process ids, and both files are named after one: a
        # log of several processes names no test, and a case must start with
        # its test binary's name.
        tests = collections.defaultdict(set)
        for path in glob.glob(os.path.join(attempt, "sentinel-*.log")):
            with open(path, encoding="utf-8") as f:
                headers = [json.loads(line) for line in f if line.startswith('{"args"')]
            for header in headers:
                name = next((a for a in header["args"] if not a.startswith("-")), None)
                tests[header["pid"]].add(f"{header['exe'].rsplit('-', 1)[0]}:{name}")
        for path in glob.glob(os.path.join(attempt, "*.jsonl")):
            names = tests[int(os.path.basename(path)[: -len(".jsonl")].rsplit("-", 1)[1])]
            with open(path, encoding="utf-8") as f:
                records = [json.loads(line) for line in f]
            for record in records:
                case = record.get("case")
                if case:
                    test = next(iter(names)) if len(names) == 1 else ""
                    known = test.split(":")[0] == case.split("/")[0]
                    out[case] = (test if known else None, record.get("seconds") or 0.0)
    junit = os.path.join(directory, "junit.xml")
    for node in ET.parse(junit).getroot().iter("testcase") if os.path.exists(junit) else []:
        test = f"{node.get('classname', '').split('::')[-1]}:{node.get('name')}"
        if test in UNREPORTED:
            # Every shard starts the test; only the one that runs the case
            # takes longer than starting the process does.
            out[UNREPORTED[test]] = (test, float(node.get("time") or 0.0))
    return out


def cmd_weights(args):
    samples = collections.defaultdict(lambda: collections.defaultdict(list))
    owners = collections.defaultdict(collections.Counter)
    for run in args.runs:
        best = {}
        for directory in glob.glob(os.path.join(run, "verify-report-*")):
            platform, tier, _ = os.path.basename(directory)[len("verify-report-"):].rsplit("-", 2)
            for case, (test, secs) in report_cases(directory).items():
                key = (case, f"{platform}-{tier}")
                best[key] = max(best.get(key, 0.0), secs)
                if test:
                    owners[case][test] += 1
        for (case, column), secs in best.items():
            samples[case][column].append(secs)
    columns = [f"{p}-{t}" for p in LANES for t in TIERS]
    prefixes = [s["cases"]["prefix"] for s in load_suites().values() if s.get("cases")]
    rows = collections.defaultdict(lambda: collections.defaultdict(float))
    for case, seconds in samples.items():
        medians = {column: statistics.median(values) for column, values in seconds.items()}
        test = max(sorted(owners[case]), key=owners[case].get, default="/".join(case.split("/")[:2]))
        if max(medians.values()) < LISTED_SECS and group_of(case) is None:
            case = next((p for p in prefixes if case.startswith(p)), case.split("/")[0] + "/") + "*"
        for column, secs in medians.items():
            rows[case, test][column] += secs
    print("\t".join(["case", "test"] + columns))
    for (case, test), row in sorted(rows.items()):
        # Zero is kept: it says the suite was timed (shard_count).
        print("\t".join([case, test] + [f"{row[c]:.1f}".removesuffix(".0") if c in row else "" for c in columns]))


def chosen(args):
    suites = load_suites()
    return [suites[name] for name in args.suites.split(",") if name]


def cmd_plan(args):
    plan, _ = pack(load_weights(), args.platform, args.tier, chosen(args), args.shards)
    for name, shard in sorted(plan.items()):
        print(f"{shard}\t{name}")


def cmd_show(args):
    weights, suites = load_weights(), chosen(args)
    for count in [args.shards] if args.shards else range(1, 13):
        _, seconds = pack(weights, args.platform, args.tier, suites, count)
        print(f"{count:2d} shards: longest {max(seconds):4.0f} s  [{' '.join(f'{s:.0f}' for s in seconds)}]")


def cmd_test(_args):
    failed = 0

    def check(ok, what):
        nonlocal failed
        failed += not ok
        print(f"{'ok ' if ok else 'BAD'} {what}")

    suites = load_suites()
    weights = load_weights()
    for platform in LANES:
        names = ["export", "audio"] if platform == "macos-vt" else list(suites)
        for tier in TIERS:
            chosen_suites = [suites[n] for n in names]
            for count in (1, 2, 5, 9):
                plan, seconds = pack(weights, platform, tier, chosen_suites, count)
                check(
                    plan == pack(weights, platform, tier, chosen_suites[::-1], count)[0]
                    and set(plan.values()) <= set(range(1, count + 1))
                    and len(seconds) == count,
                    f"{platform} {tier}: {len(plan)} entries over {count} shards, longest {max(seconds):.0f} s",
                )
                homes = {plan[g] for g in GROUPS[0][0] if g in plan}
                check(len(homes) == 1 and "export/instant*" in plan, f"{platform} {tier}: recorded groups stay whole")
    times = {("seek:a", "seek/a"): 100.0, ("seek:b", "seek/b"): 90.0, ("seek:c", "seek/c"): 10.0}
    fake = {("macos", "full"): times, ("linux", "full"): times}
    plan, seconds = pack(fake, "macos", "full", [suites["seek"]], 2)
    check(seconds == [100.0, 100.0], f"tests that run alone add up: {plan}, {seconds}")
    fake["linux", "full"] = {("seek:a", "seek/a"): 200.0, **{k: v for k, v in times.items() if k[1] != "seek/a"}}
    plan, seconds = pack(fake, "linux", "full", [suites["seek"]], 2)
    check(max(seconds) == 200.0, f"tests that share the machine overlap: {plan}, {seconds}")
    for names, target, expected in [
        (["seek"], 1000.0, 1),
        (["seek"], 100.0, 2),
        (["seek"], 50.0, 6),
        (["seek", "crash"], 1000.0, 6),
    ]:
        got = shard_count(fake, "macos", "full", [suites[n] for n in names], 6, target)
        check(got == expected, f"{names} within {target:.0f} s: {got} of at most 6 shards (expected {expected})")
    prefixes = tuple(s["cases"]["prefix"] for s in suites.values() if s.get("cases"))
    lost = {case for row in weights.values() for _, case in row if not case.startswith(prefixes)}
    check(not lost, f"every weight belongs to a suite: {sorted(lost)}")
    with open(os.path.join(ROOT, "crates", "verify", "tests", "export.rs"), encoding="utf-8") as f:
        source = f.read()
    check(all(f'shard_runs_group("{globs[0]}")' in source for globs, _ in GROUPS), "export.rs records the same groups")
    sys.exit(1 if failed else 0)


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(newline="\n")
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    for name, func in [("plan", cmd_plan), ("show", cmd_show)]:
        p = sub.add_parser(name)
        p.add_argument("--platform", choices=LANES, required=True)
        p.add_argument("--tier", choices=TIERS, required=True)
        p.add_argument("--suites", required=True)
        p.add_argument("--shards", type=int, required=name == "plan")
        p.set_defaults(func=func)
    p = sub.add_parser("weights")
    p.add_argument("runs", nargs="+")
    p.set_defaults(func=cmd_weights)
    sub.add_parser("test").set_defaults(func=cmd_test)
    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
