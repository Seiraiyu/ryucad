"""The engine's exploded view, saved with it: explode.py <ryucad> <project>."""
import json, math, subprocess, sys
exe, p = sys.argv[1:3]
def out(k, d): t = math.radians(90 + 72 * k); return [f"{d*math.cos(t):.4f} mm", f"{d*math.sin(t):.4f} mm", "0 mm"]
steps = [{"instances": ["cover"], "translate": ["0 mm", "0 mm", "150 mm"]},
         {"instances": ["crank"] + [f"{w}-{k}" for k in range(1, 6) for w in ("rod", "piston")], "translate": ["0 mm", "0 mm", "55 mm"]}]
steps += [{"instances": [f"head-{k+1}", f"barrel-{k+1}"], "translate": out(k, 34)} for k in range(5)]
steps += [{"instances": [f"head-{k+1}"], "translate": out(k, 24)} for k in range(5)]
r = subprocess.run([exe, "-C", p, "explode", "save", "engine", "open", "--steps", json.dumps(steps)], capture_output=True, text=True)
print(r.stdout[:300])
