#!/bin/sh
# #2264, #1778, #2312: a daemon sees every file a `git checkout` changes,
# however many at once, and neither starting nor stopping a watch hangs.
# Run as
#   sh 2264-many-changes.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work" RYUEDA_RUNTIME_DIR="$work/run"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache" RYUEDA_IDLE_TIMEOUT=60
trap '"$exe" daemon stop --all >/dev/null 2>&1 || true' EXIT
run() {
    out=$("$exe" "$@" 2>&1 | tr -d '\r') || true
    case "$out" in
        '{"ok":true'*) ;;
        *) echo "FAIL ryueda $*: $(printf '%s' "$out" | head -c 900)"; exit 1 ;;
    esac
}
export GIT_AUTHOR_NAME=e2e GIT_AUTHOR_EMAIL=e2e@example.com
export GIT_COMMITTER_NAME=e2e GIT_COMMITTER_EMAIL=e2e@example.com
mkdir p
cd p
git init -q -b main
git config core.autocrlf false
run --no-daemon init
run --no-daemon block create Main --id main
run --no-daemon design create Main --root main --id main
many=3000
nets() {
    awk -v n="$many" -v p="$1" 'BEGIN { for (i = 1; i <= n; i++) {
        f = sprintf("blocks/main/nets/n%04d.json", i)
        printf "{\n  \"format\": 1,\n  \"kind\": \"ryueda.net\",\n  \"name\": \"%s%d\"\n}\n", p, i > f
        close(f)
    } }'
}
mkdir -p blocks/main/nets
for b in A B; do
    git checkout -q -B "$b"
    nets "$b"
    git add -A
    git commit -q --no-verify -m "$b"
done
names() { run block show main; printf '%s' "$out" | jq -r '.result.nets[].name' | tr -d '\r' | cut -c1 | sort | uniq -c | tr -s ' ' | sed 's/^ //' | tr '\n' ' '; }
failed=0
for i in 1 2 3 4 5; do
    for b in A B; do
        git checkout -q "$b"
        got=$(names)
        if [ "$got" != "$many $b " ]; then
            echo "FAIL round $i: after checking out $b the daemon has: $got"
            failed=1
        fi
    done
done
[ "$failed" = 1 ] || echo "ok   ten checkouts of $many files, each seen whole"
# Watches started and stopped.
for _ in 1 2 3 4 5 6 7 8 9 10; do
    "$exe" daemon stop --all > /dev/null 2>&1 || true
    run block show main
done
echo "ok   ten daemons started and stopped"
exit "$failed"
