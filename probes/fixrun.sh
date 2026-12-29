# every row with the corners' tolerance counted: fx at 1 %, fz at 0.001 %
cd $(dirname $0); mkdir -p fx fz
one(){ n=$(basename $2); n=${n%.st*p}; for l in 0.5 1 3 $(case $n in *print*) echo 1.5;; esac); do PLACES=100000 SLACK=$3 timeout 300 bin/thickf 1 20 $l $2 > $1/$n.$l 2>/dev/null || { echo "TIMEOUT $1 $n $l"; rm -f $1/$n.$l; }; done; }
case ${1-} in one) one $2 $4 $3;; *) rm -f fx/* fz/*; for d in "fx 1e-2" "fz 1e-5"; do ls bodies/*.step branch/crates/ryustep/tests/corpus/nist*.stp | xargs -P 4 -I{} sh $0 one $d {}; done; echo FIXRUN_DONE;; esac
