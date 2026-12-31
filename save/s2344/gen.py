import re
y=open('/tmp/gate-2344/.github/workflows/full.yml').read()
cmds=[]
for l in y.splitlines():
    m=re.search(r"run: (cargo test -p (ryukei|ryustep|ryuformats) --release.*)$",l)
    if m and 'determinism' not in m[1]: cmds.append(m[1])
first=["cargo test -p ryukei --release --test determinism","cargo test -p ryustep --release --test determinism","cargo test -p ryukei --release --test lost_cuts","cargo test -p ryustep --release --test mesh_corpus -- --nocapture"]
heavy=[c for c in cmds]
a=first[:1]+heavy[0::2]; b=first[1:]+heavy[1::2]
for n,c in (("a",a),("b",b)):
    with open(f"/tmp/s2344/{n}.sh","w") as f:
        f.write(f'''. ~/.cargo/env
cd /tmp/gate-2344
export RUST_TEST_THREADS=3 RAYON_NUM_THREADS=1 CARGO_BUILD_JOBS=3 PROPTEST_RNG_SEED=7275
export RYUCAD_REQUIRE_CORPUS=1 RYUSTEP_REQUIRE_KICAD=1 RYUSTEP_REQUIRE_VORON=1 RYUEDA_REQUIRE_KICAD=1
run() {{ n=$1; shift; s=$(date +%s); "$@" > /tmp/s2344/{n}-$n.log 2>&1; r=$?; echo "RESULT {n}-$n exit=$r $(($(date +%s)-s))s $(grep -h '^test result' /tmp/s2344/{n}-$n.log | tr '\\n' ' ' | cut -c1-200) :: $*" | tee -a /tmp/s2344/results.txt; }}
''')
        for i,x in enumerate(c): f.write(f"run {i:02d} {x}\n")
        f.write(f"echo DONE-HALF-{n}\n")
    print(n,len(c))
print("\n".join(cmds))
