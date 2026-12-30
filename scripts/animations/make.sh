#!/bin/sh
# Makes ryucad's three animations: make.sh <ryucad> <new empty folder>.
# Made with ryucad v0.13.5, Python 3 with NumPy and Pillow, DejaVu Sans Mono.
# engine.py builds the model (ours, from nothing, by ryucad commands),
# explode.py saves its exploded view, film.py renders each frame with one
# `ryucad render` and joins them. film.py says what is done after ryucad.
set -eu
here=$(cd "$(dirname "$0")" && pwd); exe=$1; out=$2; mkdir -p "$out"
python3 "$here/engine.py" "$exe" "$out/engine"
python3 "$here/explode.py" "$exe" "$out/engine"
COLOURS=96 python3 "$here/film.py" "$exe" "$out/engine" "$out/ryucad-motion.gif" motion
COLOURS=96 python3 "$here/film.py" "$exe" "$out/engine" "$out/ryucad-section.gif" section
COLOURS=72 python3 "$here/film.py" "$exe" "$out/engine" "$out/ryucad-explode.gif" explode
"$exe" -C "$out/engine" daemon stop
