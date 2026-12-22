#!/bin/sh
# A repro script for e2e.yml (design 1606): run as
#   sh scripts/e2e/<product>/<name>.sh <exe> [<app>]
# in an empty directory, against the installed release. It prints ok/FAIL
# lines and exits 0 when the fix holds. A patch adds one per fixed issue a
# CLI command reproduces (Q2304), named <issue>-<slug>.sh. jq on Windows
# writes CRLF: pipe it through tr -d '\r'. This first one shows the hook
# runs: the installed binary answers `version`.
set -eu
out=$("$1" version)
case "$out" in
    *'"ryueda":"'*) echo "ok   ryueda version" ;;
    *)
        echo "FAIL ryueda version: $out"
        exit 1
        ;;
esac
