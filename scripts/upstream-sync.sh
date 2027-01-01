#!/usr/bin/env bash
# Proposes upstream's main as a draft pull request, or says on one issue why it cannot.
#   1. Plans the merge without a checkout. A conflict a person has to settle opens the issue, or
#      updates the one that is open, with the conflicted files.
#   2. Otherwise merges onto the sync branch as a real merge commit. Lockfiles are regenerated,
#      never merged by hand. Workflows this fork removed stay removed, and workflows upstream just
#      added are left out: they expect upstream's runners and secrets.
#   3. Runs the branding guard, pushes, and opens the pull request if none is open.
# Commits a person pushed to the sync branch are kept while its pull request is open.
# DRY_RUN=1 only reports.
set -euo pipefail

UPSTREAM_URL="${UPSTREAM_URL:-https://github.com/CapSoftware/Cap.git}"
BASE="${BASE_BRANCH:-main}"
SYNC_BRANCH="${SYNC_BRANCH:-upkeep/cap-upstream}"
LABEL="upstream-conflict"
BOT_NAME="github-actions[bot]"
DRY_RUN="${DRY_RUN:-0}"
LOCKFILES=(Cargo.lock apps/desktop-gpui/Cargo.lock bun.lock)

cd "$(git rev-parse --show-toplevel)"

open_issue() {
	gh issue list --label "$LABEL" --state open --json number --jq '.[0].number // empty'
}

# One issue for whatever the sync needs a person for. Its body always holds the latest report; a
# comment, which notifies, is added only when $3, the reason without the upstream commit, changes.
report() {
	local title="$1" key body issue previous
	key="$(printf '%s' "$3" | git hash-object --stdin)"
	body="$(printf '%s\n\n<!-- upstream-sync %s -->' "$2" "$key")"
	if [ "$DRY_RUN" = 1 ]; then
		printf 'dry run: would report "%s"\n%s\n' "$title" "$2"
		return
	fi
	gh label create "$LABEL" --color B60205 --description "The upstream merge needs a person" >/dev/null 2>&1 || true
	issue="$(open_issue)"
	if [ -z "$issue" ]; then
		gh issue create --title "$title" --label "$LABEL" --body "$body"
		return
	fi
	previous="$(gh issue view "$issue" --json body --jq .body | sed -n 's/.*<!-- upstream-sync \([0-9a-f]*\) -->.*/\1/p' | tail -n 1)"
	gh issue edit "$issue" --title "$title" --body "$body"
	if [ "$previous" != "$key" ]; then
		gh issue comment "$issue" --body "$2"
	fi
}

clear_report() {
	local issue
	if [ "$DRY_RUN" = 1 ]; then
		return
	fi
	issue="$(open_issue)"
	if [ -n "$issue" ]; then
		gh issue close "$issue" --comment "$1"
	fi
}

listed() {
	sed 's/^/- `/; s/$/`/'
}

git config merge.ours.driver true
git fetch --quiet --no-tags "$UPSTREAM_URL" "+main:refs/remotes/upstream-sync/main"
git fetch --quiet --no-tags origin "+refs/heads/$BASE:refs/remotes/origin/$BASE"
set +e
git ls-remote --exit-code origin "refs/heads/$SYNC_BRANCH" >/dev/null
branch_status=$?
set -e
sync_sha=""
case "$branch_status" in
0)
	git fetch --quiet --no-tags origin "+refs/heads/$SYNC_BRANCH:refs/remotes/origin/$SYNC_BRANCH"
	sync_sha="$(git rev-parse "refs/remotes/origin/$SYNC_BRANCH")"
	;;
2) ;;
*)
	echo "::error::Could not read $SYNC_BRANCH from origin."
	exit 1
	;;
esac

upstream="$(git rev-parse refs/remotes/upstream-sync/main)"
short="$(git rev-parse --short=10 "$upstream")"
if git merge-base --is-ancestor "$upstream" "origin/$BASE"; then
	echo "$BASE already contains upstream $short."
	clear_report "\`$BASE\` now contains upstream $short."
	exit 0
fi
behind="$(git rev-list --count "origin/$BASE..$upstream")"
echo "$BASE is $behind upstream commits behind $short."

set +e
plan="$(git merge-tree --write-tree --name-only --no-messages "origin/$BASE" "$upstream")"
plan_status=$?
set -e
if [ "$plan_status" -gt 1 ]; then
	echo "::error::Could not plan the merge of upstream $short."
	exit 1
fi

