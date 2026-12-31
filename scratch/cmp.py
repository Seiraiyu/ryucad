import json, os, shutil, subprocess, sys, glob, hashlib
corpus = os.path.abspath("crates/ryucad/tests/corpus"); bins = {k: os.path.abspath(f"out/ryucad-{k}") for k in ("old", "new")}
work = os.path.abspath("cmpwork")
def leaves(v, path=""):
    if isinstance(v, dict):
        for k in v: yield from leaves(v[k], f"{path}.{k}")
    elif isinstance(v, list):
        for i, x in enumerate(v): yield from leaves(x, f"{path}[{i}]")
    else: yield path, v
def variant(doc, how):
    if how != "as committed":
        for s in doc["sheets"].values(): s.pop("scale", None)
    if how == "no scale, no places":
        for v in doc["views"].values(): v.pop("at", None); v.pop("offset", None)
        for a in doc.get("annotations", {}).values(): a.pop("at", None); a.pop("offset", None)
    return doc
def run(k, *a, cwd):
    env = dict(os.environ, RYUCAD_CACHE_DIR=f"{work}/cache-{k}")
    return subprocess.run([bins[k], "--no-daemon", *a], cwd=cwd, env=env, capture_output=True, text=True)
for how in ("as committed", "no scale", "no scale, no places"):
    print(f"##### {how}")
    for f in sorted(glob.glob(f"{corpus}/*/parts/*/drawings/*.json")):
        rel = os.path.relpath(f, corpus); proj, _, part, _, name = rel.split("/"); name = name[:-5]
        got, pdf = {}, {}
        for k in bins:
            d = f"{work}/{k}/{proj}"; shutil.rmtree(d, ignore_errors=True); shutil.copytree(f"{corpus}/{proj}", d)
            subprocess.run(["git", "init", "-q", d], check=True)
            t = f"{d}/parts/{part}/drawings/{name}.json"; doc = variant(json.load(open(t)), how)
            json.dump(doc, open(t, "w"), indent=2, sort_keys=True)
            r = run(k, "drawing", "get", part, name, cwd=d)
            e = run(k, "drawing", "export", part, name, "--out", f"{d}/o.pdf", cwd=d)
            if r.returncode or e.returncode: print("ERROR", k, rel, r.stderr[-300:], e.stderr[-300:]); continue
            got[k] = json.loads(r.stdout); pdf[k] = hashlib.sha256(open(f"{d}/o.pdf", "rb").read()).hexdigest()
        if len(got) < 2: continue
        a, b = dict(leaves(got["old"])), dict(leaves(got["new"]))
        moved = [(p, a.get(p), b.get(p)) for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
        far = max((abs(x - y) for _, x, y in moved if isinstance(x, (int, float)) and isinstance(y, (int, float))), default=0)
        scales = [m for m in moved if "scale" in m[0]]
        print(f"== {proj}/{part}/{name}: pdf {'same' if pdf['old']==pdf['new'] else 'DIFFERS'}, {len(scales)} scales differ, {len(moved)} values differ, by {far} at most")
        for m in scales + moved[:40]: print("  ", *m)
