bash /tmp/s2344/new3.sh v
cd /home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP/crates/ryukei
{ for p in graze steep touch near; do for f in 0 100; do echo $p $f; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo graze $f; done; } | xargs -P5 -L1 sh -c 'CORNER=1 PART=$0 FROM=$1 TO=$(($1+100)) SECS=100000 RAYON_NUM_THREADS=1 /tmp/s2344/rv_v2 --nocapture > /tmp/s2344/rvl-v2-$0-$1.log 2>&1 || echo "PART $0 $1 nonzero"'
N=2500 RAYON_NUM_THREADS=1 /tmp/s2344/zt_v2 --nocapture > /tmp/s2344/zt-v2.log 2>&1
echo V2-DONE
