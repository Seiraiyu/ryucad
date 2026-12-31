#!/bin/sh
# #2550: a ryucad assembly's BOM says what it can't read. Up to v0.2.2 a
# placement whose file didn't read was left out with no finding, `check`
# passed, and the short BOM could be released. Two cases:
#   1. a file that can't be read: bom_unread, an error; `check` exits 1 and
#      a release is refused until it is mended;
#   2. a pattern whose copies ryuplm can't count, along a fill or a part at
#      a release label: bom_uncounted, a warning; `check` passes and the
#      release goes. What the message says to run is run with ryucad:
#      RYUCAD_EXE's, or the latest published one, fetched with gh.
#   sh 2550-unread-placements.sh <ryuplm>
set -eu
exe=$1
top=$PWD
export HOME="$top" GIT_CONFIG_NOSYSTEM=1 RYUPLM_NO_DAEMON=1 \
    RYUPLM_RUNTIME_DIR="$top/run" RYUPLM_CONFIG_DIR="$top/config"
unset GIT_CONFIG_GLOBAL || true
g() { git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false "$@"; }
fail=0
# run ARGS: ryuplm's answer in $out, its exit code in $code.
run() {
    code=0
    out=$("$exe" "$@" 2>&1) || code=$?
}
ok() { echo "ok   $1"; }
bad() {
    echo "FAIL $1: exit $code: $out"
    fail=1
}
want() { case "$out" in *"$1"*) ok "$2" ;; *) bad "$2" ;; esac; }
none() { case "$out" in *"$1"*) bad "$2" ;; *) ok "$2" ;; esac; }
exits() { if [ "$code" = "$1" ]; then ok "$2"; else bad "$2"; fi; }

# A repository holding a ryucad project, whose assembly `top` places `a`
# and `b`, and a catalogue linking it.
id=cc20220007b77bc8674ca16f8bb97933
cad=$top/work/cad
plm=$top/work/plm
mkdir -p "$cad/parts/top/features" "$cad/parts/a/features" "$cad/parts/b" "$plm"
printf '{"default_unit":"mm","format":2,"kind":"ryucad.project","project":"%s"}\n' "$id" > "$cad/ryucad.json"
# assembly FEATURES: top's part.json.
assembly() { printf '{"features":[%s],"format":2,"kind":"ryucad.part","part_kind":"assembly"}\n' "$1" > "$cad/parts/top/part.json"; }
# place FEATURE PART FORMAT: an instance of PART, in a file of FORMAT.
place() {
    printf '{"fixed":true,"format":%s,"kind":"ryucad.feature","part":"%s","pose":{"origin_m":[0,0,0],"x":[1,0,0],"z":[0,0,1]},"rev":"working","type":"instance"}\n' \
        "$3" "$2" > "$cad/parts/top/features/$1.json"
}
assembly '"i-1","i-2"'
place i-1 a 4
place i-2 b 4
printf '{"features":["x","h","fl"],"format":1,"kind":"ryucad.part"}\n' > "$cad/parts/a/part.json"
printf '{"format":1,"kind":"ryucad.feature","type":"box","x":"1","y":"1","z":"1"}\n' > "$cad/parts/a/features/x.json"
printf '{"depth":"through_all","diameter":"3 mm","form":"simple","format":26,"kind":"ryucad.feature","places":{"a":{"at":"origin"}},"targets":["x"],"type":"hole"}\n' > "$cad/parts/a/features/h.json"
printf '{"face":{"feature":"x","name":"0123456789abcdef0123456789abcdef"},"features":["h"],"form":"fill","format":26,"kind":"ryucad.feature","spacing":"10 mm","targets":["x"],"type":"pattern"}\n' > "$cad/parts/a/features/fl.json"
printf '{"features":[],"format":1,"kind":"ryucad.part"}\n' > "$cad/parts/b/part.json"
cd "$top/work"
g init -q -b main
cd "$plm"
"$exe" init >/dev/null
for pair in P-A:a P-B:b P-TOP:top; do
    "$exe" item create "${pair%%:*}" --name "${pair#*:}" --make-buy make >/dev/null
    "$exe" item link "${pair%%:*}" ryucad "$id" "${pair#*:}" >/dev/null
done
save() {
    g -C "$top/work" add -A
    g -C "$top/work" commit -q --allow-empty -m "$1"
}
save "everything reads"
run check
exits 0 "whole: check passes"
none bom_un "whole: nothing is said to be missing"

# 1. i-2 as a ryucad newer than this ryuplm would write it.
place i-2 b 999
run bom show P-TOP
want '"key":"a"' "unread: the readable line is still listed"
want '"code":"bom_unread"' "unread: bom show says the BOM is short"
want 'parts/top/features/i-2.json' "unread: and names the file"
want 'upgrade ryuplm' "unread: a newer file asks for a newer ryuplm"
run check
exits 1 "unread: check fails"
want bom_unread "unread: with bom_unread"
run bom diff P-TOP
want '"unread":[{' "unread: bom diff lists the line as unread"
none '"removed":[{' "unread: never as removed"
save "i-2 is newer"
g checkout -q -b rel
run release propose P-TOP
exits 1 "unread: a release is refused"
want bom_unread "unread: because of the file"
g checkout -q main

