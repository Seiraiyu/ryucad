cd $(dirname $0); mkdir -p mh
one(){ n=$(basename $1); n=${n%.st*p}; for l in 0.5 1 3 $(case $n in *print*) echo 1.5;; esac); do PLACES=100000 SLACK=1e-5 timeout 150 bin/thickm 1 20 $l $1 > mh/$n.$l 2>/dev/null || { echo "TIMEOUT $n $l"; rm -f mh/$n.$l; }; done; }
case ${1-} in one) one $2;; *) rm -f mh/*; ls bodies/*.step branch/crates/ryustep/tests/corpus/nist*.stp | xargs -P 4 -I{} sh $0 one {}; echo MARGIN5_DONE;; esac
