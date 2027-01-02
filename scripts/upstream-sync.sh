#!/usr/bin/env bash
# Proposes upstream's main as a draft pull request, or says on one issue why it cannot.
#
#   upstream-sync.sh merge DIR    Merges onto the sync branch as a real merge commit and checks it.
#                                 Runs upstream's code, so it needs no token and uses none. Leaves
#                                 DIR/merge.bundle, or DIR/checks.log when a check fails.
#   upstream-sync.sh fetch DIR    Creates DIR with those files from this run's upstream-merge artifact,
#                                 never unpacking it: see upstream-sync-handoff.py.
#   upstream-sync.sh publish DIR  Runs nothing from upstream, and takes DIR as untrusted. Plans the
#                                 merge again itself; a conflict a person has to settle opens the
#                                 issue, or updates the one that is open. Otherwise checks that the
#                                 bundle is the planned merge of the two expected commits, commits
#                                 its files itself and pushes that, and opens the pull request if
#                                 none is open. Sets the output needs_person while the issue is open
#                                 or the pull request has waited REVIEW_DAYS.
#   upstream-sync.sh              Only says what it would do.
#
# Lockfiles are regenerated, never merged by hand. Workflows this fork removed stay removed, and
# workflows upstream just added are left out: they expect upstream's runners and secrets.
# Commits a person pushed to the sync branch are kept while its pull request is open.
# BASE_SHA and UPSTREAM_SHA pin the two commits for both steps; the default is each main's tip.
set -euo pipefail

UPSTREAM_URL="${UPSTREAM_URL:-https://github.com/CapSoftware/Cap.git}"
BASE="${BASE_BRANCH:-main}"
SYNC_BRANCH="${SYNC_BRANCH:-upkeep/cap-upstream}"
LABEL="upstream-conflict"
REVIEW_DAYS=7
BOT_NAME="github-actions[bot]"
BOT_EMAIL="41898282+github-actions[bot]@users.noreply.github.com"
ZIP_LIMIT=$((40 * 1024 * 1024))
LOCKFILES=(Cargo.lock apps/desktop-gpui/Cargo.lock bun.lock)

mode="${1:-plan}"
handoff="${2:-}"
case "$mode" in
merge)
	unset GH_TOKEN GITHUB_TOKEN
	;;
fetch | publish | plan) ;;
*)
	echo "usage: upstream-sync.sh [merge DIR | fetch DIR | publish DIR]" >&2
	exit 2
	;;
esac
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
if [ "$mode" = fetch ]; then
	mkdir "${handoff:?usage: upstream-sync.sh fetch DIR}"
	# A run that is started again keeps the artifacts of its earlier attempts, so the newest counts.
	artifacts="repos/$GH_REPO/actions/runs/$GITHUB_RUN_ID/artifacts?name=upstream-merge&per_page=100"
	artifact="$(gh api "$artifacts" | jq -r '[.artifacts[] | select(.name == "upstream-merge" and (.expired | not))] | max_by(.id) | .id // empty')"
	if [ -z "$artifact" ]; then
		echo "The merge step handed nothing over."
		exit 0
	fi
	[[ "$artifact" =~ ^[0-9]+$ ]] || exit 1
	if ! gh api "repos/$GH_REPO/actions/artifacts/$artifact/zip" | head -c "$ZIP_LIMIT" >"$scratch/handoff.zip"; then
		echo "::error::Could not download what the merge step handed over, or it is too large."
		exit 1
	fi
	python3 -I "$(dirname "${BASH_SOURCE[0]}")/upstream-sync-handoff.py" "$scratch/handoff.zip" "$handoff"
	exit 0
fi
if [ "$mode" != plan ]; then
	mkdir -p "${handoff:?usage: upstream-sync.sh [merge DIR | fetch DIR | publish DIR]}"
	handoff="$(cd "$handoff" && pwd)"
fi

cd "$(git rev-parse --show-toplevel)"

open_issue() {
	gh issue list --label "$LABEL" --state open --json number --jq '.[0].number // empty'
}

