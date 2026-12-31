. ~/.cargo/env; S=/tmp/s2344; cd /tmp/fix-2351; export CARGO_BUILD_JOBS=2 CARGO_TERM_COLOR=never
# X-: main before #2413 with #2445 = fix-2351's head
cp $S/zz_meet.rs crates/ryukei/tests/; cargo test -p ryukei --release --test zz_meet --no-run > $S/m-P.log 2>&1 || { echo MX-FAILED; exit 1; }
cp $(ls -t target/release/deps/zz_meet-* | grep -v '\.d$' | head -1) $S/P_meet; rm crates/ryukei/tests/zz_meet.rs
while pgrep -x -f "bash /tmp/s2344/mz2.sh" >/dev/null; do sleep 5; done
export RAYON_NUM_THREADS=1; cd crates/ryukei; seq 0 5 | xargs -P6 -I{} sh -c 'PART={}/18 /tmp/s2344/P_meet --nocapture > /tmp/s2344/Pmt-{}.log 2>&1'; echo MX-DONE
