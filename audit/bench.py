import json, os, subprocess, sys, time, glob, statistics
B = sys.argv[1]; files = sys.argv[2:]
def run(f, kernel):
    env = dict(os.environ); env['SOLIDA_BOOLEAN'] = kernel
    ts = []; j = None
    for _ in range(3):
        t = time.perf_counter()
        r = subprocess.run([B, 'eval', '--json', f], capture_output=True, text=True, env=env, timeout=600)
        ts.append(time.perf_counter() - t)
        try: j = json.loads(r.stdout)
        except ValueError: j = {'ok': False, 'error': r.stdout[-120:] + r.stderr[-120:]}
    parts = j.get('parts') or {}
    return dict(ms=statistics.median(ts) * 1000, ok=j.get('ok'), err=(j.get('error') or '')[:100],
                vol=round(sum(p['volume'] for p in parts.values()), 6), faces=sum(p['faces'] for p in parts.values()),
                wt=all(p['watertight'] for p in parts.values()) if parts else None)
rows = []
for f in files:
    l, e = run(f, 'legacy'), run(f, 'exact')
    rows.append(dict(file=os.path.basename(f), legacy=l, exact=e, ratio=round(e['ms'] / l['ms'], 2)))
    print(f"{os.path.basename(f):28s} legacy {l['ms']:8.1f}ms ok={l['ok']!s:5} vol={l['vol']:<12} F={l['faces']:<6} | exact {e['ms']:8.1f}ms ok={e['ok']!s:5} vol={e['vol']:<12} F={e['faces']:<6} x{rows[-1]['ratio']}  {e['err'][:60]}")
json.dump(rows, open('bench.json', 'w'), indent=1)
