. ~/.cargo/env; S=/tmp/s2344; cd /home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP
while pgrep -x -f "bash $S/hash.sh" >/dev/null; do sleep 10; done
git rev-parse HEAD; export PROPTEST_RNG_SEED=7275 CARGO_BUILD_JOBS=6 CARGO_TERM_COLOR=never
cargo clippy -p ryukei --all-targets -- -D warnings 2>&1 | grep -E "^(error|warning)|-->|Finished"
cargo test -p ryu-doc --test release_only 2>&1 | grep "test result"
cargo test -p ryukei --release --lib --test lost_cuts --test booleans --test sections --test boolean_props --test tolerant_booleans --test tolerant_boolean_props --test blend_booleans --test general_booleans --test snug_fits --test seams --test fuzz_regressions --test determinism --no-run 2>&1 | grep Executable | sed 's/.*(\(.*\))/\1/' > $S/kfix.bins; wc -l < $S/kfix.bins; echo KFIX-BUILT
cd crates/ryukei; export RAYON_NUM_THREADS=1
xargs -P3 -I{} sh -c '../../{} --test-threads=2 > /tmp/s2344/kfix-$(basename {}).log 2>&1; e=$?; echo "$(basename {}) exit=$e $(grep "^test result" /tmp/s2344/kfix-$(basename {}).log | cut -c1-80)"' < $S/kfix.bins
echo KFIX-DONE
