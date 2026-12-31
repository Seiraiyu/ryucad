S=/tmp/s2344; rm -f $S/BJ_* $S/NJ_*; bash $S/j2b.sh; cd $S/j2; rm -rf out; mkdir out; export RAYON_NUM_THREADS=1

for k in aim rt mt sph sw; do split -n r/10 $k.keys out/$k.k.; done
for v in BJ NJ; do for f in $(cd out; ls | grep '\.k\.'); do echo $v $f; done; done > jobs
xargs -P5 -L1 sh -c 'k=${1%%.*}; sd=out/$1.seeds; case $k in rt) sed "s/^T\([0-9]*\)k.*/\1/" out/$1 | sort -u > $sd;; aim) sed "s/^A\([0-9]*\) .*/\1/" out/$1 | sort -u > $sd;; mt) sed "s/MT\([0-9]*\) .*/\1/" out/$1 | sort -u > $sd;; *) cp none $sd;; esac; OF=1 J2LIST=out/$1 PART=0 PARTS=1 N=100000 JPTS=none LIST=$sd '$S'/$0_$k --nocapture 2>&1 | grep -a "^J2\|panick" > out/$0-$1' < jobs
echo J2R-DONE; sleep 3
