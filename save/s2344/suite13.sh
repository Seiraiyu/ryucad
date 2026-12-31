. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target RAYON_NUM_THREADS=6 S=/tmp/s2344 PROPTEST_RNG_SEED=7275
export RYUCAD_CORPUS=/tmp/base-2344/target/corpus RYUCAD_REQUIRE_CORPUS=1
while pgrep -f aim13r.sh >/dev/null; do sleep 10; done
cd /tmp/pick-2504; rm -rf $S/su13; mkdir $S/su13; git log -1 --format=%H; touch crates/ryukei/src/lib.rs
for c in ryukei "ryustep -p ryuformats"; do n=${c%% *}; timeout 7000 cargo test --release --no-fail-fast -p $c -j6 -- --test-threads 6 > $S/su13/$n.log 2>&1; echo "$n exit $? $(grep -c '^test result: ok' $S/su13/$n.log) ok, bad: $(grep -E '^test .*FAILED|^error' $S/su13/$n.log | tr '\n' ';' | cut -c1-600)"; done
T=$(cd crates/ryucad/tests; ls *.rs | sed 's/.rs$//' | grep -vE '^(corpus|scale_bar)$' | sed 's/^/--test /' | tr '\n' ' ')
timeout 9000 cargo test --release --no-fail-fast -p ryucad --lib $T -j6 -- --test-threads 6 > $S/su13/ryucad.log 2>&1; echo "ryucad exit $? $(grep -c '^test result: ok' $S/su13/ryucad.log) ok, bad: $(grep -E '^test .*FAILED|^error' $S/su13/ryucad.log | tr '\n' ';' | cut -c1-900)"
timeout 5000 cargo test --release --no-fail-fast -p ryucad --test corpus -j6 -- --nocapture --skip pinned > $S/su13/corpus.log 2>&1; echo "corpus exit $? $(grep '^test result' $S/su13/corpus.log)"
git status --short; echo SUITE13-DONE; sleep 2
