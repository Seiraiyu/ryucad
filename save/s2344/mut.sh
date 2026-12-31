. /tmp/s2344/env.sh; D=/tmp/s2344/mut; mkdir -p $D; cd /tmp/base-2344
python3 - <<'P'
p='crates/ryukei/src/boolean/mod.rs'; s=open(p).read()
s=s.replace("""    crate::work::run(work, |m| boolean_in(key, op, target, tools, m))
}""","""    let r = crate::work::run(work, |m| boolean_in(key, op, target, tools, m));
    match (std::env::var("RYUKEI_MUT").as_deref(), r) {
        (Ok("empty"), Ok((_, j))) => Ok((Body::new(), j)),
        (Ok("uncut"), Ok((_, j))) => Ok((target.clone(), j)),
        (Ok("panic"), Ok(_)) => panic!("MUT"),
        (_, r) => r,
    }
}""",1); open(p,'w').write(s)
P
git diff --stat
T="booleans boolean_props boolean_names boolean_corpus tolerant_booleans tolerant_boolean_props general_booleans general_boolean_props lost_cuts snug_fits unite_props tangent_unions sheet_booleans sheet_boolean_props blend_booleans thin fuzz_regressions seams mirror work"
nice cargo test -j4 -p ryukei --release $(for t in $T; do echo --test $t; done) --no-run 2>&1 | grep "^error\|Executable" > $D/build.log
cat $D/build.log | grep ^error
sed -n 's/.*tests\/\(.*\)\.rs (\(.*\))/\1 \2/p' $D/build.log | while read t b; do cp /tmp/base-2344/$b $D/$t; done
git checkout -q crates/ryukei/src/boolean/mod.rs; touch crates/ryukei/src/lib.rs; git status --short
cd crates/ryukei; export RAYON_NUM_THREADS=1
for m in panic empty uncut; do for t in $T; do echo "$m $t"; done; done | nice xargs -P3 -L1 sh -c 'RYUKEI_MUT=$0 timeout 900 '$D'/$1 --test-threads=1 2>&1 | grep "^test " > '$D'/$0-$1.txt; [ ${PIPESTATUS:-0} = 0 ]; true'
echo MUT-DONE
