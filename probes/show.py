import json,sys
for l in sys.stdin:
    r=json.loads(l); print(r["body"],r["limit"],"s",r.get("s"),"cpu",r.get("cpu"),"confirm",r.get("confirm_s"),"mesh",r.get("mesh_s"),"open%",r["open_pct"],"tris",r["tris"],"rounds",r["rounds"],"evals",r["evals"],"cap",r["capped"],"n",r["n"],[(p["mm"],p["mid"]) for p in r["places"]][:4],sorted(((round(v,2),k) for k,v in r["open_faces"].items()),reverse=True)[:4])
