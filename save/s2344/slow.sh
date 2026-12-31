. ~/.cargo/env; cd /tmp/gate-2344
while pgrep -f 's2344/v2\.sh' >/dev/null; do sleep 5; done
git checkout -q -f --detach c96bbd35c7e5f0e768d6c1bf8f9b1e7b17ba31b5; echo "head $(git rev-parse HEAD) $(git status -s | wc -l) changes"
export PATH=/tmp/s2344/bin:$PATH CARGO_BUILD_JOBS=3 RAYON_NUM_THREADS=4 RYUCAD_REQUIRE_CORPUS=1
cargo test -p ryucad --release --test corpus --no-run > /tmp/s2344/slow2-build.log 2>&1 || { echo SLOW-FAILED build; exit 1; }
# the Voron files are `builds` lines: slow_pinned's list is empty on this branch
cargo test -p ryucad --release --test corpus -- --include-ignored pinned_assemblies --nocapture > /tmp/s2344/slow2.log 2>&1; echo "SLOW-DONE exit=$?"
