#!/bin/sh
# The e2e summary (design 1606): one table from e2e.yml's leg records.
# Its first line, "e2e <product> <tag> at <sha12> — PASS|FAIL", is what a
# patch member cites with the run's URL. A missing leg, a check that
# never ran (-) or failed (FAIL...) fails it.
#
#   scripts/e2e-summary.sh RECORDS PRODUCT TAG SHA12 RELEASE_URL RELEASE_NOTE
#
# RECORDS holds e2e-<product>-<runner>/record.tsv (download-artifact's
# layout): lines of check<TAB>cell. Exit 0 for PASS, 1 for FAIL.
set -eu
records=$1 product=$2 tag=$3 sha=$4 url=$5 note=$6
legs="macos-latest ubuntu-latest ubuntu-24.04-arm windows-latest"
checks="installer fresh_shell skills smoke app_frame repros"

# cell LEG CHECK: the record's cell, or missing.
cell() {
    f="$records/e2e-$product-$1/record.tsv"
    v=""
    [ -f "$f" ] && v=$(awk -F '\t' -v k="$2" '$1 == k { print $2; exit }' "$f")
    echo "${v:-missing}"
}
label() {
    case "$1" in
        installer) echo installer ;;
        fresh_shell) echo "fresh shell" ;;
        skills) echo "skills stamped" ;;
        smoke) echo smoke ;;
        app_frame) echo "app frame" ;;
        repros) echo "repro scripts" ;;
    esac
}

fail=0
for leg in $legs; do
    for c in $checks; do
        case $(cell "$leg" "$c") in FAIL* | missing | -) fail=1 ;; esac
    done
done
verdict=PASS
[ "$fail" = 0 ] || verdict=FAIL

printf 'e2e %s %s at %s — %s\n\n' "$product" "$tag" "$sha" "$verdict"
printf 'release run: %s (%s)\n\n' "$url" "$note"
printf '| check |'
for leg in $legs; do printf ' %s |' "$leg"; done
printf '\n|---|'
for _ in $legs; do printf -- '---|'; done
printf '\n'
for c in $checks; do
    printf '| %s |' "$(label "$c")"
    for leg in $legs; do printf ' %s |' "$(cell "$leg" "$c")"; done
    printf '\n'
done
exit "$fail"
