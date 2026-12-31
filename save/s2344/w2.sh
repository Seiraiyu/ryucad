. /tmp/s2344/env.sh; export CARGO_TARGET_DIR=/tmp/base-2344/target; S=/tmp/s2344
for x in "fix-2504 NAW" "base-2344 BAW"; do set -- $x; cd /tmp/$1; cp $S/zz_aimw.rs crates/ryukei/tests/; touch crates/ryukei/src/lib.rs; cargo test -p ryukei --release --test zz_aimw --no-run -j5 2>&1 | grep '^error' -A9; cp $(ls -t $CARGO_TARGET_DIR/release/deps/zz_aimw-* | grep -v '\.d$' | head -1) $S/$2; rm crates/ryukei/tests/zz_aimw.rs; git status --short; done
cd $S/aim2; mkdir -p w; rm -f w/*
python3 -I - <<'P'
src=open('/tmp/s2344/aimcmp.py').read().split("c=collections")[0]; exec(src)
ks=sorted({k[0] for k in N if N[k]!=B[k] or L[k]!=N[k] or (N[k]!='refused' and PN[k][0])}); open('w/list','w').write(' '.join(map(str,ks))); print(len(ks),'layouts')
P
for v in NAW BAW; do for i in 0 1 2 3 4 5 6 7 8 9; do echo $v $i; done; done | RAYON_NUM_THREADS=1 xargs -P5 -L1 sh -c 'PTS=20000 LIST=$PWD/w/list SHARD=$1 OF=10 '$S'/$0 --nocapture > w/$0.$1 2>&1'
echo W2-DONE; sleep 3
