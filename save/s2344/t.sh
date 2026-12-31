. ~/.cargo/env; export CARGO_BUILD_JOBS=4 CARGO_INCREMENTAL=0
cargo test -p ryukei --release --test lost_cuts a_turn > /tmp/s2344/t-new.log 2>&1; echo "T new $?"
grep -q 'pinches, m))' crates/ryukei/src/check/marked.rs && cp crates/ryukei/src/check/marked.rs /tmp/s2344/marked.v3 && sed -i 's/first_crossed(body, &flat, false, m)/first_crossed(body, \&flat, true, m)/' crates/ryukei/src/check/marked.rs
cargo test -p ryukei --release --test lost_cuts a_turn > /tmp/s2344/t-old.log 2>&1; echo "T old $?"
cp /tmp/s2344/marked.v3 crates/ryukei/src/check/marked.rs; echo T-DONE