# Makes the workflow fail, since a run that passes is one nobody looks at.
needs_person() {
	if [ -n "${GITHUB_OUTPUT:-}" ]; then
		echo "needs_person=true" >>"$GITHUB_OUTPUT"
	fi
}

# One issue for whatever the sync needs a person for. Its body always holds the latest report; a
# comment, which notifies, is added only when $3, the reason without the upstream commit, changes.
report() {
	local title="$1" key body issue previous
	key="$(printf '%s' "$3" | git hash-object --stdin)"
	body="$(printf '%s\n\n<!-- upstream-sync %s -->' "$2" "$key")"
	if [ "$mode" != publish ]; then
		printf 'would report "%s"\n%s\n' "$title" "$2"
		return
	fi
	needs_person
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
	if [ "$mode" != publish ]; then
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

is_lockfile() {
	local lockfile
	for lockfile in "${LOCKFILES[@]}"; do
		if [ "$1" = "$lockfile" ]; then
			return 0
		fi
	done
	return 1
}

in_commit() {
	git cat-file -e "$1:$2" 2>/dev/null
}

# A path upstream chose, made safe to show in a log line or a Markdown code span.
shown() {
	printf '%s' "$1" | LC_ALL=C tr '\000-\037\177`' '?'
}

git config merge.ours.driver true
git fetch --quiet --no-tags "$UPSTREAM_URL" "+main:refs/remotes/upstream-sync/main"
git fetch --quiet --no-tags origin "+refs/heads/$BASE:refs/remotes/origin/$BASE"
base="$(git rev-parse --verify "${BASE_SHA:-refs/remotes/origin/$BASE}^{commit}")"
upstream="$(git rev-parse --verify "${UPSTREAM_SHA:-refs/remotes/upstream-sync/main}^{commit}")"
if ! git merge-base --is-ancestor "$base" "origin/$BASE" ||
	! git merge-base --is-ancestor "$upstream" refs/remotes/upstream-sync/main; then
	echo "::error::$base or $upstream is not on the main branch it should come from."
	exit 1
fi
short="$(git rev-parse --short=10 "$upstream")"
if git merge-base --is-ancestor "$upstream" "$base"; then
	echo "$BASE already contains upstream $short."
	clear_report "\`$BASE\` now contains upstream $short."
	exit 0
fi
behind="$(git rev-list --count "$base..$upstream")"
echo "$BASE is $behind upstream commits behind $short."

set +e
git merge-tree --write-tree --name-only --no-messages -z "$base" "$upstream" >"$scratch/plan"
plan_status=$?
set -e
if [ "$plan_status" -gt 1 ]; then
	echo "::error::Could not plan the merge of upstream $short."
	exit 1
fi

# Names are read with -z throughout: without it git quotes one that is not plain ASCII, and the quoted
# name matches no file.
person_conflicts=""
{
	IFS= read -r -d '' planned
	while IFS= read -r -d '' path; do
		if is_lockfile "$path"; then
			continue
		fi
		if [[ "$path" == .github/workflows/* ]] && ! in_commit "$base" "$path"; then
			continue
		fi
		person_conflicts+="$(shown "$path")"$'\n'
	done
} <"$scratch/plan"
person_conflicts="${person_conflicts%$'\n'}"
if [ -n "$person_conflicts" ]; then
	count="$(printf '%s\n' "$person_conflicts" | wc -l | tr -d ' ')"
	# Their names go to the issue, never to the log on a line of their own: upstream chose them, and the
	# runner obeys a line like ::add-mask::, which could hide the needs_person output.
	echo "::warning::Merging upstream $short conflicts in $count file(s)."
	report "Upstream merge needs a person: $count conflicted file(s)" \
		"$(printf 'Merging upstream %s into `%s` (%s commits behind) conflicts in:\n\n%s\n\nMerge by hand as UPSTREAM-DEVELOPMENT.md describes. This issue is updated by each run and closes itself once the merge is clean or lands.' \
			"$short" "$BASE" "$behind" "$(printf '%s\n' "$person_conflicts" | listed)")" \
		"conflict $person_conflicts"
	exit 0
fi

if [ "$mode" = plan ]; then
	echo "Upstream $short merges without a person."
	exit 0
fi

if [ "$mode" = merge ]; then
	git checkout --quiet -B "$SYNC_BRANCH" "$base"
	git merge --quiet --no-commit --no-ff "$upstream" >/dev/null 2>&1 || true
	for lockfile in "${LOCKFILES[@]}"; do
		if in_commit "$upstream" "$lockfile"; then
			git show "$upstream:$lockfile" >"$lockfile"
		fi
	done
	git ls-files -z --deduplicate -- .github/workflows >"$scratch/workflows"
	while IFS= read -r -d '' workflow; do
		if ! in_commit "$base" "$workflow"; then
			git --literal-pathspecs rm --quiet --force -- "$workflow"
		fi
	done <"$scratch/workflows"
	checks() {
		cargo metadata --format-version 1 >/dev/null &&
			./scripts/prepare-gpui-dependency.sh &&
			(cd apps/desktop-gpui && cargo +1.95.0 metadata --format-version 1 >/dev/null) &&
			bun install --lockfile-only --ignore-scripts &&
			git add -- "${LOCKFILES[@]}" &&
			node --test scripts/fork-branding.test.mjs
	}
	log="$scratch/checks.log"
	if ! checks >"$log" 2>&1; then
		echo "::warning::Upstream $short merges, but the lockfiles or the branding guard fail."
		tail -c 100000 "$log" >"$handoff/checks.log"
		tail -n 40 "$handoff/checks.log"
		exit 0
	fi
	git -c core.hooksPath=/dev/null commit --quiet -m "Merge upstream Cap main @ $short"
	git bundle create --quiet "$handoff/merge.bundle" "refs/heads/$SYNC_BRANCH" "^$base" "^$upstream"
	exit 0
fi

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
# Anyone's fork can hold a branch of this name.
open_pr="$(gh pr list --head "$SYNC_BRANCH" --base "$BASE" --state open --json number,isCrossRepository \
	--jq 'map(select(.isCrossRepository | not))[0].number // empty')"
if [ -n "$open_pr" ]; then
	waited="$(gh pr view "$open_pr" --json createdAt --jq '(now - (.createdAt | fromdateiso8601)) / 86400 | floor')"
	if [ "$waited" -ge "$REVIEW_DAYS" ]; then
		echo "::warning::#$open_pr has waited $waited days for a person to review and merge it."
		needs_person
	fi
fi
if [ -n "$sync_sha" ] && [ -n "$open_pr" ]; then
	by_hand="$(git log --format='%h %cn' "$sync_sha" "^origin/$BASE" "^$upstream" | grep -vF " $BOT_NAME" || true)"
	if [ -n "$by_hand" ]; then
		echo "#$open_pr holds commits this job did not make; leaving $SYNC_BRANCH alone."
		printf '%s\n' "$by_hand"
		if [ -n "$(open_issue)" ]; then
			needs_person
		fi
		exit 0
	fi
fi

if [ -f "$handoff/checks.log" ]; then
	# Upstream's code wrote this log, so only plain text of a bounded size is shown, and it may not
	# end the code block it is shown in.
	log="$(tail -n 40 "$handoff/checks.log" | LC_ALL=C tr -cd '\011\012\040-\176' | LC_ALL=C cut -c1-400 | sed 's/```/~~~/g')"
	report "Upstream merge needs a person: a check fails" \
		"$(printf 'Upstream %s merges into `%s`, but regenerating the lockfiles or `node --test scripts/fork-branding.test.mjs` fails:\n\n```\n%s\n```\n\nNothing was pushed.' \
			"$short" "$BASE" "$log")" \
		"checks $(git merge-base "$base" "$upstream")"
	exit 0
fi

refuse() {
	echo "::error::The merge step's bundle is refused: $1"
	exit 1
}
incoming="refs/upstream-sync/merge"
[ -f "$handoff/merge.bundle" ] || refuse "there is none."
heads="$(git bundle list-heads "$handoff/merge.bundle")" || refuse "it cannot be read."
[ "${heads#* }" = "refs/heads/$SYNC_BRANCH" ] || refuse "it holds something other than $SYNC_BRANCH."
git -c fetch.fsckObjects=true fetch --quiet --no-tags --no-recurse-submodules \
	"$handoff/merge.bundle" "+refs/heads/$SYNC_BRANCH:$incoming" || refuse "its objects are not sound."
[ "$(git show -s --format=%P "$incoming")" = "$base $upstream" ] ||
	refuse "it is not one merge of $base and $upstream."
# Beyond the plan made above, the merge step may only regenerate lockfiles and leave workflows out.
git diff-tree -r -z --no-renames "$planned" "$incoming^{tree}" >"$scratch/differences"
while IFS= read -r -d '' change && IFS= read -r -d '' path; do
	read -r _ new_mode _ <<<"$change"
	if is_lockfile "$path" && [ "$new_mode" = 100644 ]; then
		continue
	fi
	if [[ "$path" == .github/workflows/* ]] && [ "$new_mode" = 000000 ] && ! in_commit "$base" "$path"; then
		continue
	fi
	refuse "$(shown "$path") is not what merging gives."
done <"$scratch/differences"
left_out=""
git ls-tree -r -z --name-only "$planned" -- .github/workflows >"$scratch/workflows"
while IFS= read -r -d '' workflow; do
	if in_commit "$base" "$workflow"; then
		continue
	fi
	if in_commit "$incoming" "$workflow"; then
		refuse "it adds $(shown "$workflow")."
	fi
	left_out+="$(shown "$workflow")"$'\n'
done <"$scratch/workflows"
left_out="${left_out%$'\n'}"

# Upstream's code could write the handed over commit's author and message, so only its files are used.
proposed="$(
	GIT_AUTHOR_NAME="$BOT_NAME" GIT_AUTHOR_EMAIL="$BOT_EMAIL" \
		GIT_COMMITTER_NAME="$BOT_NAME" GIT_COMMITTER_EMAIL="$BOT_EMAIL" \
		git commit-tree "$incoming^{tree}" -p "$base" -p "$upstream" -m "Merge upstream Cap main @ $short"
)"

if ! git -c core.hooksPath=/dev/null push --quiet \
	--force-with-lease="refs/heads/$SYNC_BRANCH:$sync_sha" origin "$proposed:refs/heads/$SYNC_BRANCH"; then
	report "Upstream merge needs a person: the branch cannot be pushed" \
		"$(printf 'Upstream %s merges into `%s`, but this job could not push `%s`. Its token may not change workflow files, so a merge that carries workflow changes has to be pushed by a person.' \
			"$short" "$BASE" "$SYNC_BRANCH")" \
		"push $(git merge-base "$base" "$upstream")"
	exit 0
fi

if [ -z "$open_pr" ]; then
	body="$(printf 'Merges %s upstream commits, up to %s, as a real merge commit. Merge it with a merge commit, never a squash.\n\nThe lockfiles come from the job that runs upstream'"'"'s code, and so does the word that the branding guard passed. Check the lockfile changes before merging. Nothing is merged, released or installed by this job.' "$behind" "$short")"
	if [ -n "$left_out" ]; then
		body+="$(printf '\n\nWorkflows upstream has that this repository leaves out:\n\n%s' "$(printf '%s\n' "$left_out" | listed)")"
	fi
	gh pr create --draft --base "$BASE" --head "$SYNC_BRANCH" --title "Merge upstream Cap main @ $short" --body "$body"
fi
clear_report "Upstream $short merges cleanly; the pull request from \`$SYNC_BRANCH\` carries it."
if [ -n "${GITHUB_OUTPUT:-}" ]; then
	echo "pushed=true" >>"$GITHUB_OUTPUT"
fi
