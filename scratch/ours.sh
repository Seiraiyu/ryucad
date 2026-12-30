# ryueda's silk findings on the same boards. $1: the folder for the answers.
set -eu
out=$1; exe=$PWD/target/release/ryueda; corpus=$PWD/target/import-corpus
mkdir -p "$out"; export RYUEDA_NO_DAEMON=1 GIT_CEILING_DIRECTORIES="$RUNNER_TEMP"
for d in "$corpus"/*/; do
  [ -f "$d/PROJECT" ] || continue
  n=$(basename "$d"); w=$RUNNER_TEMP/w/$n; mkdir -p "$w"; cd "$w"
  "$exe" init >/dev/null
  "$exe" import design "$(cat "$d/PROJECT")" > "$out/$n.import.json"
  b=$(python3 -Ic 'import json,sys;print(json.load(open(sys.argv[1]))["result"]["boards"][0])' "$out/$n.import.json")
  "$exe" board drc "$b" > "$out/$n.json" || true
  test -s "$out/$n.json"
done
ls -l "$out"
