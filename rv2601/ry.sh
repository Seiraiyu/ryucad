export RYUEDA_NO_DAEMON=1 RAYON_NUM_THREADS=1; X=/tmp/rv-2241-target/release/ryueda
one(){ v=$1; P=/tmp/rv2601/w/$v; rm -rf /tmp/rv2601/w/$v; mkdir -p $P; cd $P; git init -q .; $X init > init.json 2>&1 </dev/null; $X import design /tmp/rv2601/k/$v/ryu_demo.kicad_pro > imp.json 2> imp.err </dev/null; r=$?; B=$(ls boards | head -1 | sed 's/\.json$//'); $X board drc $B > drc.json 2> drc.err </dev/null; echo "$v $r $?"; }
export -f one; export X; ls /tmp/rv2601/k | xargs -P 4 -I{} timeout 100 bash -c 'one {}'
