. ~/.cargo/env
for d in base gate; do (cd /tmp/$d-2344; CARGO_BUILD_JOBS=2 cargo test -p ryukei --release --test zz_round --no-run > /tmp/s2344/rb-$d.log 2>&1 || { echo RND-FAILED; exit 1; }; cp $(ls -t target/release/deps/zz_round-* | grep -v '\.d$'|head -1) /tmp/s2344/round_$d); done
for d in gate base; do seq 0 34 | xargs -P3 -I{} sh -c "P={} RAYON_NUM_THREADS=1 /tmp/s2344/round_$d --nocapture > /tmp/s2344/rnd-$d-{}.log 2>&1"; done; echo RND-DONE