person_conflicts=""
if [ "$plan_status" -eq 1 ]; then
	while IFS= read -r path; do
		[ -n "$path" ] || continue
		if printf '%s\n' "${LOCKFILES[@]}" | grep -qxF -- "$path"; then
			continue
		fi
		if [[ "$path" == .github/workflows/* ]] && ! git cat-file -e "origin/$BASE:$path" 2>/dev/null; then
			continue
		fi
		person_conflicts+="$path"$'\n'
	done < <(printf '%s\n' "$plan" | tail -n +2 | sort -u)
fi
person_conflicts="${person_conflicts%$'\n'}"
if [ -n "$person_conflicts" ]; then
	count="$(printf '%s\n' "$person_conflicts" | wc -l | tr -d ' ')"
	echo "::warning::Merging upstream $short conflicts in $count file(s)."
	printf '%s\n' "$person_conflicts"
	report "Upstream merge needs a person: $count conflicted file(s)" \
		"$(printf 'Merging upstream %s into `%s` (%s commits behind) conflicts in:\n\n%s\n\nMerge by hand as UPSTREAM-DEVELOPMENT.md describes. This issue is updated by each run and closes itself once the merge is clean or lands.' \
			"$short" "$BASE" "$behind" "$(printf '%s\n' "$person_conflicts" | listed)")" \
		"conflict $person_conflicts"
	exit 0
fi

if [ "$DRY_RUN" = 1 ]; then
	echo "dry run: upstream $short merges without a person."
	exit 0
fi

open_pr="$(gh pr list --head "$SYNC_BRANCH" --base "$BASE" --state open --json number --jq '.[0].number // empty')"
if [ -n "$sync_sha" ] && [ -n "$open_pr" ]; then
	by_hand="$(git log --format='%h %cn' "$sync_sha" "^origin/$BASE" "^$upstream" | grep -vF " $BOT_NAME" || true)"
	if [ -n "$by_hand" ]; then
		echo "#$open_pr holds commits this job did not make; leaving $SYNC_BRANCH alone."
		printf '%s\n' "$by_hand"
		exit 0
	fi
fi

git checkout --quiet -B "$SYNC_BRANCH" "origin/$BASE"
git merge --quiet --no-commit --no-ff "$upstream" >/dev/null 2>&1 || true

for lockfile in "${LOCKFILES[@]}"; do
	if git cat-file -e "$upstream:$lockfile" 2>/dev/null; then
		git show "$upstream:$lockfile" >"$lockfile"
	fi
done
left_out=""
while IFS= read -r workflow; do
	if ! git cat-file -e "origin/$BASE:$workflow" 2>/dev/null; then
		git rm --quiet --force "$workflow"
		left_out+="$workflow"$'\n'
	fi
done < <(git ls-files -- .github/workflows | sort -u)
left_out="${left_out%$'\n'}"

# These read merged code, so the token stays out of their environment.
untrusted() {
	env -u GH_TOKEN -u GITHUB_TOKEN "$@"
}
checks() {
	untrusted cargo metadata --format-version 1 >/dev/null &&
		untrusted ./scripts/prepare-gpui-dependency.sh &&
		(cd apps/desktop-gpui && untrusted cargo +1.95.0 metadata --format-version 1 >/dev/null) &&
		untrusted bun install --lockfile-only --ignore-scripts &&
		git add -- "${LOCKFILES[@]}" &&
		untrusted node --test scripts/fork-branding.test.mjs
}
log="$(mktemp)"
trap 'rm -f "$log"' EXIT
if ! checks >"$log" 2>&1; then
	echo "::warning::Upstream $short merges, but the lockfiles or the branding guard fail."
	tail -n 40 "$log"
	report "Upstream merge needs a person: a check fails" \
		"$(printf 'Upstream %s merges into `%s`, but regenerating the lockfiles or `node --test scripts/fork-branding.test.mjs` fails:\n\n```\n%s\n```\n\nNothing was pushed.' \
			"$short" "$BASE" "$(tail -n 40 "$log")")" \
		"checks $(git merge-base "origin/$BASE" "$upstream")"
	exit 0
fi

git -c core.hooksPath=/dev/null commit --quiet -m "Merge upstream Cap main @ $short"
if ! git push --quiet --force-with-lease="refs/heads/$SYNC_BRANCH:$sync_sha" origin "$SYNC_BRANCH"; then
	report "Upstream merge needs a person: the branch cannot be pushed" \
		"$(printf 'Upstream %s merges into `%s` and passes the branding guard, but this job could not push `%s`. Its token may not change workflow files, so a merge that carries workflow changes has to be pushed by a person.' \
			"$short" "$BASE" "$SYNC_BRANCH")" \
		"push $(git merge-base "origin/$BASE" "$upstream")"
	exit 0
fi

if [ -z "$open_pr" ]; then
	body="$(printf 'Merges %s upstream commits, up to %s, as a real merge commit. Merge it with a merge commit, never a squash.\n\nLockfiles were regenerated and the branding guard passed. Nothing is merged, released or installed by this job.' "$behind" "$short")"
	if [ -n "$left_out" ]; then
		body+="$(printf '\n\nWorkflows upstream has that this repository leaves out:\n\n%s' "$(printf '%s\n' "$left_out" | listed)")"
	fi
	gh pr create --draft --base "$BASE" --head "$SYNC_BRANCH" --title "Merge upstream Cap main @ $short" --body "$body"
fi
clear_report "Upstream $short merges cleanly; the pull request from \`$SYNC_BRANCH\` carries it."
if [ -n "${GITHUB_OUTPUT:-}" ]; then
	echo "pushed=true" >>"$GITHUB_OUTPUT"
fi
