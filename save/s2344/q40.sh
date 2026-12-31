. ~/.cargo/env; S=/tmp/s2344; v=$1; dir=$2; head=$3; cd $dir; git checkout -q -f --detach $head || { echo Q40-FAILED; exit 1; }
O=$S/q40-$v; mkdir -p $O; echo "$v $(git rev-parse HEAD) $(git status -s|wc -l)"
cp $S/zz-final/zz_win.rs $S/zz_corner.rs $S/rv44.rs $S/zz_t.rs crates/ryukei/tests/
CARGO_BUILD_JOBS=3 cargo test -p ryukei --release --test zz_win --test zz_corner --test rv44 --test zz_t --no-run > $O/b.log 2>&1 || { echo "Q40-FAILED build $v"; exit 1; }
b() { ls -t target/release/deps/$1-* | grep -v '\.d$'|head -1; }
for t in zz_win zz_corner rv44 zz_t; do cp $(b $t) $O/$t.bin; done; rm crates/ryukei/tests/zz_*.rs crates/ryukei/tests/rv44.rs
echo "Q40 built $v"; export RAYON_NUM_THREADS=1; cd crates/ryukei
{ for p in 2 9 11 12 14; do echo win $p; echo corner $p; done; for x in near:101 steep:1 steep:2 steep:10 steep:71 steep:101; do echo rv $x; done; echo pose 0; } | O=$O xargs -P3 -L1 sh -c 'case $0 in
 win|corner) P=$1 $O/zz_$0.bin --nocapture > $O/$0-$1.log 2>&1;;
 rv) p=${1%:*}; f=${1#*:}; CORNER=1 PART=$p FROM=$f TO=$((f+1)) SECS=100000 $O/rv44.bin --nocapture > $O/rv-$p-$f.log 2>&1;;
 pose) ONLY=/tmp/s2344/v0135/only.txt N=8000 $O/zz_t.bin --nocapture > $O/pose.log 2>&1;; esac || echo "PART $0 $1 nonzero"'
echo "Q40-DONE $v"
