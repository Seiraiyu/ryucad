S=/tmp/s2344; T=$1; shift; k=$1; shift; o=${OUT:-$S/out}; t0=$(date +%s)
case $k in
sw) PART=$2 PARTS=12 $S/$1_swallow --nocapture 2>&1 | grep -o "RVC.*\|panicked.*" > $o/sw-$1-$2;;
mt) PART=$2 PARTS=36 N=90000 $S/$1_mt --nocapture 2>&1 | grep -o "MT[0-9].*\|panicked.*" > $o/mt-$1-$2;;
meet) PART=$2/18 $S/$1_meet --nocapture > $o/$1mt-$2.log 2>&1;;
hash) SET=$1 PART=$3/6 $S/$2_hash --nocapture > $o/hs-$1-$2-$3.log 2>&1;;
tiny) PART=$2 N=18000 $S/$1_tiny --nocapture 2>&1 | grep -o "T[0-9].*\|panicked.*" > $o/ty-$1-$2.log;;
rt) PART=$2 N=12000 $S/$1_rt --nocapture 2>&1 | grep -o "T[0-9].*\|panicked.*" > $o/rt-$1-$2;;
zt) N=8000 $S/$1_t --nocapture > $o/zt8-$1.log 2>&1;;
rv) CORNER=1 PART=$1 FROM=$2 TO=$(($2+100)) SECS=100000 $S/$3_rv --nocapture > $o/rvl-$3-$1-$2.log 2>&1;;
l2) BODY=$2 PART=$3 PARTS=12 N=6000 SECS=100000 LO=50 HI=10000 DNM=1200 $S/$1_l2 --nocapture > $o/h2-$1-$2-$3 2>&1;;
aim) J2ALL=1 J2LIST=$S/aim.all SHARD=$2 PART=$2 OF=6 PARTS=6 N=15000 $S/$1_j2aim --nocapture 2>&1 | grep -a "^H \|panick" > $o/aim-$1-$2;;
box) J2ALL=1 J2LIST=/dev/null BODY=$2 PART=$3 PARTS=12 N=6000 LO=50 HI=10000 DNM=1200 SECS=100000 $S/$1_j2l2 --nocapture 2>&1 | grep -a "^H \|panick" | sed "s/^H L/H b$2 L/" > $o/box-$1-$2-$3;;
sph) mkdir -p $o/sph; KIND="$2${3:+ $3}" $S/$1_sph --nocapture > "$o/sph/$1 $2 $3" 2>&1;;
ord) mkdir -p $o/ord; FILE=$T/$2 N=30 $S/$1_ord --nocapture > $o/ord/$1-$(basename $2).log 2>&1;;
*) P=$1 $S/$3_$k --nocapture > $o/$3$2-$1.log 2>&1;; esac || echo "PART $k $* nonzero"
echo "TOOK $(($(date +%s)-t0)) s $k $*"
