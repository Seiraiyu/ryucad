. ~/.cargo/env
cd /tmp/gate-2344
na=$(grep -c '^run ' /tmp/s2344/a.sh); nb=$(grep -c '^run ' /tmp/s2344/b.sh)
while [ $(grep -c "^RESULT a-" /tmp/s2344/results.txt) -lt $((na)) ] && [ $(grep -c "^RESULT b-" /tmp/s2344/results.txt) -lt $((nb)) ]; do sleep 20; done
export RUST_TEST_THREADS=3 RAYON_NUM_THREADS=1 CARGO_BUILD_JOBS=3 PROPTEST_RNG_SEED=7275 RYUCAD_REQUIRE_CORPUS=1
export PATH=/tmp/s2344/bin:$PATH
run() { n=$1; shift; s=$(date +%s); "$@" > /tmp/s2344/c-$n.log 2>&1; r=$?; echo "RESULT c-$n exit=$r $(($(date +%s)-s))s $(grep -h '^test result' /tmp/s2344/c-$n.log | tr '\n' ' ' | cut -c1-200) :: $*" | tee -a /tmp/s2344/results.txt; }
run 0 cargo test -p ryucad --release --test determinism
run 1 cargo test -p ryucad --release --lib
run 2 cargo test -p ryucad --release --test corpus -- --nocapture
echo DONE-RC
