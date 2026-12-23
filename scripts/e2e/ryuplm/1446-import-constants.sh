#!/bin/sh
# #1446 and #1445 (ryuplm 10.C): an import mapping sets a field to a
# constant ({"value": "buy"}) and leaves an incomplete AML group out with
# a warning ("aml": {"incomplete": "skip"}), so an ECAD export with maker
# data for some parts only imports through its mapping alone. v0.2.0
# refused the mapping (format 4).
#   sh 1446-import-constants.sh <ryuplm>
set -eu
exe=$1
export RYUPLM_NO_DAEMON=1 RYUPLM_RUNTIME_DIR="$PWD/run" RYUPLM_CONFIG_DIR="$PWD/config"
mkdir cat
cd cat
"$exe" init >/dev/null
"$exe" settings edit --scheme elec --pattern 'EL-\d{5}' --next-template 'EL-{seq:5}' >/dev/null
"$exe" settings edit --class electronic >/dev/null
mkdir -p imports
cat > imports/ecad.json <<'JSON'
{
  "aml": {"incomplete": "skip"},
  "class": "electronic",
  "fields": {
    "aml.0.manufacturer": {"from": "Manufacturer 1"},
    "aml.0.mpn": {"from": "Manufacturer Part Number 1"},
    "aml.0.status": {"from": "Lifecycle", "values": {"Production": "active"}},
    "description": {"from": "Description"},
    "make_buy": {"value": "buy"},
    "name": {"from": "Library Ref"}
  },
  "format": 4,
  "key": "Library Ref",
  "kind": "ryuplm.import",
  "numbers": "assign",
  "reader": {"delimiter": ",", "file": "ecad*.csv", "type": "csv"},
  "scheme": "elec"
}
JSON
printf '%s\r\n' \
    '"Library Ref","Description","Manufacturer 1","Manufacturer Part Number 1","Lifecycle"' \
    '"RES-0603-22R","Resistor, 22R, 0603","Ohmcraft Demo","OD-0603-22R","Production"' \
    '"CAP-0402-1U","Capacitor, 1u, 0402","","FD-0402-105","Production"' \
    '"CON-HDR-2X5","Header, 2x5, 1.27 mm","","","Production"' \
    '"IC-LDO-3V3","LDO regulator, 3.3 V","Silicon Demo","SD-LDO-33","Production"' > ecad-parts.csv
fail=0
# want TEXT WHAT: the last output holds TEXT.
want() {
    case "$out" in
        *"$1"*) echo "ok   $2" ;;
        *) echo "FAIL $2: $out"; fail=1 ;;
    esac
}
out=$("$exe" import run ecad ecad-parts.csv 2>&1) || true
want '"ok":true' "import run takes a format-4 mapping"
want '"aml_incomplete":{"count":2' "two incomplete AML groups left out, with a warning"
out=$("$exe" item list --text CAP-0402-1U 2>&1) || true
want '"EL-' "the part with an MPN and no maker is imported"
out=$("$exe" item show EL-00002 2>&1) || true
want '"make_buy":"buy"' "the constant is every row's make_buy"
exit "$fail"
