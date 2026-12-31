# the corner sweep, the 3,564 sweep and the round-number set, six at a time
T=${1:-n}
cd /home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP/crates/ryukei
{ for p in $(seq 0 17); do echo corner $p cc; done; for p in $(seq 0 34); do echo round $p nr; done; for p in $(seq 0 17); do echo win $p nw; done; } |
 xargs -P2 -L1 sh -c 'P=$1 RAYON_NUM_THREADS=1 /tmp/s2344/'$T'_$0 --nocapture > /tmp/s2344/'$T'$2-$1.log 2>&1 || echo "PART $0 $1 exit nonzero"; echo "done $0 $1"'
echo NEW3-DONE
