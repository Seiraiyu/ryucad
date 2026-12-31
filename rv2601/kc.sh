for d in /p/k/*/; do kicad-cli pcb drc --severity-all --all-track-errors --format json -o $d/drc.json $d/ryu_demo.kicad_pcb >/dev/null 2>&1; echo "$(basename $d) $?"; done
