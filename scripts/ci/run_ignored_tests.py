#!/usr/bin/env python3
"""Runs ignored tests from a built test binary and fails unless every one ran.

  run_ignored_tests.py BINARY --filter TEXT [--shard INDEX/TOTAL]
  run_ignored_tests.py BINARY --filter TEXT --only NAME...
  run_ignored_tests.py --self-test

The binary itself lists the tests, so every shard splits the same list and a
new test always lands in one. INDEX counts from 0 (strategy.job-index).
"""

import argparse
import re
import subprocess
import sys

# Measured seconds on the macOS runner. Only the balance depends on them: a
# test that is not listed counts as DEFAULT_SECONDS.
SECONDS = {
    "real_app_automation_compresses_then_deletes_a_studio_recording": 9,
    "real_app_automation_keeps_the_recording_when_the_copy_is_not_safe": 9,
    "real_app_automation_preset_is_saved_before_the_next_action": 8,
    "real_app_automation_quit_mid_rule_keeps_the_recording": 15,
    "real_app_automation_runs_for_every_screenshot": 5,
    "real_app_automation_upload_rules_finish_before_cleanup": 16,
    "real_app_camera_only_instant_recording_uploads_once_and_verifies": 0,
    "real_app_camera_only_upload_deleted_during_retry_is_not_recreated": 0,
    "real_app_cancelled_start_deletes_its_video": 19,
    "real_app_crashes_never_delete_a_recording_with_media": 63,
    "real_app_display_sleep_ends_the_recording_with_its_media": 43,
    "real_app_instant_outcome_decides_whether_main_window_returns": 22,
    "real_app_instant_recording_uploads_and_verifies": 9,
    "real_app_instant_recording_with_camera_uploads_and_verifies": 0,
    "real_app_instant_upload_replaced_on_the_web_stops_quietly": 9,
    "real_app_overlay_actions_copy_share_retry_export_and_edit": 12,
    "real_app_pipeline_failure_stops_and_keeps_its_media": 21,
    "real_app_post_deletion_behaviour_decides_whether_main_window_returns": 18,
    "real_app_recorded_window_closing_ends_the_recording_with_its_media": 31,
    "real_app_recording_start_behaviour_minimises_or_hides_main_window": 16,
    "real_app_recovered_recording_uploads": 45,
    "real_app_start_cue_waits_for_a_slow_server_video": 9,
    "real_app_studio_overlay_keeps_the_main_window_hidden": 8,
}
DEFAULT_SECONDS = 20
# Shard 0 also runs the recorder's stream tests (instant-reliability.yml).
FIRST_SHARD_SECONDS = 23


def short(test):
    return test.rsplit("::", 1)[-1]


def seconds(test):
    return SECONDS.get(short(test), DEFAULT_SECONDS)


def split(tests, total):
    """Longest first, each to the shard with the least to do."""
    shards = [[] for _ in range(total)]
    load = [FIRST_SHARD_SECONDS if total > 1 else 0] + [0] * (total - 1)
    for test in sorted(tests, key=lambda t: (-seconds(t), t)):
        index = load.index(min(load))
        shards[index].append(test)
        load[index] += seconds(test)
    return [sorted(shard) for shard in shards]


def choose(listed, shard=None, only=None):
    if not listed:
        raise SystemExit("the filter matches no ignored test")
    if only:
        found = {short(test): test for test in listed}
        missing = [name for name in only if name not in found]
        if missing:
            raise SystemExit(f"no such ignored test: {', '.join(missing)}")
        return [found[name] for name in only]
    if shard:
        index, total = (int(part) for part in shard.split("/"))
        if not 0 <= index < total:
            raise SystemExit(f"bad shard {shard}")
        shards = split(listed, total)
        assert sorted(sum(shards, [])) == sorted(listed)
        if not shards[index]:
            raise SystemExit(f"shard {shard} has nothing to run")
        return shards[index]
    return listed


def passed(output):
    """Passed tests of a run that failed none, or -1."""
    results = re.findall(r"^test result: (\w+)\. (\d+) passed; (\d+) failed;", output, re.M)
    if len(results) != 1 or results[0][0] != "ok" or results[0][2] != "0":
        return -1
    return int(results[0][1])


def self_test():
    names = [f"upload::real_app_tests::{name}" for name in SECONDS] + ["upload::real_app_tests::real_app_new"]
    for total in range(1, 7):
        shards = [choose(names, shard=f"{index}/{total}") for index in range(total)]
        assert sorted(sum(shards, [])) == sorted(names), total
    assert choose(names, only=["real_app_new"]) == [names[-1]]
    for bad in ({"only": ["real_app_gone"]}, {"shard": "3/3"}):
        try:
            choose(names, **bad)
        except SystemExit:
            continue
        raise AssertionError(bad)
    assert passed("x\ntest result: ok. 3 passed; 0 failed; 0 ignored;") == 3
    assert passed("test result: FAILED. 3 passed; 1 failed; 0 ignored;") == -1
    assert passed("") == -1
    print("ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary", nargs="?")
    parser.add_argument("--filter")
    parser.add_argument("--shard")
    parser.add_argument("--only", nargs="+")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.binary or not args.filter:
        parser.error("BINARY and --filter are required")
    listing = subprocess.run(
        [args.binary, args.filter, "--ignored", "--list"], check=True, stdout=subprocess.PIPE, text=True
    ).stdout
    listed = [line[: -len(": test")] for line in listing.splitlines() if line.endswith(": test")]
    tests = choose(listed, args.shard, args.only)
    where = f" in shard {args.shard}" if args.shard else ""
    print(f"{len(listed)} tests listed, {len(tests)} to run{where}:", flush=True)
    for test in tests:
        print(f"  {test}", flush=True)
    run = subprocess.Popen(
        [args.binary, "--ignored", "--exact", "--test-threads=1", "--nocapture", *tests],
        stdout=subprocess.PIPE,
        text=True,
        errors="replace",
    )
    output = []
    for line in run.stdout:
        sys.stdout.write(line)
        sys.stdout.flush()
        output.append(line)
    code = run.wait()
    count = passed("".join(output))
    if code or count != len(tests):
        print(f"::error::{max(count, 0)} of {len(tests)} tests passed (exit code {code})")
        return code or 1
    print(f"All {count} tests ran and passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
