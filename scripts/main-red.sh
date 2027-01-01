#!/bin/sh
# Says that a run of ci.yml on main failed: one open issue titled "main is
# red", labelled bug and main-red, with the run, its commit and the jobs
# that failed; a later red run comments on it. It closes none: the fix does.
#   scripts/main-red.sh RUN_ID
# With MAIN_RED_DRY_RUN=1 it prints the text and writes nothing. Needs gh
# and GH_REPO (owner/name).
set -eu

run=${1:?usage: main-red.sh RUN_ID}
repo=${GH_REPO:?GH_REPO names the repository}
title="main is red"
sha=$(gh run view "$run" -R "$repo" --json headSha --jq .headSha)
jobs=$(gh run view "$run" -R "$repo" --json jobs --jq '.jobs[]
    | select(.conclusion == "failure" or .conclusion == "timed_out"
        or .conclusion == "cancelled")
    | "- [\(.name)](\(.url))"')
body="Run: ${GITHUB_SERVER_URL:-https://github.com}/$repo/actions/runs/$run (at $sha)
Failed:
$jobs"
if [ -n "${MAIN_RED_DRY_RUN:-}" ]; then
    printf '%s\n\n%s\n' "$title" "$body"
    exit 0
fi
gh label create main-red -R "$repo" --color b60205 \
    --description "CI failed on main" --force
open=$(gh issue list -R "$repo" --label main-red --state open --limit 1 \
    --json number --jq '.[].number')
if [ -n "$open" ]; then
    gh issue comment "$open" -R "$repo" --body "$body"
else
    gh issue create -R "$repo" --title "$title" --label main-red --label bug --body "$body"
fi
