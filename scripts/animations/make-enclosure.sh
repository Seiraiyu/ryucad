#!/bin/sh
# Makes ryueda-enclosure.gif and ryueda-enclosure-move.gif: make-enclosure.sh <ryucad> <ryueda> <KiCad 9.0.9 libraries> <new folder>.
# Run it inside a checkout of this repository. Made with ryucad v0.13.5, ryueda
# v0.4.1, Python 3 with NumPy and Pillow, DejaVu Sans Mono.
#
# The board is the RP2040 board of ryueda's own tests, which follows
# CIRCUITSTATE's Mitayi-Pico-D1 (MIT), here made larger with four mounting
# holes. Its parts' 3D models are KiCad's (CC-BY-SA 4.0 with KiCad's library
# exception): scripts/fetch-kicad.sh fetches them into target/kicad, and none
# is committed. Credit both wherever the picture is credited. The micro-USB
# connector and the enclosure are ours.
#
# enclosure_board.py makes the board, enclosure_case.py reads each part's place
# from the file `ryueda board mcad` writes and builds the enclosure around it,
# enclosure_film.py renders each frame with one `ryucad render`.
#
# The second loop: enclosure_move.py removes the red LED's tracks, places it at
# the board's top edge and routes it again, with no DRC error. In
# enclosure_move_film.py the LED's jump is a cross-fade between the two boards;
# the opening's slide is a rebuild per frame, the script setting D3's place.
set -eu
here=$(cd "$(dirname "$0")" && pwd); repo=$(git rev-parse --show-toplevel)
ryucad=$(realpath "$1"); ryueda=$(realpath "$2"); kicad=$(realpath "$3"); mkdir -p "$4"; out=$(realpath "$4")
# Skipped when the folder already has them: it routes a second board too, so it is slow.
[ -d "$out/rounds/rp2040" ] || (cd "$repo" && RYUEDA_ROUND_OUT="$out/rounds" cargo test --release -p ryueda --test schematic_corpus -- --ignored round_projects)
cat > "$out/dump.rs" <<EOF
#[path = "$repo/crates/ryueda/tests/support/rp2040_board.rs"]
mod rp2040_board;
fn main() { for c in rp2040_board::script() { print!("{}\x1e", c.join("\x1f")); } }
EOF
(cd "$repo" && rustc --edition 2024 -A warnings -o "$out/dump" "$out/dump.rs"); "$out/dump" > "$out/script.bin"
board="$out/rounds/rp2040"
python3 "$here/replay.py" "$ryueda" "$board" "$out/script.bin"
python3 "$here/enclosure_board.py" "$ryueda" "$board" "$kicad"
"$ryueda" -C "$board" board mcad pico --out "$out/mcad" > /dev/null; "$ryueda" -C "$board" daemon stop
python3 "$here/enclosure_case.py" "$ryucad" "$out/product" "$out/mcad/pico.pcba.json" > /dev/null
python3 "$here/enclosure_film.py" "$ryucad" "$out/product" "$out/ryueda-enclosure.gif"
cp -r "$board" "$out/moved"; python3 "$here/enclosure_move.py" "$ryueda" "$out/moved"
"$ryueda" -C "$out/moved" board mcad pico --out "$out/mcad-moved" > /dev/null; "$ryueda" -C "$out/moved" daemon stop
python3 "$here/enclosure_move_film.py" "$ryucad" "$out/product" "$out/mcad-moved/pico.pcba.json" 40,23.1 "$out/ryueda-enclosure-move.gif"
"$ryucad" -C "$out/product" daemon stop
