# Ctrl+C at every moment of a batch: main against #2788.
import json, os, random, signal, subprocess, sys, tempfile, time, hashlib, collections
exe, name = os.path.abspath(sys.argv[1]), sys.argv[2]
random.seed(5)
top = tempfile.mkdtemp()
env = dict(os.environ, RYUCAD_RUNTIME_DIR=top+'/run', RYUCAD_CONFIG_DIR=top+'/cfg', RYUCAD_CACHE_DIR=top+'/cache', RYUCAD_IDLE_TIMEOUT='120')
p = top+'/p'; os.mkdir(p)
def run(*a): return subprocess.run([exe, *a], cwd=p, env=env, capture_output=True, text=True)
subprocess.run(['git', 'init', '-q', p]); print(run('init').stdout[:200])
ops = [{"method": "part.create", "params": {"part": "a"}}] + [{"method": "feature.add", "params": {"part": "a", "type": "box", "id": f"b{k}", "params": {"x": 1+k, "y": 2, "z": 3}}} for k in range(60)]
open(top+'/ops.json', 'w').write(json.dumps(ops))
def state():
    h = hashlib.sha256()
    for d, ds, fs in os.walk(p):
        ds[:] = sorted(x for x in ds if x != '.git')
        for f in sorted(fs): h.update((os.path.join(d, f)).encode()); h.update(open(os.path.join(d, f), 'rb').read())
    return h.hexdigest()
def clean():
    subprocess.run(['rm', '-rf', p+'/parts'])
clean(); empty = state()
t = time.time(); r = run('batch', top+'/ops.json'); full = time.time()-t; done = state(); print('RV', name, 'a batch takes', round(full, 2), r.returncode)
clean(); assert state() == empty
for cold in (False, True):
    got = collections.Counter(); slow = 0; bad = 0; late = []
    n = 150 if not cold else 60
    for i in range(n):
        if cold: run('daemon', 'stop')
        at = random.uniform(0, full*1.1) if i % 2 else random.uniform(0.0, 0.12 if not cold else 0.4)
        c = subprocess.Popen([exe, 'batch', top+'/ops.json'], cwd=p, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        time.sleep(at); t = time.time(); c.send_signal(signal.SIGINT)
        out, err = c.communicate(timeout=120); took = time.time()-t
        run('part', 'list')  # waits for what the daemon still does
        s = state()
        try: v = json.loads(out); code = 'ok' if v.get('ok') else v['error']['code'] + ('(gave up)' if v['error'].get('details', {}).get('answered') is False else '')
        except Exception: code = 'killed by the signal' if c.returncode < 0 else 'no answer: ' + out[:80] + err[:80]
        kept = 'all' if s == done else 'nothing' if s == empty else 'PART'
        got[(code, c.returncode, kept)] += 1
        if kept == 'PART' or (code == 'ok') != (kept == 'all') and 'killed' not in code:
            bad += 1; print('RV BAD', name, 'cold' if cold else 'warm', round(at, 3), code, c.returncode, kept, out[:300], err[:200])
        slow = max(slow, took)
        if s != empty:
            clean()
        run('part', 'list')
    print('RV', name, 'cold' if cold else 'warm', n, 'interrupts; longest wait', round(slow, 2), 's;', bad, 'bad')
    for k, c in sorted(got.items(), key=str): print('RV   ', c, k)
run('daemon', 'stop')