# 2. and 3. Patterns that read, but whose copies ryuplm can't count. What
# each message tells its reader to run is run, with a published ryucad.
place i-2 b 4
if [ -z "${RYUCAD_EXE:-}" ]; then
    case "$(uname -s)-$(uname -m)" in
        Linux-x86_64) t=x86_64-unknown-linux-musl.tar.gz ;;
        Linux-aarch64) t=aarch64-unknown-linux-musl.tar.gz ;;
        Darwin-arm64) t=aarch64-apple-darwin.tar.gz ;;
        MINGW*-* | MSYS*-*) t=x86_64-pc-windows-msvc.zip ;;
        *) echo "FAIL no published ryucad for $(uname -s) $(uname -m)"; exit 1 ;;
    esac
    mkdir "$top/ryucad"
    cd "$top/ryucad"
    gh release download -R Seiraiyu/ryucad -p "*-$t"
    case "$t" in
        # Git Bash has no unzip, and its tar reads no zip; Windows' own does.
        *.zip) "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -xf ./*.zip ;;
        *) tar -xzf ./*.tar.gz ;;
    esac
    for f in "$top"/ryucad/*/ryucad "$top"/ryucad/*/ryucad.exe; do
        if [ -f "$f" ]; then RYUCAD_EXE=$f; fi
    done
fi
export RYUCAD_NO_DAEMON=1 RYUCAD_CACHE_DIR="$top/cache"
# rcad ARGS: a published ryucad's answer in $out, its exit code in $code.
rcad() {
    code=0
    out=$("$RYUCAD_EXE" "$@" 2>&1) || code=$?
}
# make ARGS: a step that must work.
make() {
    rcad "$@"
    if [ "$code" != 0 ]; then
        bad "ryucad $*"
        exit 1
    fi
}
echo "with $("$RYUCAD_EXE" version | cut -c1-80)"
rm -r "$cad/parts"
cd "$cad"
make part create a
make feature add a box --id x --param x=60 --param y=40 --param z=5 --origin=-30mm,-20mm,-5mm
make inspect a
face=$(printf '%s' "$out" | jq -r '.result.bodies[0].faces[] | select(.surface.frame.z[2] == 1) | .name' | tr -d '\r')
make feature add a hole --id h --target x --diameter 3 --depth through_all --face "a/x/$face" --at origin
make feature add a pattern --id lin --seed h --form linear --direction x --spacing 8 --count 3
make feature add a pattern --id fl --after h --seed h --form fill --fill-face "a/x/$face" --spacing 10
make props set a number=P-A
save "part a"
make release propose a
save "release a A"
make feature edit a lin --count 2
make part create b
make feature add b cylinder --id c --param radius=1 --param height=8
make part create top --assembly
make feature add top instance --id i-1 --of a --fixed
make feature add top instance --id i-2 --of b --fixed
cp -R "$cad/parts/top" "$top/top"

# 2. A fill: ryucad can't follow one either (and refuses to write it).
assembly '"i-1","i-2","ring"'
printf '{"form":"feature","format":24,"instances":["i-2"],"kind":"ryucad.feature","on":{"feature":"fl","instance":["i-1"]},"type":"instance_pattern"}\n' > "$cad/parts/top/features/ring.json"
cd "$plm"
run bom show P-TOP
want '"code":"bom_uncounted"' "fill: bom show says so"
want 'unknown, not zero' "fill: the count is unknown, not zero"
want "doesn't build in ryucad" "fill: and the assembly doesn't build in ryucad"
# shellcheck disable=SC2016 # the message names the command in backticks
want '`ryucad rebuild top`' "fill: it names ryucad rebuild"
none bom_unread "fill: no file is blamed"
cd "$cad"
rcad rebuild top
exits 1 "fill: ryucad rebuild top fails, as it says"
want fill_not_followed "fill: for that reason"
cd "$plm"
run check
exits 0 "fill: check passes"
want bom_uncounted "fill: with the warning"
save "a pattern along a fill"
g checkout -q -b rel2
run release propose P-TOP
exits 0 "fill: the release goes"
want bom_uncounted "fill: and says so"
g checkout -q -f main

# 3. Part a at its release A, whose pattern has three places, not the
# working files' two.
rm -r "$cad/parts/top"
cp -R "$top/top" "$cad/parts/top"
cd "$cad"
make feature delete top i-1
make feature add top instance --id i-1 --of a --rev label:A --fixed
make feature add top instance_pattern --id ring --instance i-2 --form feature --on top/i-1/lin
cd "$plm"
run bom show P-TOP
want '"code":"bom_uncounted"' "release: bom show says so"
want 'follows i-1/lin at release A' "release: it names what is followed"
# shellcheck disable=SC2016 # the message names the command in backticks
want '`ryucad bom top`' "release: it names ryucad bom"
cd "$cad"
rcad bom top
n=$(printf '%s' "$out" | jq -r '.result.tree.children[] | select(.part == "b") | .quantity.count' | tr -d '\r')
if [ "$n" = 3 ]; then ok "release: ryucad bom top counts them: 3"; else bad "release: ryucad bom top counts them (got $n)"; fi

# A damaged file beside such a pattern still fails check.
cd "$plm"
printf 'not json\n' > "$cad/parts/top/features/i-2.json"
run check
exits 1 "both: a damaged file still fails check"
exit "$fail"
