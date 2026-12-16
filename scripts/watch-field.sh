#!/bin/sh
# #1435's sequence through a watching ryuplm daemon (ryucad 40): a document
# added and committed, then each round:
# - tampered in place;
# - `check`, a read that must see the tamper;
# - `git checkout --` it back;
# - `check` again, which is stale if it still reports the tamper;
# - `document replace` and `undo`, a write and its undo, which must put
#   back the committed bytes.
# It prints the counts and the daemon's `session.watch`.
#
#   sh scripts/watch-field.sh <ryuplm> [rounds]
#
# RYU_SESSION_WATCH_MARKER (create, rename or both) and RYU_SESSION_WATCH_TRACE
# (an absolute path) reach the daemon it starts. Needs git and jq.
set -u
R=${1:?usage: watch-field.sh <ryuplm> [rounds]}
K=${2:-40}
case $R in /*) ;; *) R="$PWD/$R" ;; esac
work=$(mktemp -d) || exit 2
cat=$work/cat
src=$work/src
mkdir -p "$cat" "$src"
printf '%%PDF-1.7 bracket spec\n' >"$src/spec.pdf"
printf '%%PDF-1.7 bracket spec, second issue\n' >"$src/spec v2.pdf"
cd "$cat" || exit 2
g() { git -c user.name=field -c user.email=field@example.com -c commit.gpgsign=false "$@"; }
plm() { "$R" "$@" 2>>"$work/stderr.txt"; }
tampered() { jq -r '[.error.details.report.faults[]?.code] | index("document_bytes_changed") != null'; }
fail() {
    echo "field: $1"
    cat "$work/stderr.txt"
    exit 2
}
g init -q -b main . || fail "git init failed"
plm init >/dev/null || fail "ryuplm init failed"
plm settings edit --scheme doc --scheme-kind document --pattern 'DOC-\d{4}' \
    --next-template 'DOC-{seq:4}' >/dev/null || fail "the document scheme failed"
DOC=$(plm document add "$src/spec.pdf" --next --title "Shim spec" --type specification |
    jq -r .result.document.id)
[ -n "$DOC" ] && [ "$DOC" != null ] || fail "document add failed"
D=documents/$(printf '%s' "$DOC" | cut -c1-2)/$DOC
g add -A && g commit -qm documents || fail "git commit failed"
seen=0
stale=0
undone=0
k=0
while [ "$k" -lt "$K" ]; do
    k=$((k + 1))
    printf 'tampered %s' "$k" >"$D/spec.pdf"
    [ "$(plm check | tampered)" = true ] && seen=$((seen + 1))
    g checkout -q -- "$D/spec.pdf"
    if [ "$(plm check | tampered)" = true ]; then
        stale=$((stale + 1))
        echo "field: round $k: the read after the restore still saw the tamper"
    fi
    plm document replace DOC-0001 "$src/spec v2.pdf" >/dev/null
    plm undo >/dev/null
    cmp -s "$src/spec.pdf" "$D/spec.pdf" && [ ! -e "$D/spec v2.pdf" ] && undone=$((undone + 1))
done
watch=$(plm daemon status | jq -c '[.. | objects | select(has("watch")) | .watch][0]')
echo "field: rounds=$K seen=$seen stale=$stale undone=$undone marker=${RYU_SESSION_WATCH_MARKER:-default}"
echo "field: watch=$watch"
plm daemon stop >/dev/null
cd / && rm -rf "$work"
