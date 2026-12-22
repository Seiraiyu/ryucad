#!/bin/sh
# Tests scripts/e2e-summary.sh (design 1606) on records written here.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0
status=0

# leg RUNNER SMOKE: a record with every other check ok.
leg() {
    mkdir -p "$work/r/e2e-ryucad-$1"
    printf 'installer\tok\nfresh_shell\t9.9.9-pre.1\nskills\tok\nsmoke\t%s\napp_frame\tVulkan, llvmpipe\nrepros\t1/1\n' "$2" \
        >"$work/r/e2e-ryucad-$1/record.tsv"
}
summary() {
    status=0
    sh "$here/e2e-summary.sh" "$work/r" ryucad v9.9.9-pre.1 0123456789ab https://example.invalid/run \
        "conclusion: success; python-verify: success" >"$work/out" || status=$?
}
# expect NAME STATUS FIRST-LINE BODY: the exit status, the first line holds
# FIRST-LINE, the table holds BODY.
expect() {
    if [ "$status" = "$2" ] && head -n 1 "$work/out" | grep -qF -- "$3" && grep -qF -- "$4" "$work/out"; then
        echo "ok   $1"
    else
        echo "FAIL $1 (exit $status)"
        cat "$work/out"
        failures=$((failures + 1))
    fi
}

for l in macos-latest ubuntu-latest ubuntu-24.04-arm windows-latest; do leg "$l" "37 ok"; done
summary
expect "four clean legs pass" 0 "e2e ryucad v9.9.9-pre.1 at 0123456789ab — PASS" "| smoke | 37 ok | 37 ok | 37 ok | 37 ok |"
expect "the release run is named" 0 "PASS" "release run: https://example.invalid/run (conclusion: success; python-verify: success)"
leg windows-latest "FAIL (36 ok, 1 FAIL)"
summary
expect "a failed smoke fails" 1 "— FAIL" "| FAIL (36 ok, 1 FAIL) |"
leg windows-latest "37 ok"
rm -r "$work/r/e2e-ryucad-ubuntu-24.04-arm"
summary
expect "a missing leg fails" 1 "— FAIL" "| installer | ok | ok | missing | ok |"
leg ubuntu-24.04-arm -
summary
expect "a check that never ran fails" 1 "— FAIL" "| smoke | 37 ok | 37 ok | - | 37 ok |"

[ "$failures" = 0 ] || exit 1
echo "e2e-summary tests passed"
