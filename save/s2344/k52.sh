. ~/.cargo/env; cd /tmp/fix-2352; S=/tmp/s2344
while pgrep -x -f "bash $S/g51.sh" >/dev/null; do sleep 20; done
git rev-parse HEAD; export PROPTEST_RNG_SEED=7275 CARGO_BUILD_JOBS=6 CARGO_TERM_COLOR=never RAYON_NUM_THREADS=2
grep -o '"name": "ryukei [1-5]", "args": "[^"]*"' /tmp/scr-2353/.github/workflows/bars.yml | sed 's/.*"name": "ryukei \([1-5]\)", "args": "\([^"]*\)"/\1 \2/' > $S/k52.parts
while read n args; do cargo test --release $args --no-fail-fast -- --test-threads=3 > $S/k52-$n.log 2>&1 < /dev/null; e=$?; echo "K52 part $n exit=$e $(grep -c '^test result: ok' $S/k52-$n.log) binaries ok, $(grep '^test result' $S/k52-$n.log | awk '{p+=$4; f+=$6} END {print p" passed "f" failed"}')"; grep -E "FAILED|panicked" $S/k52-$n.log | head -5; done < $S/k52.parts
echo K52-DONE
