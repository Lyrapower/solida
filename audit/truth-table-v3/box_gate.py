#!/usr/bin/env python3
"""Independent, standard-library gate for equal axis-aligned cube Boolean fixtures.

Two cubes of half-width s, the second shifted by d*s along one axis, are combined
with add / cut / intersect. Expected volumes are exact rationals derived from the
dimensions alone. The producer's own `expected`, `pass` and `text` fields are ignored.
"""
import argparse
from collections import Counter
from decimal import Decimal
from fractions import Fraction as F
import hashlib
import html
import json
from pathlib import Path

SCHEMA = 3
SCALES = tuple(map(F, ('0.001', '1', '1000')))
OFFSETS = tuple(map(F, ('0', '0.5', '1', '1.999999', '2', '2.000001', '3')))
OPS = ('add', 'cut', 'intersect')
KEYS = {(s, d, op) for s in SCALES for d in OFFSETS for op in OPS}

ABS_FLOOR = F(1, 10**13)   # x half-width cubed: absolute noise floor
REL_FEATURE = F(1, 10**6)  # x smallest feature volume of the configuration
TOLERANCE_RULE = ('max(1e-13 x half-width^3, 1e-6 x smallest positive feature volume), '
                  'features = {cube, overlap, cube - overlap}')

FAILING = ('NONEMPTY_REJECTED', 'WRONG_VOLUME_SUCCESS', 'WRONG_EMPTY_VOLUME')


def q(x):
    """JSON number -> exact Fraction. Rejects bools, strings, NaN/Inf and absurd magnitudes."""
    if isinstance(x, bool) or not isinstance(x, (int, Decimal)):
        raise ValueError('not a JSON number')
    if isinstance(x, Decimal):
        if not x.is_finite() or abs(x.adjusted()) > 100:
            raise ValueError('invalid number magnitude')
    elif abs(x) >= 10**100:
        raise ValueError('invalid number magnitude')
    return F(x)


def overlap(s, d):
    return max(F(0), 2 - d) * 4 * s**3


def oracle(s, d, op):
    cube, ov = 8 * s**3, overlap(s, d)
    return {'add': 2 * cube - ov, 'cut': cube - ov, 'intersect': ov}[op]


def feature(s, d):
    """Smallest positive volume the configuration contains.

    A near-contact case exists to test the thin overlap. Measuring error against the
    total volume would let an error as large as that overlap pass on add and cut.
    """
    cube, ov = 8 * s**3, overlap(s, d)
    return min(v for v in (cube, ov, cube - ov) if v > 0)


def tol(s, d):
    # Explicit audit threshold, not an assertion of the engine's native tolerance.
    return max(ABS_FLOOR * s**3, REL_FEATURE * feature(s, d))


def fmt(x):
    return format(float(x), '.10g')


def _no_duplicate_keys(pairs):
    out = {}
    for k, v in pairs:
        if k in out:
            raise ValueError(f'duplicate key {k!r} in row')
        out[k] = v
    return out


def _nonfinite(_):
    raise ValueError('nonfinite number')


def classify(expected, observed, ok, tolerance):
    if not expected:
        if observed:
            return 'WRONG_EMPTY_VOLUME'
        return 'EMPTY_OK' if ok else 'EMPTY_REJECTED'
    if not ok:
        return 'NONEMPTY_REJECTED'
    return 'PASS' if abs(observed - expected) <= tolerance else 'WRONG_VOLUME_SUCCESS'


