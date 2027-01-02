#!/usr/bin/env bash
# cargo-test.sh ARGS...: `cargo test ARGS` that fails when no test ran, so a
# renamed module or a wrong filter cannot leave a check green and empty.
set -euo pipefail

log="$(mktemp)"
trap 'rm -f "$log"' EXIT
cargo test "$@" 2>&1 | tee "$log"
if ! grep -qE '^test result: ok\. [1-9][0-9]* passed' "$log"; then
	echo "::error::no test ran: cargo test $*"
	exit 1
fi
