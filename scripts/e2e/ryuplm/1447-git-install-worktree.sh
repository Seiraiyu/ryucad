#!/bin/sh
# #1447 and #1676 (ryuplm 10.B): `git install` from a linked worktree with a
# relative -C registers the drivers. v0.2.0 skipped with binary_in_checkout
# for every binary, as if it were built in that checkout.
#   sh 1447-git-install-worktree.sh <ryuplm>
set -eu
exe=$1
top=$PWD
export HOME="$top" GIT_CONFIG_NOSYSTEM=1 RYUPLM_NO_DAEMON=1 \
    RYUPLM_RUNTIME_DIR="$top/run" RYUPLM_CONFIG_DIR="$top/config"
unset GIT_CONFIG_GLOBAL || true
g() { git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false "$@"; }
mkdir -p repos/w
(cd repos/w && g init -q -b main && g commit -q --allow-empty -m x && g worktree add -q "$top/w1")
mkdir w1/plm
out=$(cd w1 && "$exe" -C plm git install 2>&1) || true
fail=0
case "$out" in
    *'"skipped"'*) echo "FAIL git install skipped: $out"; fail=1 ;;
    *'"merge.ryuplm.driver"'*) echo "ok   git install from a linked worktree registers the driver" ;;
    *) echo "FAIL git install: $out"; fail=1 ;;
esac
if grep -q '\[merge "ryuplm"\]' repos/w/.git/config; then
    echo "ok   the driver is in the clone's config"
else
    echo "FAIL the driver is not in the clone's config"; fail=1
fi
exit "$fail"
