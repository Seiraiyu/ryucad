#!/bin/sh
# fuzz.yml's RUSTC_WRAPPER: ryueda and ryucad in four codegen units, every
# other crate as cargo-fuzz asks (#2145).
#
# cargo-fuzz puts -Ccodegen-units=1 in RUSTFLAGS, after a profile's flags,
# so a per-package `codegen-units` in fuzz/Cargo.toml does nothing, and
# its own --codegen-units is for every crate. rustc takes the last one it
# is given, so this appends it. Nothing else about the build changes.
rustc=$1
shift
name=
prev=
for a in "$@"; do
  if [ "$prev" = --crate-name ]; then name=$a; fi
  prev=$a
done
case "$name" in
  ryueda | ryucad) exec "$rustc" "$@" -Ccodegen-units=4 ;;
  *) exec "$rustc" "$@" ;;
esac
