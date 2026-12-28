#!/bin/sh
# Drives a built ryueda binary through a short agent session: the agent
# skills printed and installed, a project,
# the committed KiCad test library imported (a dry run, then for real), a
# small design (rails, a block, three resistors wired between them, a
# net of its own), its netlist, ERC and check, a library component
# released (PDM) in a repository of its own, undo and redo through the
# daemon, the activity log, a board placed, routed, checked, rendered and
# exported (IPC-2581 too, and its PCBA written and checked), made four
# layers with a track on in1 and exported again, a
# part turned over to the bottom and back, a ground plane poured and
# deleted, a track deleted and undone through the ratsnest, a footprint
# drawn by ops, rendered, linted and deleted, the board released and
# packaged from its official commit and the package verified, an RC
# testbench run and its measure passed, the daemon's status and stop, and
# a run in process.
#
#   scripts/smoke-ryueda.sh path/to/ryueda [path/to/kicad] [path/to/ryueda-app]
#
# The KiCad files default to crates/ryueda/tests/data/kicad beside this
# script; they are copied into the project and named by relative paths, so
# no path is translated on Windows.
# With the app, its --smoke frame is drawn on the session's project; no adapter is a skip unless RYUEDA_REQUIRE_GPU=1.
set -eu

exe=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
kicad=${2:-$(dirname "$0")/../crates/ryueda/tests/data/kicad}
kicad=$(cd "$kicad" && pwd)
# Where the small board's PCBA is copied for ryucad's smoke test
# (full.yml), made absolute before the session's cd.
mcad_out=""
if [ -n "${RYUEDA_SMOKE_MCAD:-}" ]; then
    mkdir -p "$RYUEDA_SMOKE_MCAD"
    mcad_out=$(cd "$RYUEDA_SMOKE_MCAD" && pwd)
fi
app=""
if [ -n "${3:-}" ]; then
    app=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
fi
work=$(mktemp -d)
# no repository above the smoke project (#1004)
export GIT_CEILING_DIRECTORIES="$work"
trap 'rm -rf "$work"' EXIT
mkdir "$work/project"
cp -R "$kicad" "$work/project/kicad"
cd "$work/project"
export RYUEDA_RUNTIME_DIR="$work/run" RYUEDA_IDLE_TIMEOUT=60 RYUEDA_CONFIG_DIR="$work/config"
# Caches of the session's own (testbench runs among them): none of this
# machine's is read, and none is left behind.
export RYUEDA_CACHE_DIR="$work/cache"
# The same IDs every run.
export RYUEDA_ID_SEED=smoke

# run ARGS...: the command must print {"ok":true,...}.
run() {
    out=$("$exe" "$@") || {
        echo "FAIL ryueda $*: $out"
        exit 1
    }
    case "$out" in
        '{"ok":true'*) echo "ok   ryueda $*" ;;
        *)
            echo "FAIL ryueda $*: $out"
            exit 1
            ;;
    esac
}

# snap: every project file and its checksum, to see that a dry run
# writes nothing (ryueda 15.A).
snap() {
    find . -type f ! -path './kicad/*' -exec cksum {} + | sort
}

# has TEXT WHAT: the last output must hold TEXT.
has() {
    case "$out" in
        *"$1"*) ;;
        *)
            echo "FAIL $2: $out"
            exit 1
            ;;
    esac
}

run version
# Agent skills (ryueda 15.F): docs prints them, skills install writes them.
guide=$("$exe" docs ryueda-start)
case "$guide" in
    *"name: ryueda-start"*) echo "ok   ryueda docs ryueda-start" ;;
    *)
        echo "FAIL ryueda docs ryueda-start: $guide"
        exit 1
        ;;
