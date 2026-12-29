#!/bin/sh
# #2270: a released board with a part pinned from another library checks
# the same from every folder, in process and through the daemon. Run as
#   sh 2270-any-folder.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how). It starts
# from a repository beside ryueda's tests (tests/data/old-releases).
set -eu
exe=$1
work=$(pwd)
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/old-releases" && pwd)
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache" RYUEDA_IDLE_TIMEOUT=30
export RYUEDA_RUNTIME_DIR="$work/run"
export GIT_AUTHOR_NAME=e2e GIT_AUTHOR_EMAIL=e2e@example.com
export GIT_COMMITTER_NAME=e2e GIT_COMMITTER_EMAIL=e2e@example.com
trap '"$exe" daemon stop --all >/dev/null 2>&1 || true' EXIT
git clone -q -c core.autocrlf=false -b main "$data/0.4.0.bundle" repo
top=$work/repo
# From the project's own folder, where v0.4.0 worked too.
run() {
    out=$(cd "$top/brd" && "$exe" --no-daemon "$@" 2>&1 | tr -d '\r') || true
    case "$out" in
        '{"ok":true'*) ;;
        *) echo "FAIL ryueda $*: $out"; exit 1 ;;
    esac
}
save() {
    git -C "$top" add -A
    git -C "$top" commit -q --no-verify -m "$1"
    git -C "$top" update-ref refs/remotes/origin/main HEAD
}
run board create Pin --design plain --rect 20,12 --id pin
run board place pin --ops '[{"ref":"R4","at":["10mm","6mm"],"rotation":"0"}]'
run props set pin number=B-pin
save "a board"
run release propose pin
save "its release"
mkdir -p "$top/brd/sub" elsewhere
failed=0
for from in "$top/brd" "$top" "$top/brd/sub" "$work/elsewhere"; do
    for how in --no-daemon ""; do
        # A daemon started in this folder.
        "$exe" daemon stop --all >/dev/null 2>&1 || true
        out=$(cd "$from" && "$exe" $how -C "$top/brd" release check 2>&1 | tr -d '\r') || true
        case "$out" in
            '{"ok":true'*) echo "ok   release check from ${from#"$work"/} ${how:-through a daemon}" ;;
            *) echo "FAIL release check from ${from#"$work"/} ${how:-through a daemon}: $out"; failed=1 ;;
        esac
    done
done
exit "$failed"
