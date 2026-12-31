#!/usr/bin/env python3
"""Scratch (#2492): the real window loading a model cold, main against the
change, on the machine's graphics card. Builds nothing, reads no network,
writes only under the folder it is in, and stops only what it started.

  zz-card.py [--adapter "RTX 5060"] [--models springs,v02] [--rounds 3]
             [--draw every] [--check-only]

It ends at once unless the window itself says it draws with `--adapter`."""
import argparse, glob, hashlib, os, re, shutil, signal, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.realpath(__file__))
ap = argparse.ArgumentParser()
ap.add_argument('--adapter', default='RTX 5060')
ap.add_argument('--models', default='springs,v02')
ap.add_argument('--rounds', type=int, default=3)
ap.add_argument('--draw', default='')
ap.add_argument('--check-only', action='store_true')
A = ap.parse_args()
TICK = os.sysconf('SC_CLK_TCK')
WORK = os.path.join(HERE, 'work')
started = []


def say(*a):
    print(*a, flush=True)


def ticks(pid):
    with open(f'/proc/{pid}/stat') as f:
        f = f.read().rsplit(')', 1)[1].split()
    return (int(f[11]) + int(f[12])) / TICK


def running(exe):
    """This user's processes of exactly this program."""
    out = []
    for p in glob.glob('/proc/[0-9]*'):
        try:
            if os.readlink(p + '/exe') == exe:
                out.append(int(p[6:]))
        except OSError:
            pass
    return out


def env(run, **more):
    e = dict(os.environ, RYUCAD_CACHE_DIR=WORK + '/cache', RYUCAD_CONFIG_DIR=WORK + '/config',
             RYUCAD_RUNTIME_DIR=run, RYUCAD_IDLE_TIMEOUT='120', GIT_CONFIG_GLOBAL='/dev/null',
             RYUCAD_APP_HEARTBEAT='0.1')
    e.update(more)
    return e


def stop(exe):
    for sig in (signal.SIGTERM, signal.SIGKILL):
        for p in running(exe):
            try:
                os.kill(p, sig)
            except OSError:
                pass
        end = time.time() + 10
        while running(exe) and time.time() < end:
            time.sleep(0.05)


def num(line, key):
    m = re.search(re.escape(key) + r'(\d+)', line)
    return int(m[1]) if m else 0


def window(build, model, draw, most=900, look=False):
    exe, app = f'{HERE}/{build}/ryucad', f'{HERE}/{build}/ryucad-app'
    assert not running(exe) and not running(app), 'one of its programs is running already'
    # A short path: sockets' names are short.
    run = tempfile.mkdtemp(prefix='zzc-')
    shutil.rmtree(WORK + '/cache/v1/meshes', ignore_errors=True)
    err = open(f'{WORK}/{build}.err', 'wb')
    app_p = subprocess.Popen([app, f'{HERE}/models/{model}'], env=env(run, **({'ZZ_DRAW': draw} if draw else {})),
                             stdout=subprocess.DEVNULL, stderr=err)
    t0 = None
    came, quiet, card, line, opened, load = [], 0, None, '', time.time(), []
    try:
        while quiet < 40:
            time.sleep(0.05)
            if app_p.poll() is not None:
                sys.exit(f'the window went: {open(err.name).read()[-1500:]}')
            if time.time() - opened > most:
                sys.exit(f'{build} {model}: not done in {most} s: {line}')
            try:
                log = open(run + '/ryucad-app.log').read()
            except OSError:
                continue
            if card is None:
                m = re.search(r'adapter: (.*)', log)
                if not m:
                    continue
                card = m[1]
                say(f'  window draws with: {card}')
                if A.adapter not in card:
                    sys.exit(f'NOT {A.adapter}: stopped, nothing measured')
            alive = [l for l in log.splitlines() if ' alive: ' in l]
            if not alive:
                continue
            line = alive[-1]
            n, asked = num(line, 'meshes '), num(line, 'asked ')
            if asked and t0 is None:
                t0 = time.time()
                if shutil.which('nvidia-smi'):
                    smi = subprocess.run(['nvidia-smi'], capture_output=True, text=True).stdout
                    say(f'  nvidia-smi lists the window: {str(app_p.pid) in smi}')
            if t0 and (not came or came[-1][1] != n):
                came.append((time.time() - t0, n))
            quiet = quiet + 1 if t0 and not asked and n else 0
            if look and quiet > 5:
                break
        d = running(exe)
        cpu = ticks(app_p.pid), sum(map(ticks, d))
    finally:
        app_p.kill()
        app_p.wait()
        stop(exe)
        shutil.rmtree(run, ignore_errors=True)
    every = max(n for _, n in came)
    at = lambda q: next(t for t, n in came if n >= q * every)
    say(f'RESULT {model} {build}{":" + draw if draw else ""} bodies {every} | first {at(1 / every):.2f} half {at(.5):.2f} '
        f'90% {at(.9):.2f} last {at(1):.2f} | cpu window {cpu[0]:.1f} daemon {cpu[1]:.1f} | frames {num(line, "frames ")} '
        f'| load {os.getloadavg()[0]:.1f}')


def main():
    os.makedirs(WORK + '/config', exist_ok=True)
    sums = {}
    for b in ('main', 'new'):
        for f in ('ryucad', 'ryucad-app'):
            sums[b, f] = hashlib.sha256(open(f'{HERE}/{b}/{f}', 'rb').read()).hexdigest()
            say(sums[b, f], b, f)
    assert sums['main', 'ryucad-app'] != sums['new', 'ryucad-app'], 'the two windows are one program'
    say(f'processors {os.cpu_count()} load {os.getloadavg()} DISPLAY={os.environ.get("DISPLAY")} WAYLAND_DISPLAY={os.environ.get("WAYLAND_DISPLAY")}')
    if A.check_only:
        return
    for model in A.models.split(','):
        # Bodies built once by each program, so that only meshing is timed.
        for b in ('main', 'new'):
            run, exe, t = tempfile.mkdtemp(prefix='zzc-'), f'{HERE}/{b}/ryucad', time.time()
            r = subprocess.run([exe, 'rebuild'], cwd=f'{HERE}/models/{model}', env=env(run), capture_output=True, text=True)
            stop(exe)
            shutil.rmtree(run, ignore_errors=True)
            say(f'{model} {b} bodies built in {time.time() - t:.1f} s, exit {r.returncode}')
        for r in range(A.rounds):
            order = ['main', 'new'] if r % 2 == 0 else ['new', 'main']
            for b in order:
                window(b, model, A.draw)
    say('DONE')


try:
    main()
finally:
    for b in ('main', 'new'):
        for f in ('ryucad', 'ryucad-app'):
            stop(f'{HERE}/{b}/{f}')