esac
run skills install --dir "$work/skills"
[ -f "$work/skills/ryueda-start/SKILL.md" ] || {
    echo "FAIL skills install wrote no ryueda-start"
    exit 1
}
run skills list --dir "$work/skills"
has '"state":"installed"' "the installed skills are this build's"
run init
run import kicad kicad/symbols/Ryu_Test.kicad_sym kicad/footprints/Ryu_Test.pretty --models kicad/3dmodels --dry-run
has '"dry_run":true' "the dry run says so"
[ ! -d library/components ] || { echo "FAIL the dry run wrote the library" && exit 1; }
run import kicad kicad/symbols/Ryu_Test.kicad_sym kicad/footprints/Ryu_Test.pretty --models kicad/3dmodels
[ -f library/components/ryu_test_r.json ] || { echo "FAIL no resistor imported" && exit 1; }
[ -f library/models/r_0402.step ] || { echo "FAIL no model imported" && exit 1; }
run libcomp list
run rail add VIN --id vin --voltage "5 V"
run rail add GND --id gnd
run block create Divider --id top
run component add top --of ryu_test_r --id r1
run component add top --of ryu_test_r --id r2 --value 10k
run component add top --of ryu_test_r --id r3
run connect top/r1/1 rail:VIN
run net add top OUT --id out
# Any write runs dry (ryueda 15.A): answered, and nothing written.
before=$(snap)
run net add top SPARE --id spare --dry-run
has '"dry_run":true' "the net add ran dry"
[ "$(snap)" = "$before" ] || { echo "FAIL a dry run wrote files" && exit 1; }
run connect top/r1/2 OUT
run connect top/r2/1 OUT
run connect top/r2/2 rail:GND
run connect top/r3/1 rail:VIN
run connect top/r3/2 rail:GND
run design create Divider --root top --id d
run netlist
has '"R3"' "the netlist places R3"
run erc
has '"errors":0,"findings":[],"warnings":0}' "ERC finds nothing"
run check
# ryueda 15.B: a batch is one write and one undo; a stdio session answers
# a line a request (its write undone in it, so the undo below is the
# design's).
before=$(snap)
printf '%s\n' \
    '{"method":"net.add","params":{"block":"top","name":"SMOKE1","id":"smoke1"}}' \
    '{"method":"net.add","params":{"block":"top","name":"SMOKE2","id":"smoke2"}}' >"$work/ops.jsonl"
