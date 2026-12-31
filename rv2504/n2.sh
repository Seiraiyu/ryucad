L=/tmp/rv2504; W=/tmp/rv-merge; T=/tmp/rv-2267p-target; export CARGO_BUILD_JOBS=4 CARGO_TARGET_DIR=$T; cd $W
for x in rv2504 rv2504b rv2504c; do cp $L/$x.rs crates/ryukei/tests/; done
S=$(for s in $(cat /tmp/rv2531/suites) corner_props chamfers tangent_unions general_props seam_props mirror; do [ -f crates/ryukei/tests/$s.rs ] && echo "--test $s"; done | sort -u)
nice -n 5 ~/.cargo/bin/cargo test --release -p ryukei --no-run --lib --test rv2504 --test rv2504b --test rv2504c $S > $L/b-n2.log 2>&1; echo "N2 BUILT $?"
for x in rv2504:rv rv2504b:rvb rv2504c:rvc; do cp $(grep -oE "$T/release/deps/${x%%:*}-[0-9a-f]+" $L/b-n2.log | tail -1) $L/${x##*:}-n2; done
rm crates/ryukei/tests/rv2504*.rs
grep -oE "\(/[^)]*deps/[a-z_0-9]+-[0-9a-f]+\)" $L/b-n2.log | tr -d '()' | grep -v rv2504 > $L/n2.list
