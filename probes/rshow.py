import json,sys
for l in sys.stdin:
    r=json.loads(l); print(r["body"],"side",r["side"],"cell",r["cell"],"s",r.get("s"),"cpu",r.get("cpu"),[r.get(k) for k in("mesh_s","grid_s","tool_s","verdict_s","fine_s","peak_mb")],"tris",r["tris"],"tiles",r["tiles"],"sent%",r["sent_pct"],"open%",r["open_pct"],r["open_wall_curved_floor"],r["faults"])
