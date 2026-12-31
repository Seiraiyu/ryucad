O=$(ls -d /home/stonelyd/rv2266-mine/rel/0.2.0/*/ryueda); N=$(ls -d /home/stonelyd/rv2266-mine/rel/0.4.0/*/ryueda); K=/home/stonelyd/.coxswain/worktrees/01MAZRZ1CGYQ34AT495GT96HVK/crates/ryueda/tests/data/kicad
export RYUEDA_NO_DAEMON=1 HOME=/home/stonelyd/rv2266-mine/home XDG_CACHE_HOME=/home/stonelyd/rv2266-mine/home/c GIT_CONFIG_NOSYSTEM=1; mkdir -p $HOME
git config --global user.email a@example.com; git config --global user.name a; git config --global init.defaultBranch main
eda() { "$E" --no-daemon "$@"; }
q() { o=$(eda "$@") || { echo "FAIL [$*]: $(echo "$o" | jq -c '.error|{code,message}' | cut -c1-330)" >&2; return 1; }; }
imp() { cp -R $K kicad; q import kicad kicad/symbols/Ryu_Test.kicad_sym kicad/footprints/Ryu_Test.pretty; rm -rf kicad; }
board() { q init; imp; q rail add VIN --id vin --voltage "5 V"; q rail add GND --id gnd; q block create Divider --id top
 for c in r1 r2 r3; do q component add top --of ryu_test_r --id $c; done; q net add top OUT --id out
 q connect top/r1/1 rail:VIN; q connect top/r1/2 OUT; q connect top/r2/1 OUT; q connect top/r2/2 rail:GND; q connect top/r3/1 rail:VIN; q connect top/r3/2 rail:GND
 q design create Divider --root top --id $1; q board create Main --design $1 --rect 20,12 --id main
 q board place main --ops '[{"ref":"R1","at":["4mm","6mm"],"rotation":"0"},{"ref":"R2","at":["10mm","6mm"],"rotation":"0"},{"ref":"R3","at":["16mm","6mm"],"rotation":"0"}]'
 q board track add main --ops '[{"net":"rail:vin","layer":"top","width":"0.25mm","path":["R1/1",["3mm","9mm"],["15mm","9mm"],"R3/1"],"id":"tvin"},{"net":"out","layer":"top","width":"0.25mm","path":["R1/2","R2/1"],"id":"tout"},{"net":"rail:gnd","layer":"top","width":"0.25mm","path":["R2/2",["11mm","3mm"],["17mm","3mm"],"R3/2"],"id":"tgnd"}]'; }
sum() { jq -c '(.error.details.report // .result) as $r | {ok, err:.error.code, schema:$r.schema, errors:$r.errors, warnings:$r.warnings, codes:([$r|..|objects|select(.severity=="error")|.code]|group_by(.)|map("\(.[0])x\(length)"))}'; }
