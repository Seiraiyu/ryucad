#!/bin/sh
# #2266: releases made by the published ryuedas (0.1.0 to 0.4.0) judge
# clean, and one whose design changed under its record still fails. Run as
#   sh 2266-old-releases.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how). It reads
# the repositories beside ryueda's tests (tests/data/old-releases).
set -eu
exe=$1
work=$(pwd)
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data/old-releases" && pwd)
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache"
export GIT_AUTHOR_NAME=e2e GIT_AUTHOR_EMAIL=e2e@example.com
export GIT_COMMITTER_NAME=e2e GIT_COMMITTER_EMAIL=e2e@example.com
failed=0
check() { "$exe" --no-daemon -C "$1" release check 2>&1 | tr -d '\r' || true; }
n=0
for bundle in "$data"/*.bundle; do
    n=$((n + 1))
    v=$(basename "$bundle" .bundle)
    git clone -q -c core.autocrlf=false -b main "$bundle" "$v"
    for p in lib brd; do
        out=$(check "$v/$p")
        case "$out" in
            '{"ok":true'*) echo "ok   $v's $p judges clean" ;;
            *) echo "FAIL $v's $p: $out"; failed=1 ;;
        esac
    done
    # The rail's voltage, under the design's official record.
    rail=$v/brd/rails/vin.json
    sed 's/5 V/6 V/' "$rail" > rail.json
    if cmp -s rail.json "$rail"; then echo "FAIL $v: the rail didn't change"; failed=1; fi
    cp rail.json "$rail"
    git -C "$v" commit -q -a --amend --no-edit --no-verify
    git -C "$v" update-ref refs/remotes/origin/main HEAD
    out=$(check "$v/brd")
    case "$out" in
        *release_hash_mismatch*) echo "ok   $v's design changed under its record fails" ;;
        *) echo "FAIL $v's changed design: $out"; failed=1 ;;
    esac
done
if [ "$n" -lt 9 ]; then echo "FAIL only $n old releases in $data"; failed=1; fi
exit "$failed"
