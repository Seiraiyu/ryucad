X=$1; export RYUCAD_NO_DAEMON=1; D=$(mktemp -d /home/stonelyd/rel13p7/tmp/b2583.XXXX); cd $D; export RYUCAD_CACHE_DIR=$D/c; $X init --no-agents-md >/dev/null
for m in cols rows; do
python3 - $m > pl <<'P'
import sys
M=[(-0.7271351358808226,-0.6855823982303932,0.035373286590877184),(0.29089856570065264,-0.35438317298839794,-0.8887016322568437),(0.6218138938950148,-0.6359161437951846,0.4571193929596309)]
if sys.argv[1]=='rows': M=list(zip(*M))
x=[r[0] for r in M]; z=[r[2] for r in M]; o=[103.48133796814535-.17912470592230262*z[0],-.17912470592230262*z[1],-.17912470592230262*z[2]]
print('--origin='+','.join(f'{v!r}m' for v in o)); print('--x='+','.join(map(repr,x))); print('--z='+','.join(map(repr,z)))
P
q() { $X "$@" > o.json || head -c 400 o.json; }
q part create $m
q feature add $m torus --id ring --param major_radius=77.61523999499124m --param minor_radius=25.87174666499708m
q feature add $m box --id b --param x=0.05648691842969631m --param y=0.05970823530743421m --param z=0.044143676081418656m --origin=103.4608185005004m,-0.017268477676511487m,-0.025472674423569937m --operation intersect --target ring
q feature add $m cylinder --id rod --param radius=0.007164988236892105m --param height=0.35824941184460524m $(cat pl) --operation cut --target ring
echo "$m rebuild $($X rebuild $m | jq -c '{ok,w:.warnings,e:[.error.details.parts[]?.features[]?.error.code//empty]}')"
echo "  check $($X check $m | jq -c '{ok,f:[(.result.findings//.error.details.findings)[]?|[.code,.severity]]}')"
echo "  mass $($X mass $m | jq -c '{ok,v:.result.volume,e:.error.code,m:.error.message}')"
echo "  stl $($X export $m --out $m.stl | jq -c '{ok,e:.error.code}')"; echo "  render $($X render $m --out $m.png | jq -c '{ok,w:.warnings,e:.error.code}' | cut -c1-300)"
done
