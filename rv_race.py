"""Scratch review probe (#2825, #2826, #2827): somebody saves a file at random moments
while a command writes it. After each round the whole project is held to what may be there."""
import json, os, random, shutil, subprocess, sys, tempfile, threading, time, glob
exe, tool, rounds = os.path.abspath(sys.argv[1]), sys.argv[2], int(sys.argv[3])
here = os.path.dirname(os.path.abspath(__file__))
top = tempfile.mkdtemp(); d = top + '/p'; os.mkdir(d)
U = tool.upper()
env = dict(os.environ, **{U + '_RUNTIME_DIR': top + '/run', U + '_CONFIG_DIR': top + '/cfg',
    U + '_CACHE_DIR': top + '/cache', U + '_IDLE_TIMEOUT': '120', 'GIT_CEILING_DIRECTORIES': top})
def cmd(*a, inproc=False, ok=False):
    p = subprocess.run([exe, *(['--no-daemon'] if inproc else []), *a], cwd=d, env=env, capture_output=True, text=True)
    lines = [l for l in p.stdout.splitlines() if l.startswith('{')]
    v = json.loads(lines[-1]) if lines else {'error': {'code': 'NO ANSWER', 'message': p.stdout + p.stderr}}
    if ok: assert p.returncode == 0 and v.get('ok'), (a, p.stdout, p.stderr)
    return p.returncode, v
def files():
    out = {}
    for r, ds, fs in os.walk(d):
        ds[:] = [x for x in ds if x not in ('.git', 'jobs')]
        for f in fs:
            p = os.path.join(r, f)
            if p.endswith('.mine') or f.startswith('ops'): continue
            try: out[os.path.relpath(p, d)] = open(p, 'rb').read()
            except FileNotFoundError: pass
    return out
def restore(want):
    now = files()
    for p in now.keys() - want.keys(): os.remove(os.path.join(d, p))
    for p, b in want.items():
        if now.get(p) != b:
            os.makedirs(os.path.dirname(os.path.join(d, p)) or d, exist_ok=True)
            open(os.path.join(d, p), 'wb').write(b)
cmd('init', ok=True)
if tool == 'ryueda':
    cmd('rail', 'add', 'VIN', '--id', 'vin', ok=True); cmd('block', 'create', 'B', '--id', 'b', ok=True)
    F, K = 'rails/vin.json', 'name'
    open(d + '/ops.jsonl', 'w').write('\n'.join(json.dumps(o) for o in
        [{'method': 'net.add', 'params': {'block': 'b', 'name': f'N{i}'}} for i in range(4)]
        + [{'method': 'rail.edit', 'params': {'rail': 'vin', 'voltage': '5 V'}}]))
    multi, single = ['batch', 'ops.jsonl'], ['rail', 'edit', 'vin', '--voltage', '5 V']
    look = ['rail', 'list']
    did = lambda v: 'voltage' in v and bool(v['voltage'])
elif tool == 'ryuplm':
    for n in ('P-1', 'P-2'): cmd('item', 'create', n, '--name', n, ok=True)
    F = next(p for p, b in files().items() if p.startswith('items/') and json.loads(b).get('number') == 'P-1')
    K = 'description'
    multi, single = ['bom', 'add', 'P-1', 'P-2', '2'], ['item', 'edit', 'P-1', '--name', 'Bracket']
    look = ['item', 'show', 'P-1']
    did = lambda v: bool(v.get('bom')) or v.get('name') == 'Bracket'
else:
    shutil.copytree(here + '/crates/ryudfm/tests/corpus/minimal-clean', d + '/jobs/minimal-clean')
    shutil.copy(here + '/crates/ryudfm/tests/corpus/minimal-clean.tgz', d + '/jobs/')
    cmd('import', 'jobs/minimal-clean.tgz', ok=True)
    F, K = 'boards/minimal-clean/board.json', 'name'
    b0 = json.loads(files()[F])
    multi, single = ['import', 'jobs/minimal-clean', '--update', 'minimal-clean'], None
    look = ['board', 'show', 'minimal-clean']
    did = lambda v: {k: x for k, x in v.items() if k != K} != {k: x for k, x in b0.items() if k != K}
