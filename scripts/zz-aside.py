# Scratch (#2824): what requests wait while `doctor` runs, before and after,
# and its answers byte for byte, with edits made meanwhile.
# zz-aside.py <old ryucad> <new ryucad> <project> <rounds>
import glob, json, os, shutil, subprocess, sys, threading, time
exes = {"old": sys.argv[1], "new": sys.argv[2]}
given, rounds = os.path.abspath(sys.argv[3]), int(sys.argv[4])
work = given + "-run"
def run(k, *a):
    t = time.monotonic()
    p = subprocess.run([exes[k], *a], capture_output=True, text=True, cwd=work)
    return time.monotonic() - t, p.returncode, p.stdout, p.stderr
def must(k, *a):
    r = run(k, *a)
    assert r[1] == 0, (k, a, r[2][:400], r[3][:400])
    return r
pins = sorted(os.path.basename(p) for p in glob.glob(given + "/parts/pin-*"))
def first(part):
    d = f"{work}/parts/{part}"
    f = json.load(open(f"{d}/part.json"))["features"][0]
    v = json.load(open(f"{d}/features/{f}.json"))
    n, q = next((n, q) for n, q in v["params"].items() if str(q).endswith("mm"))
    return f, n, float(str(q).split()[0])
def edit(part, by):
    f, n, q = first(part)
    return ("feature", "edit", part, f, "--param", f"{n}={q + by} mm")
damaged = pins[3::max(1, len(pins) // 20)]
def start(k):
    # The same project for both, with some things wrong in it.
    for x in exes: subprocess.run([exes[x], "daemon", "stop"], capture_output=True, cwd=given)
    shutil.rmtree(work, ignore_errors=True); shutil.copytree(given, work)
    for p in damaged:
        f = f"{work}/parts/{p}/features/{first(p)[0]}.json"
        t = open(f).read(); open(f, "w", newline="").write(t.replace("\n", "\r\n"))
    must(k, "rebuild", "root")
bad = 0
def same(what, a, b):
    global bad
    ok = a == b; bad += not ok
    print(f"ANSWER {what}: {'SAME' if ok else 'DIFFERS'} ({len(a)} bytes, {len(json.loads(a)['result']['issues'])} issues)", flush=True)
for r in range(rounds):
    quiet = {}
    for k in (("old", "new") if r % 2 == 0 else ("new", "old")):
        start(k)
        t, _, quiet[k], _ = run(k, "doctor")
        print(f"DOCTOR {k} quiet: {t:.1f} s", flush=True)
        # A first edit, finer mesh and selection, one second in.
        p = pins[r * 11 + 1: r * 11 + 4]
        faces = json.loads(must(k, "inspect", p[2])[2])["result"]["bodies"][0]
        ref = f"{p[2]}/{faces['id'] if 'id' in faces else first(p[2])[0]}/{faces['faces'][0]['name']}"
        asked = {"edit": edit(damaged[r], .5)  # mends it: one issue fewer
                 , "finer mesh": ("mesh", p[1], "--quality", "fine", "--out", "/tmp/zz.mesh"), "select": ("select", ref)}
        for when in ("during", "alone"):
            if when == "alone": asked["edit"] = edit(damaged[r], .25); asked["finer mesh"] = ("mesh", pins[-2 - r], "--quality", "fine", "--out", "/tmp/zz.mesh")
            d = {}
            th = threading.Thread(target=lambda: d.update(r=run(k, "doctor")))
            if when == "during": th.start(); time.sleep(1)
            got = {}
            def one(name, a): got[name] = (run(k, *a), th.is_alive())
            # At once, as a window and an agent would, each on its own part.
            ts = [threading.Thread(target=one, args=x) for x in asked.items()]
            [t.start() for t in ts]; [t.join() for t in ts]
            for name, ((s, e, o, err), left) in got.items():
                print(f"WAIT {k} {when} {name}: {s*1000:.0f} ms exit {e}{' doctor still running' if left else ''} {(o + err)[:200] if e else ''}", flush=True)
            if when == "during":
                th.join(); after = run("new", "doctor", "--no-daemon")[2]
                print(f"DOCTOR {k} with one edit: {d['r'][0]:.1f} s", flush=True)
                assert after != quiet[k], "the edit must change the answer"
                state = {quiet[k]: "before the edit", after: "after the edit"}.get(d["r"][2])
                bad += state is None
                print(f"ANSWER {k} with an edit made meanwhile: {'WHOLE, the state ' + state if state else 'DIFFERS FROM BOTH STATES'}", flush=True)
        # An agent that edits every 2 s all the while.
        d, worst, n = {}, 0, 0
        th = threading.Thread(target=lambda: d.update(r=run(k, "doctor"))); th.start()
        while th.is_alive() and n < 60:
            s, e, o, err = run(k, *edit(pins[40 + n % 7], .125)); n += 1; worst = max(worst, s)
            assert e == 0, (o, err)
            time.sleep(2)
        th.join()
        print(f"BUSY {k}: doctor {d['r'][0]:.1f} s, {n} edits, the longest {worst*1000:.0f} ms", flush=True)
        same(f"{k} last, and without a daemon", run(k, "doctor")[2], run("new", "doctor", "--no-daemon")[2])
        run(k, "daemon", "stop")
    same("quiet, old and new", quiet["old"], quiet["new"])
print("ALL THE SAME" if not bad else f"{bad} DIFFER"); sys.exit(bool(bad))
