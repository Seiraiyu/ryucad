#!/bin/sh
# #2261: a catalogue that declares a property of its own called `role` (as
# v0.2.0 allowed) or `amount` keeps it. v0.2.1 made `role` a core property
# and refused such a catalogue's settings with property_invalid: `check`
# failed, every item's state read unknown and nothing could be released.
#   sh 2261-own-role-property.sh <ryuplm>
set -eu
exe=$1
top=$PWD
export HOME="$top" GIT_CONFIG_NOSYSTEM=1 RYUPLM_NO_DAEMON=1 \
    RYUPLM_RUNTIME_DIR="$top/run" RYUPLM_CONFIG_DIR="$top/config"
unset GIT_CONFIG_GLOBAL || true
g() { git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false "$@"; }
fail=0
# want TEXT WHAT: the last output holds TEXT.
want() {
    case "$out" in
        *"$1"*) echo "ok   $2" ;;
        *) echo "FAIL $2: $out"; fail=1 ;;
    esac
}
# own NAME TYPE VALUE: a catalogue of its own that declares NAME, one item
# setting it, released. The declaration is written as an older release's
# file holds it: a command refuses to declare a core name anew.
own() {
    mkdir "$top/$1"
    cd "$top/$1"
    g init -q -b main
    "$exe" init >/dev/null
    cat > ryupdm.json <<JSON
{
  "format": 1,
  "kind": "ryupdm.config",
  "properties": {
    "$1": {
      "required": true,
      "type": "$2"
    }
  },
  "release_branch": "main",
  "revisions": "letters"
}
JSON
    "$exe" item create P-1 --name one --make-buy buy --property "$1=$3" >/dev/null
    out=$("$exe" check 2>&1) || true
    want '"errors":0' "$1: check reads the settings and finds nothing"
    g add -A
    g commit -q --allow-empty -m items
    out=$("$exe" release propose --all 2>&1) || true
    want '"label":"A"' "$1: the item is proposed for release"
    g add -A
    g commit -q --allow-empty -m release
    out=$("$exe" item show P-1 2>&1) || true
    want '"state":"released"' "$1: and released"
    out=$("$exe" settings edit --property "$1" --remove 2>&1) || true
    want '"parts":[' "$1: its declaration stays while an item sets it"
}
own role string reference
own amount integer 3
exit "$fail"