base = files()
def bare(b):  # the file without the person's field
    v = json.loads(b); v.pop(K, None); return v
def added(now, want): return sorted(now.keys() - want.keys()), sorted(want.keys() - now.keys())
bad, rng = [], random.Random(7)
for ask in [multi, single]:
  if not ask: continue
  for inproc in (False, True):
    restore(base); t = time.time()
    for _ in range(5): restore(base); cmd(*look, inproc=inproc, ok=True)
    t = time.time(); c, v = cmd(*ask, inproc=inproc, ok=True); took = time.time() - t
    done = files(); new, gone = added(done, base)
    want_bare = bare(done[F]) if tool != 'ryuplm' else None
    for mode in ('one', 'burst', 'expect'):
        n = dict(both=0, after=0, lost=0, conflict=0, retried_conflict=0, expect_conflict=0, undone=0, undo_conflict=0)
        for i in range(rounds):
            restore(base)
            extra = []
            rc, lv = cmd(*look, inproc=inproc, ok=True)
            if mode == 'expect':
                rev = lv['result'].get('revision') or lv.get('revision')
                assert rev, lv
                extra = ['--expect', rev]
            k = rng.randint(4, 40) if mode == 'burst' else 1
            waits = [rng.uniform(0, took * (1.2 if k == 1 else .25 / 4)) for _ in range(k)]
            last = [base[F]]
            def hand():
                for j, w in enumerate(waits):
                    time.sleep(w)
                    v = json.loads(base[F]); v[K] = f'MINE{i}x{j}'
                    b = (json.dumps(v, indent=2, sort_keys=True, ensure_ascii=False) + '\n').encode()
                    open(d + '/x.mine', 'wb').write(b); os.replace(d + '/x.mine', os.path.join(d, F)); last[0] = b
            th = threading.Thread(target=hand); th.start()
            rc, v = cmd(*ask, *extra, inproc=inproc); th.join()
            now = files(); what = (tool, ask[0], inproc, mode, i)
            want = dict(base); want[F] = last[0]
            code = v.get('error', {}).get('code')
            if rc:
                if code != 'conflict': bad.append((what, 'refused', v)); continue
                if now != want: bad.append((what, 'a conflict left something', added(now, want), [p for p in want if now.get(p) != want[p]])); continue
                n['conflict'] += 1
                if v['error'].get('details', {}).get('tries'): n['retried_conflict'] += 1
                elif mode == 'expect': n['expect_conflict'] += 1
                else: bad.append((what, 'conflict with no tries', v))
                continue
            if F not in now: bad.append((what, 'the file is gone')); continue
            a = added(now, base)
            if (len(a[0]), len(a[1])) != (len(new), len(gone)): bad.append((what, 'not applied once', a)); continue
            f = json.loads(now[F]); mine = json.loads(last[0])[K]
            if now[F] == last[0]: n['after'] += 1; continue
            if not did(f): bad.append((what, 'ok, but neither', now[F][:300])); continue
            if tool == 'ryuplm' and ask is multi and len(f['bom']) != 1: bad.append((what, 'added twice', f['bom'])); continue
            if want_bare is not None and bare(now[F]) != want_bare: bad.append((what, 'another result', now[F][:400])); continue
            if f.get(K) != mine: n['lost'] += 1; continue
            n['both'] += 1
            if mode == 'expect': bad.append((what, '--expect, and written over a newer save', v)); continue
            if not inproc:
                rc, u = cmd('undo')
                now = files()
                if rc: bad.append((what, 'undo refused', u)); continue
                if now != want: bad.append((what, 'undo left something', added(now, want), [p for p in want if now.get(p) != want[p]])); continue
                n['undone'] += 1
        print(tool, ask[0], 'in process' if inproc else 'daemon', mode, f'{took*1000:.0f} ms', {k: x for k, x in n.items() if x}, flush=True)
cmd('daemon', 'stop')
print('BAD', len(bad))
for b in bad[:12]: print('  ', str(b)[:900])
sys.exit(bool(bad))
