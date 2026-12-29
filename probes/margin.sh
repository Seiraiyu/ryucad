cd $(dirname $0); mkdir -p mg
one(){ n=$(basename $1); n=${n%.st*p}; for l in 0.5 1 3 $(case $n in *print*) echo 1.5;; esac); do PLACES=100000 SLACK=1e-3 timeout 400 bin/thickm 1 20 $l $1 > mg/$n.$l 2>/dev/null || { echo "TIMEOUT $n $l"; rm -f mg/$n.$l; }; done; }
case ${1-} in one) one $2;; *) rm -f mg/*; ls bodies/*.step branch/crates/ryustep/tests/corpus/nist*.stp | xargs -P 4 -I{} sh $0 one {}; echo MARGIN_DONE;; esac