def audited(raw):
    if len(raw) > 2_000_000:
        raise ValueError('oversized fixture')
    data = json.loads(raw, parse_float=Decimal, parse_constant=_nonfinite,
                      object_pairs_hook=_no_duplicate_keys)
    if not isinstance(data, list):
        raise ValueError('fixture is not a list')
    seen = {}
    for row in data:
        if not isinstance(row, dict):
            raise ValueError('invalid row')
        s, d, op = q(row['s']), q(row['d']), row['op']
        key = s, d, op
        if key not in KEYS or key in seen:
            raise ValueError(f'unexpected or duplicate case {key}')
        v, ok = q(row['vol']), row['ok']
        if type(ok) is not bool or v < 0:
            raise ValueError('invalid observation')
        exp = oracle(s, d, op)
        seen[key] = (classify(exp, v, ok, tol(s, d)), exp, v, ok)
    if seen.keys() != KEYS:
        raise ValueError(f'incomplete fixture: missing {len(KEYS - seen.keys())}')

    identities = []
    for s in SCALES:
        for d in OFFSETS:
            a, c, i = (seen[s, d, op] for op in OPS)
            for name, parts, target in (('union + intersection', (a, i), 16 * s**3),
                                        ('difference + intersection', (c, i), 8 * s**3)):
                if not all(p[3] for p in parts):
                    state = 'UNOBSERVABLE'
                else:
                    err = abs(sum(p[2] for p in parts) - target)
                    state = 'PASS' if err <= len(parts) * tol(s, d) else 'FAIL'
                identities.append(dict(scale=fmt(s), offset=fmt(d), identity=name, state=state))

    cases = []
    for (s, d, op), (state, e, v, ok) in sorted(seen.items()):
        err, feat = abs(v - e), feature(s, d)
        cases.append(dict(
            scale=fmt(s), offset=fmt(d), op=op, state=state, ok=ok,
            expected=fmt(e), observed=fmt(v), abs_error=fmt(err),
            exact_expected=str(e), exact_observed=str(v), exact_abs_error=str(err),
            exact_tolerance=str(tol(s, d)),
            relative_error_pct=fmt(err * 100 / e) if e else None,
            feature=fmt(feat), error_vs_feature_pct=fmt(err * 100 / feat),
            tolerance=fmt(tol(s, d))))

    counts = Counter(x[0] for x in seen.values())
    id_counts = Counter(x['state'] for x in identities)
    return dict(
        schema=SCHEMA,
        observations_sha256=hashlib.sha256(raw).hexdigest(),
        tolerance_rule=TOLERANCE_RULE,
        case_count=len(seen),
        counts=dict(sorted(counts.items())),
        nonempty_gate='FAIL' if any(counts[n] for n in FAILING) else 'PASS',
        set_identity_counts=dict(sorted(id_counts.items())),
        identity_gate=('FAIL' if id_counts['FAIL'] else
                       'INCOMPLETE' if id_counts['UNOBSERVABLE'] else 'PASS'),
        identities=identities,
        cases=cases)


def gate_failed(r):
    return r['nonempty_gate'] != 'PASS' or r['identity_gate'] != 'PASS'


CSS = (':root{color-scheme:dark;font-family:system-ui,sans-serif;background:#111a21;color:#e4edf0}'
       'main{max-width:1120px;margin:auto;padding:clamp(16px,4vw,48px)}'
       'h1{font-size:clamp(2rem,6vw,4rem);line-height:1;margin:.3em 0}h2{margin:.2em 0 .4em}'
       'p{line-height:1.55}small{color:#a8b8c1}'
       '.verdict{display:inline-block;font-weight:700;letter-spacing:.04em;padding:6px 12px;'
       'border-radius:8px;border:1px solid currentColor}'
       '.cards{display:flex;gap:10px;flex-wrap:wrap;margin:22px 0}'
       '.cards div,details{background:#1d2a34;border:1px solid #344757;border-radius:10px;padding:12px}'
       'code{overflow-wrap:anywhere}.hero{border-left:4px solid #f6ad7c;padding:0 16px;margin:22px 0}'
       '.hero.clean{border-color:#a8e5b7}.table{overflow:auto}'
       'table{width:100%;text-align:left;border-collapse:collapse;font-variant-numeric:tabular-nums;font-size:.92rem}'
       'td,th{padding:8px 10px;border-bottom:1px solid #344757;white-space:nowrap}'
       'td.state{white-space:normal;min-width:9.5em}'
       'td.num,th.num{text-align:right}.good{color:#a8e5b7}.bad{color:#ffb5a6}.skip{color:#e6cf8b}'
       'summary{cursor:pointer}details{margin:10px 0}')

COLORS = {'PASS': 'good', 'EMPTY_OK': 'good', 'EMPTY_REJECTED': 'skip', 'FAIL': 'bad',
          'UNOBSERVABLE': 'skip', 'NONEMPTY_REJECTED': 'bad', 'WRONG_VOLUME_SUCCESS': 'bad',
          'WRONG_EMPTY_VOLUME': 'bad'}


def _label(state):
    return state.replace('_', ' ')


def _pct(text):
    """Four significant figures for display; evidence.json keeps ten."""
    return format(float(text), '.4g')


