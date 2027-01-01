"""Scratch (#2612): what each of an agent's slow commands waited for.
trace.py <trace> <agent log> <name>"""
import sys, collections
ev = [l.split(maxsplit=3) for l in open(sys.argv[1])]
ev = sorted((int(t), e, c, d.strip()) for t, e, c, d in ev)
# Spans: the lock held; a request's wait; an answer being sent; syncs; the window busy.
held, sync, sending, wait = [], [], [], []
open_ = {}
for t, e, c, d in ev:
    if e == 'arrive': open_['w', c] = (t, d)
    elif e == 'locked':
        if ('w', c) in open_:
            a, m = open_.pop(('w', c)); wait.append((a, t, m))
        open_['h', c] = (t, d)
    elif e == 'free' and ('h', c) in open_:
        a, m = open_.pop(('h', c)); held.append((a, t, m)); open_['s', c] = (t, m)
    elif e == 'sent' and ('s', c) in open_:
        a, m = open_.pop(('s', c)); sending.append((a, t, 'sending ' + m))
    elif e == 'sync': open_['y', c] = (t, 'sync')
    elif e == 'synced' and ('y', c) in open_:
        a, m = open_.pop(('y', c)); sync.append((a, t, 'sync'))
cmds, busy = [], []
for l in open(sys.argv[2]):
    f = l.split()
    if f[0] == 'cmd': cmds.append((f[1], *map(int, f[2:])))
    else: busy.append((int(f[1]), int(f[2]), 'window busy'))
def over(spans, a, b, least=300):
    by = collections.Counter()
    for s, e, m in spans:
        o = min(e, b) - max(s, a)
        if o > 0: by[m] += o
    return {m: round(o / 1000, 1) for m, o in by.most_common() if o >= least}
own = {'read': 'feature.list', 'write': 'appearance.set'}
name = sys.argv[3]
def pc(v, q): v = sorted(v); return v[int((len(v) - 1) * q)] if v else 0
for kind in ('read', 'write'):
    cs = [c for c in cmds if c[0] == kind]
    ms = lambda i, j: [(c[j] - c[i]) / 1000 for c in cs]
    tot = ms(1, 4)
    print(f"TRACE {name} {kind} n {len(cs)} mean {sum(tot)/len(tot):.1f} median {pc(tot,.5):.1f} p75 {pc(tot,.75):.1f} p90 {pc(tot,.9):.1f} p95 {pc(tot,.95):.1f} p99 {pc(tot,.99):.1f} most {max(tot):.1f} ms; over 5 ms {sum(t>5 for t in tot)}, over 20 {sum(t>20 for t in tot)}, over 50 {sum(t>50 for t in tot)}")
    for what, i, j in (('connect', 1, 2), ('hello', 2, 3), ('call', 3, 4)):
        v = ms(i, j); print(f"TRACE {name} {kind}   {what}: mean {sum(v)/len(v):.2f} p90 {pc(v,.9):.1f} most {max(v):.1f}")
    # Why the slow ones are slow, added up.
    slow = [c for c in cs if c[4] - c[1] > 4000]
    agg = collections.Counter(); seen = collections.Counter()
    for c in slow:
        o = over([h for h in held if h[2] not in (own[kind], 'session.hello')], c[1], c[4])
        for m, x in o.items(): agg['lock held by ' + m] += x; seen['lock held by ' + m] += 1
        for spans, pre in ((sending, ''), (busy, ''), (sync, '')):
            for m, x in over(spans, c[1], c[4]).items():
                if own[kind] in m: continue
                agg[pre + m] += x; seen[pre + m] += 1
        for m, x in over([h for h in held if h[2] == own[kind]], c[1], c[4]).items(): agg['its own work'] += x; seen['its own work'] += 1
    print(f"TRACE {name} {kind} the {len(slow)} over 4 ms took {sum(c[4]-c[1] for c in slow)/1000:.0f} ms, beside them: " + '; '.join(f"{m} {x:.0f} ms in {seen[m]}" for m, x in agg.most_common(8)))
    for c in sorted(slow, key=lambda c: c[1] - c[4])[:6]:
        print(f"TRACE {name} {kind}   {(c[4]-c[1])/1000:.1f} ms (connect {(c[2]-c[1])/1000:.1f} hello {(c[3]-c[2])/1000:.1f} call {(c[4]-c[3])/1000:.1f}): held {over(held,c[1],c[4])} sending {over(sending,c[1],c[4])} {over(busy,c[1],c[4])} {over(sync,c[1],c[4])}")
# What follows a write, in time since it ended.
ws = [c[4] for c in cmds if c[0] == 'write']
after = collections.defaultdict(list)
for s, e, m in held:
    w = [x for x in ws if x <= s]
    if w and m not in ('feature.list', 'appearance.set', 'session.hello') and e - s > 300: after[m].append(((s - w[-1]) / 1000, (e - s) / 1000))
for m, v in sorted(after.items(), key=lambda x: -sum(b for a, b in x[1]))[:8]:
    st = [a for a, b in v]; du = [b for a, b in v]
    print(f"TRACE {name} held by {m}: {len(v)} times, begins {pc(st,.1):.0f}/{pc(st,.5):.0f}/{pc(st,.9):.0f} ms after a write ended, for {pc(du,.5):.1f} ms, most {max(du):.1f}")
sd = [(e - s) / 1000 for s, e, m in sync]
if sd: print(f"TRACE {name} syncs {len(sd)} median {pc(sd,.5):.1f} p99 {pc(sd,.99):.1f} most {max(sd):.1f} ms")

# Every step of the longest writes, and what the same disk did then.
try: stalls = [tuple(map(int, l.split())) for l in open(sys.argv[4])]
except (IndexError, OSError): stalls = []
if stalls:
    d = [(b - a) / 1000 for a, b in stalls]
    print(f"TRACE {name} disk probe: {len(d)} small writes, median {pc(d,.5):.2f} p99 {pc(d,.99):.1f} most {max(d):.1f} ms; over 50 ms {sum(x>50 for x in d)}")
longest = [c for c in cmds if c[4] - c[1] > 100000]
hit = sum(any(b - a > 50000 and a < c[4] and b > c[1] for a, b in stalls) for c in longest)
print(f"TRACE {name} commands over 100 ms: {len(longest)}, the disk probe stalled over 50 ms during {hit}")
for c in longest:
    print(f"TRACE {name} LONG {c[0]} {(c[4]-c[1])/1000:.0f} ms, disk probe: " + ', '.join(f"{(a-c[3])/1000:.0f}..{(b-c[3])/1000:.0f}" for a, b in stalls if b - a > 20000 and a < c[4] and b > c[1]))
    last = c[3]
    for t, e, k, x in ev:
        if c[3] <= t <= c[4]:
            if t - last > 5000: print(f"TRACE {name} LONG      {(t-last)/1000:.1f} ms before: {e} {x}")
            last = t
    if c[4] - last > 5000: print(f"TRACE {name} LONG      {(c[4]-last)/1000:.1f} ms after: {[x[1:] for x in ev if x[0] <= c[4]][-1]}")