run batch "$work/ops.jsonl"
has '"written":' "the batch wrote"
[ "$(snap)" != "$before" ] || { echo "FAIL the batch wrote nothing" && exit 1; }
run undo
[ "$(snap)" = "$before" ] || { echo "FAIL one undo left the batch half done" && exit 1; }
printf '%s\n' \
    '{"jsonrpc":"2.0","id":1,"method":"net.add","params":{"block":"top","name":"S","id":"s"}}' \
    '{"jsonrpc":"2.0","id":2,"method":"undo"}' \
    '{"jsonrpc":"2.0","id":3,"method":"netlist"}' |
    "$exe" session --stdio >"$work/session.out" || {
    echo "FAIL ryueda session --stdio: $(cat "$work/session.out")"
    exit 1
}
[ "$(grep -c '"result"' "$work/session.out")" -eq 3 ] || {
    echo "FAIL the stdio session's answers: $(cat "$work/session.out")"
    exit 1
}
echo "ok   ryueda session --stdio"
[ "$(snap)" = "$before" ] || { echo "FAIL the session left a net" && exit 1; }
# PDM (design 629): a library project in a repository of its own, its
# imported resistor numbered, proposed for release and listed.
mkdir -p "$work/pdm/lib"
cp -R "$kicad" "$work/pdm/lib/kicad"
git -C "$work/pdm" init -q -b main
cd "$work/pdm/lib"
run init --library
run import kicad kicad/symbols/Ryu_Test.kicad_sym kicad/footprints/Ryu_Test.pretty --models kicad/3dmodels
rm -rf kicad
run pdm init
run props set ryu_test_r number=100-0001
git -C "$work/pdm" add -A
git -C "$work/pdm" -c user.name=smoke -c user.email=smoke@example.com -c commit.gpgsign=false commit -q -m start
run release propose ryu_test_r
has '"label":"A"' "the resistor is proposed as A"
run release list
has '"status":"proposed"' "the record is listed as proposed"
run where-used ryu_test_r --no-dependents
has '"working":[]' "no design places the resistor yet"
run daemon stop
cd "$work/project"
run bom
has '"columns":["number","name","description","part","revision","quantity","uom","make_buy","refdes"' "the design's BOM has ryupdm's and ryueda's columns"
# Undo runs dry too (ryueda 15.A): the files it would put back, none.
before=$(snap)
run undo --dry-run
has '"dry_run":true' "the undo ran dry"
[ "$(snap)" = "$before" ] || { echo "FAIL a dry undo wrote files" && exit 1; }
run undo
[ ! -f designs/d.json ] || { echo "FAIL undo left the design" && exit 1; }
run redo
[ -f designs/d.json ] || { echo "FAIL redo didn't bring the design back" && exit 1; }
run history
# A board (design 732): the three resistors in a row, their three nets
# routed on the top side, nothing found, rendered and exported. R_0402's
# pads sit 0.51 mm either side of its origin.
run board create Main --design d --rect 9,9 --id main
run board place main R1 --at 3,3
run board place main R2 --at 6,3
run board place main R3 --at 4.5,6
run board show main --pads
has '"net":"out"' "R1/2 and R2/1 are on OUT"
run board track add main --net out --layer top --path R1/2 R2/1 --id t1
run board track add main --net rail:vin --layer top --path R1/1 2.49,6 R3/1 --id t2
run board track add main --net rail:gnd --layer top --path R2/2 6.51,6 R3/2 --id t3
run board status main
has '"open":0' "every net is routed"
# The project's only board when left out (ryueda 15.D, #1551).
run board status
has '"open":0' "board status takes the only board when it is left out"
run board drc main
# No error. The warnings are the empty bottom layer's (ryueda 8.A: every
# part and track is on the top) and each resistor's own silk near its own
# mask openings (ryueda 16.B, own_art; #1806). tests/cli.rs's
# the_smokes_board_finds_what_the_smoke_expects builds this board too.
has '"errors":0' "DRC finds no error"
has '"counts":{"board_layer_empty":1,"silk_over_pad":6}' "DRC's warnings are the empty bottom layer and the resistors' own silk"
has '"own_art":true' "the silk warnings are the footprints' own art"
# The stackup as a table and the fab's builds (ryueda 19.D).
run board stackup main
has '"copper":2' "board stackup reads the two copper layers"
run preset stackups jlc-4l
has 'jlc04161h-7628' "preset stackups lists JLC's 7628 build"
# One query language for agents and the window (ryueda 19.C): the
# tracks of a net, and the parts on a sheet.
run query "kind=track net=out" --board main
has '"refs":["main:track/t1"]' "the query names out's track"
run query "kind=part" --block top
has '"count":3' "the sheet has three parts"
run board render main --out board.png
[ -s board.png ] || { echo "FAIL board render wrote nothing" && exit 1; }
run board export main --out fab
has '"allow_errors":false' "a clean board exports without --allow-errors"
n=$(find fab -type f | wc -l | tr -d ' ')
# Nine Gerber layers, two BOMs, two pick and place files, the manifest;
# no drill file, since nothing is drilled.
[ "$n" = 14 ] || { echo "FAIL the package has $n files, not 14: $(find fab -type f)" && exit 1; }
# IPC-2581 (ryueda 9.A): the board as one file beside its manifest.
run board export main --out ipc --format ipc2581 --time-stamp 2026-01-01T00:00:00Z
has '"ipc2581"' "the board exports as IPC-2581"
n=$(find ipc -name '*.ipc2581.xml' | wc -l | tr -d ' ')
[ "$n" = 1 ] || { echo "FAIL no IPC-2581 file: $(find ipc -type f)" && exit 1; }
# The PCBA (ryueda 9.B, design 1037's gate): the small board's mechanical
# description with its models beside it, current by --check. With
# RYUEDA_SMOKE_MCAD set, the folder is copied there for ryucad's smoke
# test to import (full.yml).
run board mcad main --out mcad
has '.pcba.json"' "the board writes its PCBA"
doc=$(find mcad -maxdepth 1 -name '*.pcba.json' | head -n 1)
[ -s "$doc" ] || { echo "FAIL no PCBA written: $(find mcad -type f)" && exit 1; }
[ -n "$(find mcad/models -name '*.step')" ] || { echo "FAIL no models beside the PCBA" && exit 1; }
run board mcad main --check "$doc"
has '"current":true' "the PCBA is current"
if [ -n "$mcad_out" ]; then
    cp -R mcad/. "$mcad_out/"
