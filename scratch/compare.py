import collections,json,pathlib,re,sys
root=pathlib.Path(sys.argv[1]); K=root/"kicad"
OF=re.compile(r" of (\S+?)(?: on |$|\s*\()"); PAD=re.compile(r"\bpad (\S+)",re.I)
def owner(s):
    m=OF.search(s); return m.group(1) if m else "board"
def is_text(s): return bool(re.search(r"field|text",s.split(" on ")[0],re.I))
def kicad(v):
    a=[i["description"] for i in v["items"]]
    if len(a)<2: return None
    if v["type"]=="silk_overlap":
        o=sorted(map(owner,a)); return None if o[0]==o[1] else (tuple(o),any(map(is_text,a)))
    pads=[d for d in a if PAD.search(d.split(" of ")[0]) and not is_text(d)]
    vias=[d for d in a if re.match(r"(\S+ )?via\b",d,re.I)]
    silk=[d for d in a if d not in pads and d not in vias]
    if len(silk)!=1: return None
    t=f"{owner(pads[0])}.{PAD.search(pads[0]).group(1)}" if pads else "via"
    return ((owner(silk[0]),t),is_text(silk[0]))
def lab(r):
    r=r.split(":",1)[-1]
    return "via" if r.startswith("via/") else "board" if r.startswith("drawing/") else r.replace("/",".")
def ours(p):
    j=json.load(open(p)); r=j["result"] if j.get("ok") else j["error"]["details"]["report"]
    return r
def show(name,k,o):
    c=len(k&o); return f"{name}: ryueda {len(o)}, KiCad {len(k)}, common {c}, ryueda only {len(o-k)}, KiCad only {len(k-o)}"
for p in sorted(K.glob("*.pro.json")):
    n=p.name[:-9]; pro=json.load(open(p)); print("\n==",n,pro)
    clr=round((pro["min_silk_clearance"] or 0)*1e6)
    rep={w:json.load(open(K/f"{n}.{w}.json"))["violations"] for w in("asis","on")}
    for w,v in rep.items(): print(f"  KiCad {w}:",dict(collections.Counter(x["type"] for x in v if x["type"].startswith("silk"))))
    R={s:ours(root/s/f"{n}.json") for s in("main","branch")}
    for s,r in R.items():
        f=collections.Counter(x["code"] for x in r["findings"])
        print(f"  ryueda {s}: by_code",{k:v for k,v in r["by_code"].items() if k.startswith("silk")},"listed",{k:v for k,v in f.items() if k.startswith("silk")})
    for typ,codes in(("silk_overlap",{"silk_overlap"}),("silk_over_copper",{"silk_over_pad","silk_over_via"})):
        v=[x for x in rep["on"] if x["type"]==typ]; got=[(x,kicad(x)) for x in v]
        bad=[[i["description"] for i in x["items"]] for x,g in got if g is None]
        print(f"  {typ}: {len(v)} violations{' (at the 199 cap)' if len(v)>=199 else ''}, {len(bad)} not paired, e.g. {bad[:2]}")
        for x in v[:2]: print("     e.g.",[i["description"] for i in x["items"]])
        ks={g[0] for _,g in got if g}; kt={g[0] for _,g in got if g and g[1]}
        for s,r in R.items():
            fs=[x for x in r["findings"] if x["code"] in codes and x["details"]["distance_nm"]<=clr]
            key=lambda x:tuple(sorted(map(lab,x["refs"]))) if typ=="silk_overlap" else tuple(map(lab,x["refs"]))
            d=lambda x:x["details"].get("designator") or any(x["details"].get("designators",[])) or any("drawing/" in q for q in x["refs"])
            print("   ",show(f"{s:6} all ",ks,{key(x) for x in fs}))
            print("   ",show(f"{s:6} text",kt,{key(x) for x in fs if d(x)}))
