import json, os
def leaves(v, path=""):
    if isinstance(v, dict):
        for k in v: yield from leaves(v[k], f"{path}.{k}")
    elif isinstance(v, list):
        for i, x in enumerate(v): yield from leaves(x, f"{path}[{i}]")
    else: yield path, v
for d in ("main", "iso", "cuts"):
    for w in ("pdf", "svg", "dxf", "dxf_in"):
        if os.path.exists(f"out/old/{d}.{w}"):
            print(d, w, "same" if open(f"out/old/{d}.{w}", "rb").read() == open(f"out/new/{d}.{w}", "rb").read() else "DIFFERS")
    a, b = (dict(leaves(json.load(open(f"out/{k}/{d}.json")))) for k in ("old", "new"))
    moved = [(p, a.get(p), b.get(p)) for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
    print(f"GOLDEN {d}: {len(a)} and {len(b)} values, {len(moved)} differ")
    for m in moved: print("  ", *m)
