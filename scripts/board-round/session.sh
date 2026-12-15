#!/bin/sh
# Prepares one board round session: `[ROUND_RYUCAD=<ryucad>
# ROUND_RYUCAD_PROJECT=<project>] sh session.sh <round dir> <project>
# <name> <ryueda> [<brief>]`. With ROUND_RYUCAD (the enclosure round,
# ryueda 9.D) the ryucad project is copied to <name>/enclosure and a
# logging ryucad goes on the PATH too. Copies a corpus project (from
# schematic_corpus's round_projects) into <round dir>/<name>/project, puts
# the logging wrapper on a PATH of its own, and writes the session's brief
# (brief.md, the breakout's, unless another is named: brief-buck.md for
# the buck) and the environment to run it under. The testbench round
# (ryueda 12.C) starts from `breakout-sim` with brief-sim.md, and keeps
# its runs' cache in <name>/cache (RYUEDA_CACHE_DIR), so no run is
# answered from another session's. The review round (ryueda 12.F) starts
# from `rp2040-review` with brief-review.md. With ROUND_SOURCE (the gate's
# import rounds, ryueda 11.F) that folder is copied to <name>/source,
# beside the project, and the brief's {{SOURCE}} names it.
set -eu
round=$1 project=$2 name=$3 real=$4 brief=${5:-brief.md}
here=$(cd "$(dirname "$0")" && pwd)
dir=$round/$name
[ ! -e "$dir" ] || { echo "$dir exists" >&2; exit 1; }
mkdir -p "$dir/bin"
cp -R "$project" "$dir/project"
rm -f "$dir/project/baseline.json"
cp "$here/ryueda" "$dir/bin/ryueda"
chmod +x "$dir/bin/ryueda"
if [ -n "${ROUND_SOURCE:-}" ]; then
    cp -R "$ROUND_SOURCE" "$dir/source"
fi
if [ -n "${ROUND_RYUCAD:-}" ]; then
    cp -R "$ROUND_RYUCAD_PROJECT" "$dir/enclosure"
    cp "$here/ryueda" "$dir/bin/ryucad"
    chmod +x "$dir/bin/ryucad"
fi
sed -e "s|{{PROJECT}}|$dir/project|g" -e "s|{{NOTES}}|$dir/notes.md|g" \
    -e "s|{{ENCLOSURE}}|$dir/enclosure|g" -e "s|{{SOURCE}}|$dir/source|g" \
    "$here/$brief" > "$dir/brief.txt"
cat > "$dir/env.sh" <<ENV
export PATH="$dir/bin:\$PATH"
export ROUND_RYUEDA="$real"
export ROUND_LOG="$dir/calls.jsonl"
export RYUEDA_CONFIG_DIR="$dir/config"
export RYUEDA_RUNTIME_DIR="$dir/run"
export RYUEDA_CACHE_DIR="$dir/cache"
export RYUEDA_PARTICIPANT=round
ENV
if [ -n "${ROUND_RYUCAD:-}" ]; then
    cat >> "$dir/env.sh" <<ENV
export ROUND_RYUCAD="$ROUND_RYUCAD"
export ROUND_RYUCAD_LOG="$dir/calls-ryucad.jsonl"
export RYUCAD_CONFIG_DIR="$dir/ryucad-config"
export RYUCAD_RUNTIME_DIR="$dir/ryucad-run"
export RYUCAD_CACHE_DIR="$dir/ryucad-cache"
export RYUCAD_PARTICIPANT=round
ENV
fi
echo "$dir"
