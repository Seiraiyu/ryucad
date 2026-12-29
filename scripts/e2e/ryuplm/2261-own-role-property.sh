#!/bin/sh
# #2261: a catalogue that declares a property of its own called `role` (as
# v0.2.0 allowed) or `amount` keeps it. v0.2.1 made `role` a core property
# and refused such a catalogue's settings with property_invalid: `check`
# failed, every item's state read unknown and nothing could be released.
# Where a linked ryucad project declares its own `role`, v0.2.1 also left
# every part whose value is `reference` out of its assemblies' BOMs, with
# no finding.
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

# A ryucad project (ryucad 0.6.0's files) that declares its own `role`: the
# assembly `gate` places `bracket`, whose role is `reference`, and `pin`.
cad=$top/linked/cad
id=cc20220007b77bc8674ca16f8bb97933
mkdir -p "$cad/parts/gate/features" "$cad/parts/bracket" "$cad/parts/pin" "$top/linked/plm"
printf '{"default_unit":"mm","format":2,"kind":"ryucad.project","project":"%s"}\n' "$id" > "$cad/ryucad.json"
printf '{"format":1,"kind":"ryupdm.config","properties":{"role":{"type":"string"}}}\n' > "$cad/ryupdm.json"
printf '{"features":["i-1","i-2"],"format":2,"kind":"ryucad.part","part_kind":"assembly"}\n' > "$cad/parts/gate/part.json"
n=0
for part in bracket pin; do
    n=$((n + 1))
    printf '{"features":[],"format":1,"kind":"ryucad.part"}\n' > "$cad/parts/$part/part.json"
    printf '{"fixed":true,"format":4,"kind":"ryucad.feature","part":"%s","pose":{"origin_m":[0,0,0],"x":[1,0,0],"z":[0,0,1]},"rev":"working","type":"instance"}\n' \
        "$part" > "$cad/parts/gate/features/i-$n.json"
done
printf '{"format":1,"kind":"ryupdm.properties","number":"B-1","role":"reference"}\n' > "$cad/parts/bracket/properties.json"
printf '{"format":1,"kind":"ryupdm.properties","number":"B-2","role":"frame"}\n' > "$cad/parts/pin/properties.json"
cd "$top/linked/plm"
"$exe" init >/dev/null
for pair in B-1:bracket B-2:pin G-1:gate; do
    "$exe" item create "${pair%%:*}" --name "${pair#*:}" --make-buy make >/dev/null
    "$exe" item link "${pair%%:*}" ryucad "$id" "${pair#*:}" >/dev/null
done
out=$("$exe" bom show G-1 --in "$top/linked" 2>&1) || true
want '"key":"pin"' "linked: the assembly's BOM is read"
want '"key":"bracket"' "linked: a part whose own role is reference is a line of it"
exit "$fail"
