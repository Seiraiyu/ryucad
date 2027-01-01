# Scratch (#2824): what requests wait while `doctor` runs, and alone.
import glob, json, os, subprocess, sys, threading, time
exe, project, rounds = sys.argv[1], sys.argv[2], int(sys.argv[3])
os.chdir(project)
env = dict(os.environ)
def run(*a):
    t = time.monotonic()
    p = subprocess.run([exe, *a], capture_output=True, text=True, env=env)
    return time.monotonic() - t, p.returncode, p.stdout, p.stderr
pins = sorted(os.path.basename(p) for p in glob.glob("parts/pin-*"))
def first(part):
    d = f"parts/{part}"
    f = json.load(open(f"{d}/part.json"))["features"][0]
    v = json.load(open(f"{d}/features/{f}.json"))
    n, q = next((n, q) for n, q in v["params"].items() if str(q).endswith("mm"))
    return f, n, float(str(q).split()[0])
def jobs(k):
    # Each on a part of its own, so none warms another.
    p = [pins[(k * 5 + i) * 7 % len(pins)] for i in range(5)]
    f, n, q = first(p[0])
    return {
        "edit": ("feature", "edit", p[0], f, "--param", f"{n}={q + 0.5} mm"),
        "select": ("select", f"{p[1]}/{first(p[1])[0]}/{face}"),
        "finer mesh": ("mesh", p[2], "--quality", "fine", "--out", f"/tmp/zz-{k}.mesh"),
        "inspect": ("inspect", p[3]),
        "list": ("feature", "list", p[4]),
    }
def together(k, what):
    got = {}
    def one(name, a): got[name] = run(*a)
    ts = [threading.Thread(target=one, args=x) for x in jobs(k).items()]
    [t.start() for t in ts]; [t.join() for t in ts]
    for n, (s, e, o, err) in got.items():
        print(f"WAIT {what} {n}: {s*1000:.0f} ms exit {e} {(err or o)[:160].strip() if e else ''}", flush=True)
k, face = 0, None
for r in range(rounds):
    run("daemon", "stop"); time.sleep(2)
    stages = f"/tmp/zz-stages-{r}"; env["ZZ_STAGES"] = stages
    if os.path.exists(stages): os.remove(stages)
    print(f"ROUND {r} rebuild {run('rebuild', 'root')[0]:.1f} s", flush=True)
    face = json.loads(run("inspect", pins[-1])[2])["result"]["bodies"][0]["faces"][0]["name"]
    together(k, "warming"); k += 1
    for which in ("first doctor", "second doctor"):
        out = {}
        d = threading.Thread(target=lambda: out.update(r=run("doctor")))
        d.start(); time.sleep(1)
        alive = d.is_alive()
        together(k, f"{which} (running {alive})"); k += 1
        d.join()
        print(f"DOCTOR {which} {out['r'][0]:.1f} s exit {out['r'][1]}", flush=True)
    together(k, "alone"); k += 1
    together(k, "alone"); k += 1
    print(open(stages).read() if os.path.exists(stages) else "no stages", flush=True)
run("daemon", "stop")
