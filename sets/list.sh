for p in $(seq 0 35); do for v in $V; do echo mt $v $p; done; done
for p in 0 1 2 3 4 5 6 7 8 9 10 11; do for v in $V; do echo sw $v $p; done; done
# every line: kind and its arguments, one process each
for v in $V; do
for p in $(seq 0 34); do echo round $p nr $v; done; for p in $(seq 0 17); do echo corner $p cc $v; echo win $p nw $v; done
for p in graze steep touch near; do for f in 0 100; do echo rv $p $f $v; done; done; for f in 1000 1100 2000 2100 3000 3100; do echo rv graze $f $v; done
for s in held turned old; do for p in 0 1 2 3 4 5; do echo hash $s $v $p; done; done; echo zt $v; for p in $(seq 0 17); do echo meet $v $p; done
for p in 0 1 2 3 4 5; do echo tiny $v $p; echo rt $v $p; done
for b in 0 1 2 3; do for p in $(seq 0 11); do echo l2 $v $b $p; done; done
for r in 0.05 0.005; do for k in "sphere$r lat" "sphere$r mer" "sphere$r mix" "cyl$r ac" "cyl$r 70" "cyl$r 20" "cyl$r al" "torus$r out-r" "torus$r out-t" "torus$r top-r" "torus$r top-t" "torus$r in-r" "torus$r in-t" "cone$r"; do echo sph $v "$k"; done; done
for f in $(cd $1; ls corpus/*.stp data/occt/*.stp); do echo ord $v $f; done
done
for v in $V; do for p in 0 1 2 3 4 5; do echo aim $v $p; done; for b in 0 1 2 3; do for p in $(seq 0 11); do echo box $v $b $p; done; done; done
