#!/bin/sh
# #2261: a project that had declared its own `role` or `amount` property
# before ryupdm made them core ones keeps working, and its own meaning
# wins. Run as
#   sh 2261-own-role.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache"
export GIT_AUTHOR_NAME=e2e GIT_AUTHOR_EMAIL=e2e@example.com
export GIT_COMMITTER_NAME=e2e GIT_COMMITTER_EMAIL=e2e@example.com
mkdir p
cd p
git init -q -b main
run() {
    out=$("$exe" --no-daemon "$@" 2>&1 | tr -d '\r') || true
    case "$out" in
        '{"ok":true'*) ;;
        *) echo "FAIL ryueda $*: $out"; exit 1 ;;
    esac
}
run init
run block create Main --id main
run design create Main --root main --id main
run pdm init
jq '.properties = {"role": {"type": "string"}, "amount": {"type": "string"}}' ryupdm.json | tr -d '\r' > settings
mv settings ryupdm.json
run release list
echo "ok   a project's own role and amount are read"
# Neither value is one ryupdm's own properties would take.
run props set main number=D-1 role=power amount=plenty
run props show main
case "$out" in
    *power*plenty* | *plenty*power*) echo "ok   they hold the project's values" ;;
    *) echo "FAIL props show: $out"; exit 1 ;;
esac
git add -A
git commit -q --no-verify -m "a design"
run release propose main
git add -A
git commit -q --no-verify -m "its release"
run release check
echo "ok   a release with them checks clean"
