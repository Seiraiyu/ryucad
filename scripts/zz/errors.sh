#!/bin/bash
# Scratch (#2612): what two ryucad programs answer `appearance` with over a
# project whose parts fail in different ways. errors.sh <folder> <exe> <exe>
set -u
d=$1; a=$2; b=$3
rm -rf "$d"; mkdir -p "$d/p"; cd "$d/p"
export RYUCAD_CACHE_DIR=$d/cache RYUCAD_RUNTIME_DIR=/tmp/zze$$ RYUCAD_CONFIG_DIR=$d/config
r() { "$a" "$@" > "$d/out.txt" 2>&1 || { echo "SETUP FAILED: $*"; cat "$d/out.txt"; exit 1; }; }
r init --unit mm
for p in a-good b-zero c-unknown d-broken e-look f-good; do
  r part create $p
  r feature add $p box --id base --param x=10 --param y=20 --param z=5
  r colour $p/base --colour '#336699'
done
r part create z-asm --assembly
for p in a-good b-zero f-good; do r feature add z-asm instance --id i-$p --of $p; done
r part create y-asm --assembly
r feature add y-asm instance --id one --of a-good
"$a" daemon stop > /dev/null 2>&1
git init -q . 2>/dev/null; git -c user.name=t -c user.email=t@t add -A; git -c user.name=t -c user.email=t@t commit -qm good
edit() { python3 - "$1" "$2" <<'P'
import sys,re
p,w=sys.argv[1:]; s=open(p).read()
if w=='zero': s=re.sub(r'("x": )("?)10( mm)?"?', r'\1"0 mm"', s)
elif w=='unknown': s=re.sub(r'("x": )("?)10( mm)?"?', r'\1"nowhere * 2"', s)
else: s=s[:len(s)//2]
open(p,'w').write(s)
P
}
n=0; bad=0; fail=0
ask() { # state, then arguments
  local st=$1; shift
  for w in a b; do
    local exe; [ $w = a ] && exe=$a || exe=$b
    "$exe" appearance "$@" > "$d/$w.out" 2> "$d/$w.err"; echo "exit $?" >> "$d/$w.err"
    "$exe" --no-daemon appearance "$@" > "$d/$w.json" 2>&1
  done
  n=$((n+1)); grep -q 'exit 0' "$d/a.err" || fail=$((fail+1))
  if cmp -s "$d/a.out" "$d/b.out" && cmp -s "$d/a.err" "$d/b.err" && cmp -s "$d/a.json" "$d/b.json"; then
    printf 'SAME %-22s %-24s %s %s\n' "$st" "$*" "$(tail -1 "$d/a.err")" "$(head -c 150 "$d/a.json" | tr '\n' ' ')"
  else bad=$((bad+1)); echo "DIFFER $st $*"; diff "$d/a.json" "$d/b.json" | head -5; diff "$d/a.err" "$d/b.err" | head; fi
}
# Each program answers from a daemon of its own: the other's is stopped.
all() {
  for exe in "$a" "$b"; do "$exe" daemon stop > /dev/null 2>&1; done
  ask "$1"
  for p in a-good b-zero c-unknown d-broken e-look f-good y-asm z-asm nosuch; do ask "$1" $p; done
  ask "$1" --rev HEAD; ask "$1" b-zero --rev HEAD; ask "$1" a-good --rev nosuch
}
all "all good"
edit parts/c-unknown/features/base.json unknown; all "one fails"
edit parts/b-zero/features/base.json zero; all "two fail"
edit parts/e-look/appearance.json cut; all "and broken colours"
edit parts/d-broken/features/base.json cut; all "and a broken file"
edit parts/f-good/part.json cut; all "and a broken part"
edit materials.json cut 2>/dev/null; edit parts/z-asm/part.json cut; all "and a broken assembly"
"$a" daemon stop > /dev/null 2>&1; "$b" daemon stop > /dev/null 2>&1
echo "ERRORS $n answers compared, $fail failing, $bad differ"
[ $bad = 0 ]
