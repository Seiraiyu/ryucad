# the swap of #2546 (empty, uncut) in the 8 test files: build with it, put the file back, run each three ways
. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/fix-2546/target RAYON_NUM_THREADS=2; cd /tmp/fix-2546; F=crates/ryukei/src/boolean/mod.rs; O=/tmp/s2344/mu46; rm -rf $O; mkdir $O; B="tolerant_booleans seams booleans boolean_props thin snug_fits mirror fuzz_regressions"
python3 - <<'P'
import re
p='/tmp/fix-2546/crates/ryukei/src/boolean/mod.rs'; s=open(p).read(); a='crate::work::run(work, |m| boolean_in(key, op, target, tools, m))'; assert s.count(a)==1,s.count(a)
open(p,'w').write(s.replace(a,'''{ let r = crate::work::run(work, |m| boolean_in(key, op, target, tools, m));
match (std::env::var("RYUKEI_MUT").as_deref(), r) {
    (Ok("empty"), Ok((_, j))) => Ok((Body::new(), j)),
    (Ok("uncut"), Ok((_, j))) => Ok((target.clone(), j)),
    (Ok("panic"), Ok(_)) => panic!("MUT"),
    (_, r) => r,
} }'''))
P
cargo test --release -p ryukei --no-run -j3 $(for b in $B; do echo --test $b; done) > $O/build.log 2>&1; for b in $B; do cp $(grep -o "target/release/deps/$b-[0-9a-f]*" $O/build.log | head -1 | sed 's#^#/tmp/fix-2546/#') $O/$b; done
git checkout $F; git status --short $F; touch crates/ryukei/src/lib.rs; ls $O
cd crates/ryukei; for b in $B; do for m in panic empty uncut; do echo $b $m; done; done | xargs -P3 -L1 sh -c 'RYUKEI_MUT=$1 timeout 1200 '$O'/$0 --test-threads 2 > '$O'/$0.$1.log 2>&1'
python3 - <<'P'
import re
O='/tmp/s2344/mu46/'
for b in "tolerant_booleans seams booleans boolean_props thin snug_fits mirror fuzz_regressions".split():
    r={m:dict(re.findall(r'^test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)',open(f'{O}{b}.{m}.log',errors='replace').read(),re.M)) for m in('panic','empty','uncut')}
    print(b,{m:len(v) for m,v in r.items()})
    for t,v in r['panic'].items():
        if v=='FAILED':
            p=[m for m in('empty','uncut') if r[m].get(t)!='FAILED']
            if p: print('  PASSES',t,p)
P
git -C /tmp/fix-2546 status --short; echo MUT46-DONE; sleep 2
