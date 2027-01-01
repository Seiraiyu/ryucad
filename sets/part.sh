# One part: `want` holds a job a line, `@` for the kernel, or `KIND k` for every job of that kind in list.sh. Both kernels, one after the other.
S=/tmp/s2344; T=$PWD/crates/ryustep/tests; R=$PWD/sets; OUT=$S/out-$1; export OUT RAYON_NUM_THREADS=1
chmod +x $S/*_*; mkdir -p $OUT
python3 -c 'print("\n".join(f"A{i} {o}" for i in range(15000) for o in "SIU"))' > $S/aim.all
V=@ bash $R/list.sh $T > all.items
while read -r l; do case $l in KIND*) grep "^${l#KIND } " all.items;; *) echo "$l";; esac; done < want > one.items
for v in B N; do sed "s/@/$v/" one.items | awk -v v=$v '{print NR, v, $0}'; done | sort -k1,1n -k2,2 | cut -d' ' -f3- > items
wc -l items; cd crates/ryukei
xargs -P4 -L1 sh $R/one.sh $T < ../../items
