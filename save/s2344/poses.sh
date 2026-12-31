while pgrep -f "python3 -I /tmp/s2344/grid_far" >/dev/null; do sleep 10; done
cd /home/stonelyd/.coxswain/worktrees/01MB1DMXRHSB59HYRPHB7DEKNP/crates/ryukei; export RAYON_NUM_THREADS=1 N=8000
for v in nmain merged; do /tmp/s2344/zt_$v --nocapture > /tmp/s2344/zt8-$v.log 2>&1 || echo "nonzero $v"; done; echo POSES-DONE
