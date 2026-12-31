# rel.sh <head>: Switchwire and Voron 2.4 side by side on a release head
. ~/.cargo/env; S=/tmp/s2344; cd /tmp/base-2344; mkdir -p $S/rel
git checkout -q -f --detach $1 || { echo REL-FAILED checkout; exit 1; }
echo "head $(git rev-parse HEAD) $(git status -s | wc -l) changes"; grep -E '^(builds|slow)' crates/ryucad/tests/corpus/pinned.txt
export PATH=$S/bin:$PATH CARGO_BUILD_JOBS=6 RAYON_NUM_THREADS=3 RYUCAD_REQUIRE_CORPUS=1
cargo test -p ryucad --release --test corpus --no-run > $S/rel/build.log 2>&1 || { echo REL-FAILED build; exit 1; }
echo REL-BUILT
for f in Switchwire Voron_2.4; do ( RYUCAD_PINNED=$f cargo test -p ryucad --release --test corpus -- --include-ignored pinned_assemblies --nocapture > $S/rel/$f.log 2>&1; echo "REL $f exit=$?" ) & done; wait; echo REL-DONE
