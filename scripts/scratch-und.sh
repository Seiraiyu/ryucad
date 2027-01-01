# und.sh <new ryueda> <0.4.3 ryueda> <work dir>: ann and bob delete a board's two outlined texts, ann undoes; what 0.4.3 says of the board.
N=$1 O=$2 D=$3; mkdir -p $D/p && cd $D/p || exit 1; export RYUEDA_RUNTIME_DIR=$D/run GIT_CEILING_DIRECTORIES=$D; mkdir -p $D/run
$N init >/dev/null && $N block create Top --id top >/dev/null; $N design create Main --root top --id d >/dev/null
$N board create Main --design d --rect 26,20 --id main | head -c 300; echo
mkdir -p boards/main/drawings
for t in A:5 B:12; do n=${t%%:*}; cat > boards/main/drawings/rev_$n.json <<J
{"at":[10000000,${t##*:}000000],"format":4,"kind":"ryueda.board-drawing","layer":"silk.top","outline":{"polygons":[[[[0,0],[600000,0],[0,900000]]]],"size_nm":[1000000,1000000],"text":"REV $n","thickness_nm":150000},"rotation_mdeg":0,"size_nm":[1000000,1000000],"text":"REV $n","thickness_nm":150000,"type":"text"}
J
mv boards/main/drawings/rev_$n.json boards/main/drawings/rev_$(echo $n | tr AB ab).json; done
say() { echo "$1: board $(grep -o '"format": [0-9]*' boards/main/board.json), marked $(grep -c outlined_texts boards/main/board.json), texts $(grep -ho '"format": *[0-9]*' boards/main/drawings/* 2>/dev/null | tr '\n' ' ')"; echo "   0.4.3: $(RYUEDA_NO_DAEMON=1 $O board drc main 2>&1 | python3 -Ic 'import json,sys; v=json.load(sys.stdin); print((v.get("error") or {}).get("code") or ("ok, errors", v["result"].get("errors")))')"; }
$N board edit main --name Main >/dev/null; say marked
$N --as ann board drawing delete main rev_a >/dev/null; $N --as bob board drawing delete main rev_b >/dev/null; say deleted
$N --as ann undo | head -c 200; echo; say undone
$N daemon stop >/dev/null 2>&1
