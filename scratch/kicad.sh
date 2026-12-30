# KiCad's DRC as the project sets it (drc.json), and with its silk checks on.
set -eu
sh scripts/fetch-import-corpus.sh
out=$PWD/silk-out; mkdir -p "$out"
export HOME=$PWD/target/import-corpus/.src/home
for d in target/import-corpus/*/; do
  [ -f "$d/PROJECT" ] || continue
  n=$(basename "$d"); pro=$(cat "$d/PROJECT"); src=$(dirname "$pro")
  cp "$d/drc.json" "$out/$n.asis.json"
  copy=$(dirname "$src")/silk-$n; rm -rf "$copy"; cp -r "$src" "$copy"
  p=$copy/$(basename "$pro")
  python3 -I - "$p" "$out/$n.pro.json" <<'P'
import json,sys
d=json.load(open(sys.argv[1])); ds=d["board"]["design_settings"]
sev=ds.setdefault("rule_severities",{})
keys=["silk_overlap","silk_over_copper","silk_edge_clearance"]
json.dump({"severities":{k:sev.get(k) for k in keys},"min_silk_clearance":ds.get("rules",{}).get("min_silk_clearance")},open(sys.argv[2],"w"))
for k in keys: sev[k]="warning"
json.dump(d,open(sys.argv[1],"w"))
P
  kicad-cli pcb drc --format json --severity-all --units mm -o "$out/$n.on.json" "${p%.kicad_pro}.kicad_pcb" || true
  test -s "$out/$n.on.json"
done
ls -l "$out"
