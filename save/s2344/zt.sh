. ~/.cargo/env; W=/home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP
build() { cp /tmp/s2344/zz_t.rs $2/crates/ryukei/tests/zz_t.rs; (cd $2; CARGO_BUILD_JOBS=3 cargo test -p ryukei --release --test zz_t --no-run > /tmp/s2344/ztb-$1.log 2>&1 || { echo "ZT-FAILED build $1"; exit 1; }; cp $(ls -t target/release/deps/zz_t-* | grep -v '\.d$'|head -1) /tmp/s2344/zt_$1; rm crates/ryukei/tests/zz_t.rs); }
build new $W & build main /tmp/base-2344 & wait
cd $W/crates/ryukei
for v in new main; do N=2500 RAYON_NUM_THREADS=1 /tmp/s2344/zt_$v --nocapture > /tmp/s2344/zt-$v.log 2>&1 & done; wait
echo ZT-DONE
