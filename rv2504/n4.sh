cd /tmp/rv-merge; export CARGO_TARGET_DIR=/tmp/rv-2267p-target CARGO_BUILD_JOBS=4; O=/tmp/rv2504/s4; mkdir -p $O; : > $O/done
while pgrep -x rustc >/dev/null; do sleep 5; done
nice -n 8 ~/.cargo/bin/cargo test --release -p ryukei --no-run > $O/b.txt 2>&1 || { echo "S4 ENDED no build"; exit; }
grep -oE "\(/tmp[^)]*\)" $O/b.txt | tr -d '()' > $O/list
cd crates/ryukei; export RAYON_NUM_THREADS=2
xargs -P 3 -I{} sh -c 'n=$(basename {} | sed "s/-[0-9a-f]*$//"); nice -n 8 {} --test-threads 1 > /tmp/rv2504/s4/$n.log 2>&1; echo "$n $?" >> /tmp/rv2504/s4/done' < $O/list
echo "S4 ENDED $(wc -l < $O/done) run, failed: $(awk '$2!=0' $O/done | paste -sd' ')"