fi
# Four copper layers (ryueda 7.A): OUT down two vias to in1 and back,
# exported again with two more copper files and the vias' drill file.
run board edit main --layers 4
has '"stackup"' "the board has a stackup"
run board via add main --net out --at 4.2,3 --id v1
run board via add main --net out --at 4.8,3 --id v2
run board track add main --net out --layer in1 --path 4.2,3 4.8,3 --id t4
has '"layer":"in1"' "a track on in1"
run board drc main
# t1 (OUT on top, R1/2 to R2/1) runs over both vias away from their
# centres, which DRC warns of since ryueda 22.B (#1664): Allegro connects
# only at a via's centre. Nothing else is found but the resistors' own
# silk (16.B, #1806).
has '"errors":0' "four layers, DRC finds no errors"
has '"counts":{"drc_connect_off_centre":1,"silk_over_pad":6}' "four layers, DRC warns only of t1 off the vias' centres and the resistors' own silk"
has '"warnings":7}' "four layers, DRC finds seven warnings"
has '"message":"track t1 touches main:via/v1 on top 690 ' "four layers, t1 off v1's centre"
has '"message":"track t1 touches main:via/v2 on top 690 ' "four layers, t1 off v2's centre"
run board export main --out fab4
n=$(find fab4 -type f | wc -l | tr -d ' ')
# Eleven Gerber layers, the plated drills, two BOMs, two pick and place
# files, the manifest.
[ "$n" = 17 ] || { echo "FAIL the four-layer package has $n files, not 17: $(find fab4 -type f)" && exit 1; }
[ -s fab4/main-copper-in1.g2 ] || { echo "FAIL no in1 copper file" && exit 1; }
# Signal integrity (ryueda 12.D): the stackup given its dielectrics'
# εr, OUT a channel from R1 to R2, run clean, its Touchstone file written.
run board edit main --stackup '{"layers":[{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":200000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":1065000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":200000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000}]}'
run board si channel add main --net out --from R1/2 --to R2/1 --id out
has '"reference":"main:channel/out"' "the channel is added"
run board si run main --out si
has '"passed":true' "the channel runs clean"
[ -s si/out.s2p ] || { echo "FAIL board si run wrote no Touchstone file" && exit 1; }
# Power integrity (ryueda 12.E): VIN fed at R1 and drawing 100 mA at R3,
# its drop solved clean, its loads' CSV written.
run board rules set main pi.sources=R1/1 "pi.loads=R3/1=100 mA"
run board pi run main --out pi
has '"passed":true' "the rails run clean"
has '"rail":"VIN"' "VIN is solved"
[ -s pi/pi-VIN.csv ] || { echo "FAIL board pi run wrote no CSV" && exit 1; }
# Design review (ryueda 12.F): the checklists run, a review recorded
# against R1, and the brief with its sheets.
run review checklist run
has '"coverage"' "the checklists run"
run review record add --id r1
run review record finding r1 --code review_note --ref top/r1 --message "R1 could be 1%"
has '"finding"' "a finding is recorded"
run review brief --board main --out brief
has '"reviews"' "the brief holds the review"
[ -s brief/sheets-top.svg ] || { echo "FAIL review brief drew no sheets" && exit 1; }
# Comments (ryueda 19.A): a request pinned to R1 on the board, listed,
# claimed and resolved; an assumption on R1's value that check lists.
run comment add main:R1 --text "move R1 nearer U1" --request --id c1
run comments --open
has '"number":1' "the request is numbered"
run comment claim c1
run comment resolve c1 --note "moved"
run assume top/r1 --text "R1 is 1%" --confirm "the BOM's tolerance column" --field value --id a1
run check
has '"assumption_open"' "check lists the assumption"
# R3 turned over to the bottom: its tracks end on the top, so its two nets
# open; its pick and place row says bottom.
run board place main R3 --at 4.5,6 --side bottom
has '"side":"bottom"' "R3 is on the bottom"
run board status main
has '"open":2' "R3's two nets are open"
run board export main --out fabb --allow-errors
grep -q '^R3,.*,bottom$' fabb/main-pos.csv || { echo "FAIL R3's row isn't bottom: $(cat fabb/main-pos.csv)" && exit 1; }
# And back on top, where its tracks meet it.
run board place main R3 --at 4.5,6 --side top
run board status main
has '"open":0' "R3 on top again, every net is routed"
# Rules (ryueda 7.B): a board default over the preset, refused under it,
# shown with its source, then removed; a measurement between two pads.
run board rules set main clearance=0.12mm
has '"clearance_nm":120000' "a board clearance"
out=$("$exe" board rules set main clearance=0.01mm) && { echo "FAIL a rule under the preset was taken: $out"; exit 1; }
case "$out" in *rule_below_preset*) echo "ok   ryueda board rules set under the preset is refused" ;; *) echo "FAIL $out"; exit 1 ;; esac
run board rules show main
has '"source":"board"' "the rule's source is the board"
run board measure main R1/1 R2/1
has '"distance_nm"' "a measurement"
run board rules unset main clearance
run preset show jlc-4l
has '"kind":"ryueda.fab-preset"' "a built-in preset as a document"
# Placement by constraint and keepouts (ryueda 7.C): R3 placed by the
# legaliser near R1's pad and grouped; back where its tracks are, the
# constraint kept and met; a keepout and a text drawn, DRC clean.
run board unplace main R3
# The legaliser keeps courtyards apart and R3's designator clear of R1's
# pads (#1813), so the guard takes the write; R3 goes back to 4.5,6 below.
run board place main R3 --near R1/1 --within 3mm --group pair
has '"legalised"' "the legaliser placed R3"
run board group list main
has '"group":"pair"' "R3 is in its group"
# Back at 4.5,6 with its designator where the footprint puts it (R_0402's
# 0,1.17): the legaliser wrote the one it moved clear above.
run board place main R3 --at 4.5,6 --ref-at 0,1.17
run board show main
has '"near":"R1/1"' "re-placing kept the constraint"
run board keepout add main --rect 0,0,1,1 --keep vias --id k1
# 1 mm text centred at y = 7.8 sits clear of the 9 mm board's top edge:
# at 8.5 it touched it, which silk_off_board reports (#1280).
run board text add main --layer silk.top --at 4.5,7.8 --text SMOKE
run board drc main
run board keepout delete main k1
# Pours (ryueda 7.D): a ground plane on the bottom of the small board,
# shown and DRC clean, then deleted.
run board pour add main --net rail:gnd --layer bottom --whole --id gnd
run board show main --pours
has '"reference":"main:pour/gnd"' "the plane is shown"
run board drc main
run board pour delete main gnd
# Continuous DRC (ryueda 7.E): a track removed shows in the ratsnest and
# put back by undo; the board's findings are what they were.
run board ratsnest main
has '"connections":[]' "a routed board has no ratsnest"
run board track delete main t1
run board ratsnest main
has '"net":"out"' "the removed track's connection"
run undo
run board ratsnest main
has '"connections":[]' "undo routes it again"
# Queries, describe and unroute (ryueda 17.A): what lies near a pad, the
# board in words, and R1's copper unrouted to its junctions, then undone:
# t2 (vin) goes; t1 stays, a junction, since OUT's vias v1 and v2 sit on it.
run board near main R1/2 --within 1mm
has '"reference":"main:track/t1"' "R1/2's own track is near it"
run board describe main
has '"reference":"main:R1"' "describe names the parts"
run board unroute main R1
has '"tracks":["main:track/t2"]' "R1's vin track goes, and t1, a junction, stays"
has '"connection":"ratsnest:rail:vin:0"' "its connection is answered as ratsnest"
run undo
run board ratsnest main
has '"connections":[]' "undo routes it again"
# Route search and site finders (ryueda 17.B): a via site for R3/1 and
# its stub, answered with the route that writes it; R3 unrouted and two
# candidates for vin's connection, nothing written; then undone.
run board find-site main --via --net rail:vin --for R3/1 --count 1
has '"command":"board route"' "a via site answers its stub's route"
run board unroute main R3
run board route main --net rail:vin --connection ratsnest:rail:vin:0 --candidates 2
has '"candidates":[' "candidates are answered"
# Fanout (ryueda 17.C): R3's vin pads, unrouted just now, each given a via
# and its stub, as a dry run.
run --dry-run board fanout main R3 --net rail:vin
has '"fanned":[{' "R3's vin pad takes a via"
run undo
# Footprints by command (ryueda 7.F): one drawn by ops, rendered, judged
# by the lint and deleted.
run footprint create Test_Pad --mount smd --ops '[{"op":"add","pad":null,"number":"1","kind":"smd","shape":"rect","at":[0,0],"size":["1","1"],"layers":["copper.top","mask.top"]},{"op":"add","graphic":null,"type":"rect","layer":"courtyard.top","start":["-1","1"],"end":["1","-1"],"width":"0.05"},{"op":"add","field":"reference","layer":"silk.top","at":[0,"1.5"],"size":["1","1"],"thickness":"0.15"}]'
has '"reference":"lib/self/footprint/test_pad"' "a footprint drawn by ops"
run footprint render test_pad --out fp.svg
[ -s fp.svg ] || { echo "FAIL footprint render wrote nothing" && exit 1; }
run lib check --footprint test_pad
has '"findings":[]' "the footprint is clean"
run footprint delete test_pad
# The small board with what stage 7 added kept to its export (ryueda
# 7.G): a power class with its own rule and a ground plane on in1,
# exported clean; then the five writes undone. (A bottom part is 7.A's
# step above: this board has no room for R3's vias to the bottom.)
run class add Power --id power
run rail edit vin --class power
run board rules set main --class power clearance=0.15mm
has '"source":"class' "the power class's rule"
# GND's copper is all on the top: a via on t3's run (6.51,3 to 6.51,6)
# takes it down to the plane, which an island without one would leave out.
run board via add main --net rail:gnd --at 6.51,4.5 --id gv
run board pour add main --net rail:gnd --layer in1 --whole --id gndplane
run board drc main
# t1 over v1 and v2 as before, and t3 (GND on top) over gv away from its
# centre (#1664). 16.B's silk rules add warnings (#1806): the resistors'
# own silk, R2's silk on gv, and R3's silk over the text drawn above.
has '"errors":0' "a ground plane on in1, DRC finds no errors"
has '"counts":{"drc_connect_off_centre":2,"silk_over_pad":6,"silk_over_via":1,"silk_overlap":1}' "a ground plane on in1, DRC warns of tracks off vias' centres and of silk"
has '"warnings":10}' "a ground plane on in1, DRC finds ten warnings"
has '"message":"track t1 touches main:via/v1 on top 690 ' "a ground plane on in1, t1 off v1's centre"
has '"message":"track t3 touches main:via/gv on top 1500 ' "a ground plane on in1, t3 off gv's centre"
run board export main --out fab7
has '"allow_errors":false' "the board with its plane and class exports clean"
[ -s fab7/main-copper-in1.g2 ] || { echo "FAIL no in1 copper file" && exit 1; }
run undo
run undo
run undo
run undo
run undo
# Routes by intent (ryueda 8.D, design 1036): t1 (OUT, R1/2 to R2/1 along
# y = 3) deleted and routed again by `board route` up through a waypoint
# beside a GND stub laid 1.2 mm above it, which the route shoves aside; then two nets of their own
# paired between R4 and R5 and routed by `board pair`. The board's FR-4
# has no εr, so the pair takes no impedance target (it would only warn).
# Everything is undone after.
run board track delete main t1
run board track add main --net rail:gnd --layer top --path 4.2,4.2 4.8,4.2 --id stub
run board route main --net out --from R1/2 --to R2/1 --through 4.5,3.95 --id r1
has '"shoved":[' "the route shoved the stub aside"
run net add top DP --id dp
run net add top DN --id dn
run component add top --of ryu_test_r --id r4
run component add top --of ryu_test_r --id r5
run connect top/r4/1 dp
run connect top/r4/2 dn
run connect top/r5/1 dp
run connect top/r5/2 dn
run net edit top/dp --pair-with dn --polarity p
# R4 and R5 sit by the SMOKE text on the small board, their silk and
# designators over pads (16.B's silk rules, #1806): interim writes,
# allowed their errors, all undone below.
run board place main R4 --at 1.5,7.8 --rotation 90 --allow-errors
run board place main R5 --at 7.5,7.8 --rotation 90 --allow-errors
run board pair main dp --from R4 --to R5 --layer top --id pr
has '"pair":["dp","dn"]' "both halves routed as one pair"
run board status main
has '"open":0' "the route and the pair closed every net"
# The same two nets as free lanes on the other side (ryueda 24.B), a dry run.
run --dry-run board lanes main --net dp --net dn --through 2,6 --through 7,6 --layer bottom --ends free
has '"lane":1' "two nets laid as one band"
i=0
while [ $i -lt 15 ]; do run undo; i=$((i + 1)); done
run board status main
has '"open":0' "undone, the board is as it was"
# Release packages (ryueda 14.E, design 1035): the project committed, its
# board numbered, released and committed, then packaged from the official
# commit and verified, rebuilt byte for byte.
gitc() { git -C "$work/project" -c user.name=smoke -c user.email=smoke@example.com -c commit.gpgsign=false "$@"; }
gitc init -q -b main
run pdm init
run props set main number=PCB-0001
gitc add -A
gitc commit -q -m board
run release propose main
has '"label":"A"' "the board is proposed as A"
gitc add -A
gitc commit -q -m "board A"
run release package main --out "$work/pcb.zip"
has '"label":"A"' "the board's package is of A"
[ -s "$work/pcb.zip" ] || { echo "FAIL release package wrote nothing" && exit 1; }
run release package verify "$work/pcb.zip" --rebuild
has '"rebuilt":true' "the package rebuilds byte for byte"
# Testbenches (ryueda 12.C, design 1144): the divider's resistors bound
# as built-ins of 10 kOhm, and an RC testbench of it: 5 V stepped onto
# VIN, 1 nF from OUT to GND, so OUT rises through R1 beside R2 (5 kOhm)
# towards 2.5 V with a time constant of 5 us. Its value at 50 us passes
# its limits.
run libcomp sim set ryu_test_r --builtin r --param r=10k
run sim create RC --design d --ground rail:gnd --id rc --ops '[{"op":"add","source":"vin","kind":"v","at":["rail:vin","rail:gnd"],"wave":{"pulse":["0","5 V","0","1 ns","1 ns","1 s","2 s"]}},{"op":"add","load":"cl","kind":"c","at":["out","rail:gnd"],"value":"1 nF"},{"op":"add","analysis":"tran","kind":"tran","stop":"50 us","max_step":"100 ns"},{"op":"add","probe":"out","net":"out"},{"op":"add","measure":"final","of":"out","what":"value_at","analysis":"tran","at":"50 us","unit":"V","limits":{"min":2.45,"max":2.55}}]'
run sim run rc
has '"verdict":"pass"' "the RC testbench's measure passes"
has '"passed":true' "the RC testbench passes"
if [ -n "$app" ]; then
    out=$("$app" --smoke "$work/project") || true
    case "$out" in
        '{"ok":true'*) echo "ok   ryueda-app --smoke: $out" ;;
        *"No graphics adapter"*)
            if [ "${RYUEDA_REQUIRE_GPU:-}" = 1 ]; then
                echo "FAIL ryueda-app --smoke: $out"
                exit 1
            fi
            echo "skip ryueda-app --smoke: no graphics adapter"
            ;;
        *)
            echo "FAIL ryueda-app --smoke: $out"
            exit 1
            ;;
    esac
fi
run daemon status
has '"running":true' "a daemon is running"
run daemon stop
run --no-daemon check
echo "ryueda smoke test passed"
