"""mfg check over real parts through one stdio session; JSON per file.
Afterwards each error, and 30 warnings by seed, gets its faces' own numbers."""
import collections, hashlib, json, os, pathlib, shutil, subprocess, sys, tempfile, time

exe, out, what, repo = sys.argv[1:5]
shard, of = (int(x) for x in (sys.argv[5:7] or (0, 1)))
out, repo = pathlib.Path(out), pathlib.Path(repo)


class Session:
    def __init__(self, folder):
        self.p = subprocess.Popen([exe, "session", "--stdio"], cwd=folder, text=True,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.n = 0

    def ask(self, name, **params):
        self.n += 1
        q = {"jsonrpc": "2.0", "id": self.n, "method": name, "params": params}
        self.p.stdin.write(json.dumps(q) + "\n")
        self.p.stdin.flush()
        for line in self.p.stdout:
            a = json.loads(line)
            if a.get("id") == self.n:
                self.raw = hashlib.sha256(line.replace(f'"id":{self.n}', '', 1).encode()).hexdigest()
                return a
        sys.exit("the session ended")


def holding(v, key):
    """The first object in `v` with a list `key`; an empty one otherwise."""
    if isinstance(v, dict):
        if isinstance(v.get(key), list):
            return v
        for x in v.values():
            got = holding(x, key)
            if got.get(key):
                return got
    return {key: []}


def run(name, folder, file=None):
    s = Session(folder)
    if file:
        a = s.ask("import", path=str(file), solid=True)
        if "error" in a:
            print(name, "import:", json.dumps(a["error"])[:500])
    a = holding(s.ask("rebuild"), "parts")
    parts = sorted(p["part"] for p in a["parts"]
                   if p.get("kind") != "assembly" and not p.get("failed") and p["part"] != "p")
    only = json.loads(os.environ.get("ONLY") or "null")
    parts = [p for p in only if p in parts][shard::of] if only else parts[shard::of]
    rows, whys, t0 = {}, collections.Counter(), time.time()
    for p in parts:
        t = time.time()
        r = s.ask("mfg.check", part=p, process="cnc", method="milled", all=True)
        rows[p] = {"s": round(time.time() - t, 3), "raw": s.raw, "answer": r.get("result") or r.get("error")}
        (out / f"{name}-{shard}.json").write_text(json.dumps(rows, indent=1))
        rep = holding(r, "findings")
        for w in {f.get("reason") for f in rep.get("findings", [])} - {None}:
            whys[w] += 1
        for f in rep.get("findings", []):
            if f.get("severity") == "error":
                print("ERROR", name, p, json.dumps(f)[:600])
    slow = sorted(((v["s"], k) for k, v in rows.items()), reverse=True)[:8]
    print(name, len(parts), "parts", round(time.time() - t0), "s; slowest", slow)
    print(name, "cannot_say reasons by part:", whys.most_common())
    (out / f"{name}-{shard}.json").write_text(json.dumps(rows, indent=1))


if what == "block":
    run("block-1", pathlib.Path("/tmp/w/probes/repros/block-1"))
elif what == "committed":
    for f in sorted((repo / "crates/ryucad/tests/corpus").glob("*/ryucad.json")):
        d = pathlib.Path(tempfile.mkdtemp()) / f.parent.name
        shutil.copytree(f.parent, d)
        run(f.parent.name, d)
else:
    files = ([repo / "target/corpus/voron/Switchwire_Assembly_v1_STEP.step"] if what == "switchwire"
             else sorted((repo / "crates/ryustep/tests/corpus").glob("*.stp")))
    for f in files:
        d = tempfile.mkdtemp()
        subprocess.run([exe, "init"], cwd=d, check=True, stdout=subprocess.DEVNULL)
        run(f.stem if what == "nist" else what, d, f)
