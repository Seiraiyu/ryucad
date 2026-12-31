. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; S=/tmp/s2344
for x in "fix-2504 NJ" "base-2344 BJ"; do set -- $x; cd /tmp/$1; T=crates/ryukei/tests; cp -r $S/j2/j2 $S/j2/zz_j2*.rs $T/; touch crates/ryukei/src/lib.rs
cargo test -p ryukei --release --test zz_j2rt --test zz_j2mt --test zz_j2sph --test zz_j2sw --test zz_j2aim --no-run -j5 2>&1 | grep '^error' -A9 | head -60
for t in rt mt sph sw aim; do b=$(ls -t $CARGO_TARGET_DIR/release/deps/zz_j2$t-* 2>/dev/null| grep -v '\.d$' | head -1); [ -n "$b" ] && cp $b $S/$2_$t; done; rm -r $T/j2 $T/zz_j2*.rs; git status --short; echo "built $2"; done; echo J2B-DONE; sleep 3