def _hero(r):
    """Headline block chosen from the data, so it stays true after the kernel changes."""
    e = html.escape
    silent = [x for x in r['cases'] if x['state'] == 'WRONG_VOLUME_SUCCESS']
    if silent:
        w = max(silent, key=lambda x: float(x['error_vs_feature_pct']))
        return ('<div class="hero"><h2>Largest silent error</h2><p>Half-width <b>{}</b>, offset <b>{}</b>, '
                '<b>{}</b>: expected <b>{}</b>, observed <b>{}</b>. The engine returned success. The error is '
                '<b>{}%</b> of the smallest feature in this configuration and <b>{}%</b> of the expected '
                'volume. A successful return can still be geometrically wrong.</p></div>').format(
                    e(w['scale']), e(w['offset']), e(w['op']), e(w['expected']), e(w['observed']),
                    e(_pct(w['error_vs_feature_pct'])), e(_pct(w['relative_error_pct'])))
    if r['nonempty_gate'] == 'FAIL':
        return ('<div class="hero"><h2>Nonempty results failed</h2><p>No silently wrong volume was returned, '
                'but at least one nonempty result was rejected or an empty result carried volume. '
                'See the rows marked below.</p></div>')
    return ('<div class="hero clean"><h2>No nonempty failures</h2><p>Every nonempty result in this matrix '
            'is within tolerance of its exact volume.</p></div>')


def dashboard(r):
    e = html.escape
    status = ('FAIL' if r['nonempty_gate'] == 'FAIL' or r['identity_gate'] == 'FAIL'
              else 'INCOMPLETE' if gate_failed(r) else 'PASS')
    parts = ['<!doctype html><html lang="en"><meta charset="utf-8">'
             '<meta name="viewport" content="width=device-width,initial-scale=1">'
             '<title>Solida | Boolean truth table</title><style>' + CSS + '</style><main>',
             '<small>ASSURANCE / IMPORTED OBSERVATIONS</small><h1>Boolean truth table</h1>',
             '<p>Exact analytic cube volumes, compared with the archived candidate output. '
             'The engine was not rerun here. This gate is not a general B-rep certificate.</p>',
             '<p><span class="verdict {}">GATE {}</span></p>'.format(
                 'bad' if status == 'FAIL' else 'skip' if status == 'INCOMPLETE' else 'good', status)]
    cards = [(_label(k).title(), v, COLORS[k]) for k, v in r['counts'].items()]
    cards += [('Identity ' + _label(k).title(), v, COLORS[k]) for k, v in r['set_identity_counts'].items()]
    parts.append('<div class="cards">' + ''.join(
        f'<div><small>{e(k)}</small><br><strong class="{c}">{v}</strong></div>' for k, v, c in cards) + '</div>')
    parts.append(_hero(r))
    for s in map(fmt, SCALES):
        rows = [x for x in r['cases'] if x['scale'] == s]
        is_open = any(COLORS[x['state']] == 'bad' for x in rows)
        parts.append(f'<details{" open" if is_open else ""}><summary>Cube half-width {e(s)}</summary>'
                     '<div class="table"><table><thead><tr><th scope="col">Offset / half-width</th>'
                     '<th scope="col">Operation</th><th scope="col" class="num">Expected</th>'
                     '<th scope="col" class="num">Observed</th>'
                     '<th scope="col" class="num">Error / smallest feature</th>'
                     '<th scope="col">Result</th></tr></thead><tbody>')
        for x in rows:
            parts.append('<tr><td>{}</td><td>{}</td><td class="num">{}</td><td class="num">{}</td>'
                         '<td class="num">{}%</td><td class="state {}">{}</td></tr>'.format(
                             e(x['offset']), e(x['op']), e(x['expected']), e(x['observed']),
                             e(_pct(x['error_vs_feature_pct'])), COLORS[x['state']], e(_label(x['state']))))
        parts.append('</tbody></table></div></details>')
    parts.append('<p><small>Tolerance: ' + e(r['tolerance_rule']) + '.<br>Input SHA-256: <code>'
                 + e(r['observations_sha256']) + '</code></small></p></main></html>')
    return '\n'.join(parts) + '\n'


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument('observations', type=Path)
    p.add_argument('--report', type=Path, help='write the full JSON evidence here')
    p.add_argument('--html', type=Path, help='write the offline dashboard here')
    p.add_argument('--enforce', action='store_true', help='exit 3 when the gate fails or evidence is incomplete')
    args = p.parse_args(argv)
    try:
        with args.observations.open('rb') as source:
            r = audited(source.read(2_000_001))
    except (ValueError, KeyError, TypeError, OSError, RecursionError) as err:
        p.exit(1, f'invalid observations: {err}\n')
    if args.report:
        args.report.write_text(json.dumps(r, indent=2) + '\n', encoding='utf-8')
    if args.html:
        args.html.write_text(dashboard(r), encoding='utf-8')
    print(json.dumps({k: v for k, v in r.items() if k not in ('cases', 'identities')}, ensure_ascii=False))
    return 3 if args.enforce and gate_failed(r) else 0


if __name__ == '__main__':
    raise SystemExit(main())
