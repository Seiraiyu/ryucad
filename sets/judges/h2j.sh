# waits for h2all, then has both judges look at every row where main and the new head differ, one process a layout and kernel
S=/tmp/s2344; cd $S/j2; export RAYON_NUM_THREADS=1
while pgrep -f h2all.sh >/dev/null; do sleep 15; done
python3 $S/h2cmp.py | tee $S/h2cmp.out
awk '{print $2,$3}' $S/h2diff.txt | sort -u > h2d.none; rm -rf h2v; mkdir h2v
for b in 0 1 2 3; do awk -v b=$b '$1==b{print $2" "$3}' $S/h2diff.txt | sort -u > h2v/keys-$b; done
awk '{print $1,substr($2,1)}' $S/h2diff.txt | sed 's/ L/ /' | sort -u | while read b s; do echo N $b $s; echo B $b $s; done > jobsv; wc -l < jobsv
for b in 0 1 2 3; do sed -i 's/^\([0-9]\)/L\1/' h2v/keys-$b; done
xargs -P6 -L1 sh -c 'env PARTS=12 N=6000 LO=50 HI=10000 DNM=1200 J2LIST=h2v/keys-$1 BODY=$1 ONLY=$2 timeout 600 '$S'/$0J_l2 --nocapture 2>/dev/null | grep -a "J2 \|L2 " | sed "s/^/b$1 /" > h2v/$0-$1-$2' < jobsv
echo H2J-DONE; sleep 2
