# Task 3: every body at 0.5, 1 and 3 mm (and 1.5 for the printed ones); then other angles; then bytes on 1 and 8 threads.
cd $(dirname $0); mkdir -p t2
B="bodies/*.step branch/crates/ryustep/tests/corpus/nist*.stp"
one(){ n=$(basename $1); n=${n%.st*p}; l=0.5,1,3; case $n in *print*) l=0.5,1,1.5,3;; esac
 timeout 1500 bin/thickf 1 20 $l $1 > t2/$n.a20 2>t2/$n.err || echo "FAILED $n $?"
 timeout 1500 bin/thickf 1 10 $l $1 > t2/$n.a10 2>>t2/$n.err; timeout 1500 bin/thickf 1 30 $l $1 > t2/$n.a30 2>>t2/$n.err
 BYTES=1 bin/thickf 1 20 $l $1 2>/dev/null | md5sum > t2/$n.m1;  BYTES=1 bin/thickf 8 20 $l $1 2>/dev/null| md5sum > t2/$n.m8; cmp -s t2/$n.m1 t2/$n.m8 || echo "BYTES DIFFER $n"; }
case ${1-} in one) one $2;; *) rm -f t2/*; ls $B | nice xargs -P 4 -I{} sh $0 one {}; echo THICKF_DONE;; esac
