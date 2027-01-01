#!/bin/sh
# #2589: a 3D model whose meshing fails in passing is tried again, not left
# a placeholder until the daemon ends. A stand-in for ryucad counts how
# often it is run; it is a shell script, so Windows skips this. Run as
#   sh 2589-model-tried-again.sh <ryueda> [<app>]
# in an empty directory (scripts/e2e/ryueda/version.sh says how).
set -eu
exe=$1
case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*) echo "ok   skipped on Windows: the stand-in is a shell script"; exit 0 ;;
esac
work=$(pwd)
export GIT_CEILING_DIRECTORIES="$work" RYUEDA_RUNTIME_DIR="$work/run"
export RYUEDA_CONFIG_DIR="$work/config" RYUEDA_CACHE_DIR="$work/cache" RYUEDA_IDLE_TIMEOUT=120
export XDG_CACHE_HOME="$work/cache" RYUCAD_EXE="$work/ryucad"
trap '"$exe" daemon stop --all >/dev/null 2>&1 || true' EXIT
data=$(cd "$(dirname "$0")/../../../crates/ryueda/tests/data" && pwd)
cat > ryucad <<R
#!/bin/sh
echo "\$*" >> "$work/runs"
exit 1
R
chmod +x ryucad
: > runs
cp -R "$data/cli-fixtures/buck-board" p
cd p/board
mkdir -p library/models
cp "$data/models/box_2x2x1.step" library/models/
f=library/footprints/l_srn6045.json
jq '.models = [{"model": {"step": {"path": "library/models/box_2x2x1.step", "blake3": "df23bdf372f023f23c2f768f0c26658e4ffc7cd438baa2c310a44915e166c6c6"}}}]' "$f" > new.json
mv new.json "$f"
board=$(basename "$(ls -d boards/*/)")
out=$("$exe" board model3d "$board" 2>&1) || true
case "$out" in
    '{"ok":true'*) ;;
    *) echo "FAIL ryueda board model3d: $(printf '%s' "$out" | head -c 900)"; exit 1 ;;
esac
# Three more tries, a few seconds apart.
i=0
while [ "$i" -lt 25 ] && [ "$(grep -c mesh "$work/runs")" -lt 4 ]; do
    sleep 1
    i=$((i + 1))
done
n=$(grep -c mesh "$work/runs" || true)
if [ "$n" -ge 4 ]; then
    echo "ok   a model that failed was tried $n times"
else
    echo "FAIL a model that failed was tried $n times in $i s, not 4"
    exit 1
fi
