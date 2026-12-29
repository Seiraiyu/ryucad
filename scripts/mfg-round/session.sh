#!/bin/sh
# Prepares one session of ryumfg's agent round (design 1809):
#   sh session.sh <round dir> <name> <ryucad release's folder> <brief.md>
# Makes <round dir>/<name> with an empty project, a logging ryucad (the
# board round's wrapper), the release's skills, the brief and env.sh.
set -eu
round=$1 name=$2 release=$3 brief=$4
here=$(cd "$(dirname "$0")" && pwd)
dir=$round/$name
[ ! -e "$dir" ] || { echo "$dir exists" >&2; exit 1; }
mkdir -p "$dir/bin" "$dir/project" "$dir/out"
cp "$here/../board-round/ryueda" "$dir/bin/ryucad"
chmod +x "$dir/bin/ryucad"
cat > "$dir/env.sh" <<ENV
export PATH="$dir/bin:\$PATH"
export ROUND_RYUCAD="$release/ryucad"
export ROUND_RYUCAD_LOG="$dir/calls.jsonl"
export RYUCAD_CONFIG_DIR="$dir/config"
export RYUCAD_RUNTIME_DIR="$dir/run"
export RYUCAD_CACHE_DIR="$dir/cache"
export RYUCAD_PARTICIPANT=round
ENV
. "$dir/env.sh"
"$ROUND_RYUCAD" skills install --dir "$dir/skills" >/dev/null
"$ROUND_RYUCAD" version > "$dir/version.json"
git -C "$dir/project" init -q
sed "s|{{DIR}}|$dir|g" "$here/$brief" "$here/rules.md" > "$dir/brief.txt"
echo "$dir/brief.txt"
