"""Export Astra's 63-case analytic box matrix (audit/boolean-oracle.mjs design) from a native
solida/forma CLI, in the truth-table fixture format: rows {s, d, op, expected, vol, ok, pass, text}.

usage: python3 export_observations.py <forma-binary> <strict|kernel> <out.json> [legacy]

  strict  eval --strict, exactly as boolean-oracle.mjs: an exactly empty result is refused (ok=false).
  kernel  eval --no-strict: the kernel's set-algebra result. An empty result is reported as a
          success with volume 0; an invalid solid is still ok=false.
  legacy  sets SOLIDA_BOOLEAN=legacy (the old tolerance kernel) for comparison.

The gate ignores expected/pass/text; they are kept only for parity with the original fixture.
"""
import json, os, subprocess, sys

B, mode, out = sys.argv[1], sys.argv[2], sys.argv[3]
assert mode in ('strict', 'kernel')
env = dict(os.environ)
env.pop('SOLIDA_BOOLEAN', None)
if len(sys.argv) > 4 and sys.argv[4] == 'legacy':
    env['SOLIDA_BOOLEAN'] = 'legacy'
flag = '--strict' if mode == 'strict' else '--no-strict'
rows = []
for s in [0.001, 1, 1000]:
    for d in [0, 0.5, 1, 1.999999, 2, 2.000001, 3]:
        for op in ['add', 'cut', 'intersect']:
            overlap = max(0, 2 - d) * 4 * s**3
            expected = 16 * s**3 - overlap if op == 'add' else 8 * s**3 - overlap if op == 'cut' else overlap
            code = f"a = box({2*s},{2*s},{2*s}) | {op}(box({2*s},{2*s},{2*s}) | move({d*s},0,0))"
            r = subprocess.run([B, 'eval', '--json', flag, '-'], input=code, capture_output=True, text=True, env=env, timeout=120)
            try:
                j = json.loads(r.stdout)
            except ValueError:
                j = {'ok': False, 'error': (r.stdout + r.stderr)[:300]}
            vol = sum(p['volume'] for p in (j.get('parts') or {}).values())
            ok = bool(j.get('ok'))
            rows.append(dict(s=s, d=d, op=op, expected=expected, vol=vol, ok=ok,
                             **{'pass': ok and abs(vol - expected) <= max(1e-15, 1e-6 * s**3)},
                             text=j.get('text') or j.get('error') or ''))
with open(out, 'w') as f:
    json.dump(rows, f, indent=2)
print(json.dumps({'mode': mode, 'kernel': env.get('SOLIDA_BOOLEAN', 'exact'), 'cases': len(rows),
                  'ok': sum(r['ok'] for r in rows)}))
