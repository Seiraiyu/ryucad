#!/bin/sh
# check.sh <ryucad>: v0.13.6's fixes by hand, against a built or downloaded
# binary. Prints ok/BAD a line and exits 1 on any BAD.
set -u
B=$(realpath "$1"); H=$(cd "$(dirname "$0")" && pwd); W=$(mktemp -d); bad=0
say() { if [ "$1" = 1 ]; then echo "ok   $2"; else echo "BAD  $2"; bad=1; fi; }
has() { case "$1" in *"$2"*) echo 1 ;; *) echo 0 ;; esac; }
new() { mkdir "$W/$1"; cd "$W/$1" || exit 2; git init -q .; "$B" init >/dev/null; "$B" part create p >/dev/null; }
end() { "$B" daemon stop >/dev/null 2>&1; cd "$H" || exit 2; }
vol() { "$B" mass p | python3 -I "$H/vol.py"; }
cone() { "$B" feature add p cone --param "radius=$1" --param "height=$2" >/dev/null; }
box() { "$B" feature add p box --param "x=$1" --param "y=$2" --param "z=$3" --origin "$4" >/dev/null; }
bool() { "$B" feature add p boolean --op "$1" --target cone-1 --tool box-1 >/dev/null; }
near() { python3 -I -c 'import sys
try: v,w,t=map(float,sys.argv[1:]); print(int(abs(v-w)<=t))
except ValueError: print(0)' "$1" "$2" "$3"; }
"$B" --version | cut -c1-110

# 2344: the 2 mm notch and the 0.1 mm one. The cone's own volumes are
# 1047197.551 and 314.159; the notch takes 2 x 2 mm by about 10 mm.
new a; cone "100 mm" "100 mm"; box "2 mm" "2 mm" "30 mm" "80 mm,-1 mm,10 mm"; bool subtract
v=$(vol); say "$(near "$v" 1047161.55 1)" "#2344 the 2 mm notch is cut ($v mm3, whole cone 1047197.55)"; end
new b; cone "10 mm" "3 mm"; box "0.1 mm" "0.1 mm" "2 mm" "3 mm,-0.05 mm,1.5 mm"; bool subtract
v=$(vol); say "$(near "$v" 314.1534 0.0005)" "#2344 the 0.1 mm notch is cut ($v mm3, whole cone 314.1593)"; end
# The known issue's advice (#2293, #2337): 0.001 mm off a steep cone's axis builds.
new c; cone "10 mm" "20 mm"; box "50 mm" "50 mm" "50 mm" "-25 mm,0.001 mm,-10 mm"; bool subtract
v=$(vol); say "$(near "$v" 1047.39755 0.001)" "      half a steep cone, 0.001 mm off its axis ($v mm3)"; end
new d; cone "10 mm" "20 mm"; box "50 mm" "50 mm" "50 mm" "0.001 mm,0.001 mm,-10 mm"; bool subtract
v=$(vol); say "$(near "$v" 1570.99631 0.001)" "      a quarter cut out, 0.001 mm off its axis ($v mm3)"; end
# 2327: a released part holding a STEP import, checked by the build that
# released it.
new e; "$B" part delete p >/dev/null; "$B" part create q >/dev/null
"$B" feature add q box --param "x=10 mm" --param "y=10 mm" --param "z=10 mm" >/dev/null
"$B" export q --out "$W/plainbox.step" >/dev/null; end
mkdir "$W/f"; cd "$W/f" || exit 2; git init -q -b main .; "$B" init >/dev/null; "$B" git install >/dev/null 2>&1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
"$B" import "$W/plainbox.step" >/dev/null
p=$("$B" part list | python3 -I -c 'import json,sys
r=json.load(sys.stdin)["result"]; r=r.get("parts",r); x=r[0]; print(x if isinstance(x,str) else x.get("id") or x.get("part"))')
"$B" props set "$p" number=P-1 >/dev/null; git add -A; git commit -qm part
"$B" release propose "$p" >/dev/null; git add -A; git commit -qm release; "$B" release sync >/dev/null
o=$("$B" release check --results)
[ -n "${SHOW:-}" ] && echo "$o" | cut -c1-600
say "$([ "$(has "$o" '"ok":true')$(has "$o" release_result_changed)" = 10 ] && [ -n "$(ls releases)" ] && echo 1 || echo 0)" "#2327 an unchanged release with an import: no warning"; end

# 2286: check --holes on the two parts, each within 40 s (70 s and more before
# the fix, 4 after). The block fails 4 checks of its own (hole_breakout), as in v0.13.5.
hole() { cp -r "$H/2286/$1" "$W/"; cd "$W/$1" || exit 2; git init -q . 2>/dev/null
  t=$(date +%s); o=$(timeout 40 "$B" check "$2" --holes); r=$?; t=$(($(date +%s) - t))
  say "$([ $r != 124 ] && has "$o" '"passed":' || echo 0)" "#2286 check $2 --holes: $t s"
  "$B" daemon stop >/dev/null 2>&1; }
hole block-1 block >"$W/h1" & hole print-2 housing-body >"$W/h2" & wait
cat "$W/h1" "$W/h2"; grep -q ^BAD "$W/h1" "$W/h2" && bad=1
exit $bad
