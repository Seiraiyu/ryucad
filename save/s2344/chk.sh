. ~/.cargo/env
while ! { [ "$(grep -c '^RESULT [ab]' /tmp/s2344/results.txt)" -ge 70 ] && [ "$(grep -c '^RESULT c-' /tmp/s2344/results.txt)" -ge 3 ] && [ -s /tmp/s2344/far/sum.txt ]; }; do sleep 30; done
cd /tmp/check-2344; export CARGO_BUILD_JOBS=5
cargo test -p ryukei -p ryustep -p ryuformats --release --no-run > /tmp/s2344/chk-build.log 2>&1 || { echo "CHK-BUILD FAILED"; exit 1; }
RAYON_NUM_THREADS=5 cargo test -p ryukei --release --test zz_count zz_count -- --nocapture > /tmp/s2344/chk-count.log 2>&1
bash /tmp/s2344/chk-a.sh & bash /tmp/s2344/chk-b.sh & wait
echo CHK-DONE
