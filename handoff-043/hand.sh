#!/bin/bash
# By hand on a build of the release commit: #2266, #2270, #2261. Usage: hand.sh <new ryueda>
cd $HOME/rv2266-mine; . ./lib.sh; NEW=$1; W=/home/stonelyd/rv2266-mine/hand; rm -rf ${W:?}; mkdir $W; cd $W
bin() { ls -d $HOME/rv2266-mine/rel/$1/*/ryueda; }; B40=$(bin 0.4.0)
errs() { jq -c '[(.error.details//.result)|..|objects|select(.severity?=="error")|.code+" "+(.part//"")+" "+(.label//"")]|unique' ; }
chk() { local o; o=$("$1" --no-daemon release check); echo "ok=$(jq -c .ok <<<"$o") $(errs <<<"$o") $(jq -r 'select(.ok|not)|.error.code' <<<"$o")"; }
states() { "$1" --no-daemon release list | jq -c 'if .ok then [.result.parts[]|.part+":"+.state] else .error|{code,message} end' | cut -c1-260; }
one() { w=$1; E=$(bin $w); mkdir -p $w/brd; cd $w; git init -q
 (cd brd; board brd; q pdm init; q props set brd number=B-2; case $w in 0.1*|0.2*) ;; *) q props set main number=B-1;; esac)
 git add -A; git commit -qm base --no-verify
 case $w in 0.1*|0.2*) ;; *) (cd brd; q release propose main); git add -A; git commit -qm m --no-verify;; esac
 (cd brd; q release propose brd); git add -A; git commit -qm rel --no-verify
 echo "$w writer: $(cd brd; chk $E)"; echo "$w v0.4.0: $(cd brd; chk $B40)"; echo "$w NEW:    $(cd brd; chk $NEW) $(cd brd; states $NEW)"
 [ -z "$(git status --porcelain)" ] && echo "$w judged without a file changed" || echo "$w FILES CHANGED"
 cp -r ../$w ../$w-d; cp -r ../$w ../$w-b
 cd ../$w-d; (cd brd; q component add top --of ryu_test_r --id r9); git add -A; git commit -q --amend --no-edit --no-verify; echo "$w design changed under its record, NEW: $(cd brd; chk $NEW)"
 cd ../$w-b; (cd brd; q board place main --ops '[{"ref":"R3","at":["16mm","7mm"],"rotation":"0"}]'); git add -A; git commit -q --amend --no-edit --no-verify; echo "$w board changed under its record, NEW: $(cd brd; chk $NEW)"; }
for w in 0.1.0 0.2.0 0.3.0 0.3.1 0.3.2 0.4.0; do ( one $w ) > $w.log 2>&1 & done; wait; cat 0*.log
echo "== #2270"
git clone -q -b main $K/../old-releases/0.4.0.bundle pin; cd pin; E=$B40; P=$PWD
sync() { git add -A; git commit -qm "$1" --no-verify; git update-ref refs/remotes/origin/main main; }
(cd brd; q board create pin --design plain --rect 20,12 --id pin; q board place pin --ops '[{"ref":"R4","at":["10mm","6mm"],"rotation":"0"}]'; q props set pin number=B-pin); sync board; (cd brd; q release propose pin); sync release
mkdir -p brd/sub; n=0
for d in $P/brd $P $P/brd/sub /tmp; do n=$((n+1)); for b in $B40 $NEW; do v=new; [ $b = $B40 ] && v=0.4.0
 a=$(cd $d; $b --no-daemon -C $P/brd release check | errs)
 c=$(cd $d; export RYUEDA_RUNTIME_DIR=$W/rt$n$v; unset RYUEDA_NO_DAEMON; $b -C $P/brd release check | errs; $b -C $P/brd daemon status | jq -c '.ok'; $b -C $P/brd daemon stop >/dev/null)
 echo "$v from ${d#$W/}: in process $a; daemon $(echo $c)"; done; done
echo "== #2261"
cd $W; mkdir role; cd role; git init -q; E=$B40; board brd; q pdm init; jq '.properties.role={"type":"string"}' ryupdm.json > t && mv t ryupdm.json; q props set brd number=B-9; cat ryupdm.json | jq -c .
echo "0.4.0 list: $(states $B40)"; echo "NEW list: $(states $NEW)"
E=$NEW; q props set brd role=power number=B-9; $NEW --no-daemon props show brd 2>&1 | jq -c . | cut -c1-400; git add -A; git commit -qm x --no-verify; q props set main number=B-8; git add -A; git commit -qm y --no-verify; q release propose main; git add -A; git commit -qm m --no-verify; q release propose brd; git add -A; git commit -qm r --no-verify; echo "released with role: $(chk $NEW) $(states $NEW)"
echo HAND-DONE
