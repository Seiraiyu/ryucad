seq 0 17 | xargs -P4 -I{} sh -c 'P={} RAYON_NUM_THREADS=1 /tmp/s2344/win_outl --nocapture > /tmp/s2344/outl-{}.log 2>&1'; echo OUTL-ALL
