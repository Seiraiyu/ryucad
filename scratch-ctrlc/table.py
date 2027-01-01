import json, sys, collections
g = collections.defaultdict(list)
for l in open(sys.argv[1]):
    r = json.loads(l); g[(r["tag"].split("#")[0], r["delay"])].append(r)
print("version/load delay | trials | cancelled and answered | cancelled, gave up after 5 s (cancel missed / cancel reached) | nothing sent | finished | other | changed though 'cancelled': at exit / later")
for k in sorted(g):
    c = collections.Counter(); w = [0, 0]; after = [0, 0]; worst = 0
    for r in g[k]:
        hit = any("hit=true" in x for x in r["log"])
        if r["code"] == "cancelled":
            if r["answered"] is False:
                c["late-hit" if hit else "late-missed"] += 1
                after[0] += r["changed_at_exit"]; after[1] += r["changed_at_end"]
            elif "nothing was sent" in (r["message"] or ""): c["unsent"] += 1
            else: c["ok"] += 1; worst = max(worst, r["took"])
            w[0] += r["changed_at_exit"]; w[1] += r["changed_at_end"]
        elif r["exit"] == 0: c["done"] += 1
        else: c["other"] += 1; print("OTHER", json.dumps(r)[:400])
    print(*k, "|", len(g[k]), "|", c["ok"], "(slowest %d ms)" % worst, "|", c["late-missed"], "/", c["late-hit"], "|", c["unsent"], "|", c["done"], "|", c["other"], "|", w[0], "/", w[1], "| of those, after 'cancel sent':", after[0], "/", after[1])
