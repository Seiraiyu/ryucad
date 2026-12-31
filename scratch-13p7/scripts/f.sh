# f.sh <ryucad>: #2424's part and the two sphere poses, with a move out of the way
export RYUCAD_NO_DAEMON=1 RYUCAD_CACHE_DIR=$PWD/cache; X=$1
$X init --no-agents-md >/dev/null
$X part create p >/dev/null; $X materials set al --density "2700 kg/m^3" --default >/dev/null
$X feature add p cone --param radius=10mm --param height=9.5mm >/dev/null
$X feature add p box --param x=30mm --param y=30mm --param z=78mm --origin=-28.257073112180112mm,-15mm,-17.38007617423931mm --z=0.72499950246935629,0,0.68874938941474628 --x=0.68874938941474628,0,-0.72499950246935629 >/dev/null
$X feature add p boolean --op unite --target cone-1 --tool box-1 >/dev/null
echo "2424: $($X mass p)" | cut -c1-900
