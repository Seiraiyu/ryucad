#!/bin/sh
# Files a red run of nightly.yml, the full tests started by hand (every
# night until 2026-12-28; ryucad 51.D, design 1504): one open issue per red
# job of full.yml's run, titled "nightly: <job> red" and labelled nightly
# and bug; a later red run comments on it instead of opening another.
# It never closes one: the fix does.
#   scripts/nightly-issues.sh RUN_ID
# Each body names the run, its commit and the tests the job's log says
# failed (libtest's "test <name> ... FAILED" lines), or says the log
# names none (a build, a step or a lost runner). With NIGHTLY_DRY_RUN=1
# it prints each issue it would file and touches none: a run off main.
# Needs gh and GH_REPO (owner/name); the nightly's issues job sets both.
set -eu

run=${1:?usage: nightly-issues.sh RUN_ID}
repo=${GH_REPO:?GH_REPO names the repository}
url="${GITHUB_SERVER_URL:-https://github.com}/$repo/actions/runs/$run"
tab=$(printf '\t')
esc=$(printf '\033')
jobs=$(mktemp)
log=$(mktemp)
trap 'rm -f "$jobs" "$log"' EXIT

if [ -z "${NIGHTLY_DRY_RUN:-}" ]; then
    gh label create nightly --color 0e8a16 \
        --description "Found by a full run outside a release" --force </dev/null
fi
sha=$(gh run view "$run" --json headSha --jq .headSha </dev/null)
# full.yml's red jobs, named "full tests / <job>" by nightly.yml's call
# (and "<caller> / full tests / <job>" when a workflow calls nightly.yml).
gh run view "$run" --json jobs --jq '.jobs[]
    | select(.conclusion == "failure" or .conclusion == "timed_out")
    | select(.name | test("full tests / "))
    | "\(.databaseId)\t\(.name | sub("^.*full tests / "; ""))"' </dev/null >"$jobs"

while IFS="$tab" read -r id job; do
    title="nightly: $job red"
    # Newer gh refuses a log holding terminal escapes (cargo's colours)
    # unless told to print them; older gh doesn't know the flag.
    # Tried twice, a minute apart, before the issue says the log could
    # not be read (never that it named no test).
    fetched=
    for try in 1 2; do
        [ "$try" = 1 ] || sleep 60
        if gh api --allow-escape-sequences "repos/$repo/actions/jobs/$id/logs" </dev/null >"$log" 2>/dev/null ||
            gh api "repos/$repo/actions/jobs/$id/logs" </dev/null >"$log" 2>/dev/null; then
            fetched=1
            break
        fi
    done
    [ -n "$fetched" ] || : >"$log"
    # Each line after its timestamp, without Windows' carriage return
    # or colours;
    # the backticks are Markdown's, not the shell's.
    # shellcheck disable=SC2016
    tests=$(tr -d '\r' <"$log" | sed -e "s/$esc\[[0-9;]*m//g" -e 's/^[0-9TZ:.-]* //' |
        sed -n 's/^test \(.*\) \.\.\. FAILED$/- `\1`/p' | sort -u)
    if [ -z "$fetched" ]; then
        tests="- its log could not be fetched: see the run"
    elif [ -z "$tests" ]; then
        tests="- none named in its log (a build, a step or a lost runner): see the run"
    fi
    body="Run: $url (at $sha)
Job: $job
Failing tests:
$tests"
    if [ -n "${NIGHTLY_DRY_RUN:-}" ]; then
        printf '== would file or comment: %s\n%s\n\n' "$title" "$body"
        continue
    fi
    n=$(gh issue list --state open --label nightly --search "\"$title\" in:title" \
        --json number,title --jq "map(select(.title == \"$title\")) | .[0].number // empty" </dev/null)
    if [ -n "$n" ]; then
        gh issue comment "$n" --body "$body" </dev/null
        echo "commented on #$n: $title"
    else
        gh issue create --title "$title" --label nightly --label bug --body "$body" </dev/null
    fi
done <"$jobs"
