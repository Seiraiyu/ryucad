import collections,json,pathlib,re,sys
sys.path.insert(0,str(pathlib.Path(__file__).parent))
root=pathlib.Path(sys.argv[1]); corpus=pathlib.Path(sys.argv[2])
import importlib.util
src=(pathlib.Path(__file__).parent/"compare.py").read_text().split("for p in sorted(K.glob")[0]
exec(src)
def blocks(t):
    # every footprint's text of the board file, by its Reference
    out={}
    for m in re.finditer(r"^\t\(footprint .*?^\t\)",t,re.M|re.S):
        b=m.group(0); r=re.search(r'\(property "Reference" "([^"]*)"',b)
        if r: out[r.group(1)]=b
    return out
def prop(b,n):
    i=b.find(f'(property "{n}"'); 
    if i<0: return None
    d=0
    for j in range(i,len(b)):
        d+=(b[j]=="(")-(b[j]==")")
        if d==0: return re.sub(r"\s+"," ",b[i:j+1])[:330]
def fp_at(b):
    m=re.search(r"^\t\t\(at ([^)]*)\)",b,re.M); return m and m.group(1)
for p in sorted(K.glob("*.pro.json")):
    n=p.name[:-9]; print("\n==",n)
    v=json.load(open(K/f"{n}.on.json"))["violations"]
    R={s:ours(root/s/f"{n}.json") for s in("main","branch")}
    pro=pathlib.Path((corpus/n/"PROJECT").read_text().strip()); t=pro.with_suffix(".kicad_pcb").read_text(); B=blocks(t)
    # over copper: KiCad names only the silk item, so compare by its owner
    sc=[x for x in v if x["type"]=="silk_over_copper"]
    print("  over copper, KiCad's items:",dict(collections.Counter(("text " if is_text(i["description"]) else "art ")+owner(i["description"]) for x in sc for i in x["items"])))
    kt={owner(i["description"]) for x in sc for i in x["items"] if is_text(i["description"])}
    ka={owner(i["description"]) for x in sc for i in x["items"] if not is_text(i["description"])}
    for s,r in R.items():
        for code in("silk_over_pad","silk_over_via"):
            f=[x for x in r["findings"] if x["code"]==code and x["details"]["distance_nm"]<=0]
            ot={lab(x["refs"][0]) for x in f if x["details"]["designator"]}; oa={lab(x["refs"][0]) for x in f if not x["details"]["designator"]}
            print(f"   {s} {code}: touching {len(f)}, designators of {len(ot)} parts, other silk of {len(oa)}; "+show("designator owners",kt,ot)+"; "+show("art owners",ka,oa))
    kp={}
    for x in v:
        if x["type"]=="silk_overlap":
            g=kicad(x)
            if g and g[1]: kp.setdefault(g[0],x)
    def mine(r):
        return {tuple(sorted(map(lab,x["refs"]))):x for x in r["findings"] if x["code"]=="silk_overlap" and x["details"]["distance_nm"]<=0 and any(x["details"]["designators"])}
    M,Br=mine(R["main"]),mine(R["branch"])
    print("  KiCad's text overlaps:")
    allb={tuple(sorted(map(lab,x["refs"]))):x["details"] for x in R["branch"]["findings"] if x["code"]=="silk_overlap"}
    for k,x in kp.items():
        print("   ",k,"main",k in M,"branch",k in Br,"branch details",allb.get(k)); print("      ",json.dumps(x)[:900])
        for r in k:
            if r in B: print("      ",r,fp_at(B[r]),prop(B[r],"Reference"))
    print("  ryueda-only text overlaps on the branch:")
    only=[k for k in Br if k not in kp]
    lay=collections.Counter()
    for k in only:
        for r in k:
            q=prop(B[r],"Reference") if r in B else None
            if q: lay[(re.search(r'layer "([^"]*)"',q) or [0,"?"])[1],"hide" in q]+=1
    print("   references' (layer, hidden):",dict(lay), "by main too:",sum(k in M for k in only),"of",len(only))
    for k in only[:10]:
        print("   ",k,Br[k]["details"]["designators"],Br[k]["message"][:160])
        for r in k:
            if r in B: print("      ",r,fp_at(B[r]),prop(B[r],"Reference"))
