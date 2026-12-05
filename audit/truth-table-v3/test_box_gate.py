from fractions import Fraction as F
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from box_gate import OFFSETS, OPS, SCALES, audited, dashboard, feature, oracle, tol  # noqa: E402

SRC = HERE / 'fixtures' / 'candidate-v0-observations.json'
RAW = SRC.read_bytes()
NEAR = F('1.999999')


def exact(x):
    """Exact decimal literal for a Fraction whose denominator is a power of ten."""
    n, d = x.numerator, x.denominator
    k = 0
    while d % 10 == 0:
        d //= 10
        k += 1
    while d != 1:  # remaining factors of 2 or 5
        m = 5 if d % 2 == 0 else 2
        n, d, k = n * m, d * m // 10, k + 1
    sign, digits = ('-' if n < 0 else ''), str(abs(n)).rjust(k + 1, '0')
    return sign + (digits[:-k] + '.' + digits[-k:] if k else digits)


def matrix(override=None, ok_override=None):
    """A correct 63-row fixture as raw JSON, with exact numerals and optional overrides."""
    override, ok_override = override or {}, ok_override or {}
    rows = []
    for s in SCALES:
        for d in OFFSETS:
            for op in OPS:
                v = override.get((s, d, op), oracle(s, d, op))
                ok = ok_override.get((s, d, op), True)
                rows.append('{"s": %s, "d": %s, "op": "%s", "vol": %s, "ok": %s}' % (
                    exact(s), exact(d), op, exact(v), 'true' if ok else 'false'))
    return ('[' + ','.join(rows) + ']').encode()


def state(report, s, d, op):
    want = (format(float(s), '.10g'), format(float(d), '.10g'), op)
    return next(x['state'] for x in report['cases'] if (x['scale'], x['offset'], x['op']) == want)


class OracleTests(unittest.TestCase):
    def test_exact_thin_overlap(self):
        self.assertEqual(oracle(F(1), NEAR, 'intersect'), F('0.000004'))

    def test_plane_contact_zero(self):
        self.assertEqual(oracle(F(1000), F(2), 'intersect'), 0)

    def test_exact_conservation(self):
        for s in SCALES:
            for d in OFFSETS:
                self.assertEqual(oracle(s, d, 'add') + oracle(s, d, 'intersect'), 16 * s**3)
                self.assertEqual(oracle(s, d, 'cut') + oracle(s, d, 'intersect'), 8 * s**3)

    def test_feature_is_the_sliver_near_contact(self):
        self.assertEqual(feature(F(1), NEAR), F('0.000004'))
        self.assertEqual(feature(F(1), F(0)), 8)       # identical cubes: no zero feature
        self.assertEqual(feature(F(1), F(3)), 8)       # disjoint: the cube itself


class ArchivedBaselineTests(unittest.TestCase):
    def setUp(self):
        self.r = audited(RAW)

    def test_counts(self):
        self.assertEqual(self.r['case_count'], 63)
        self.assertEqual(self.r['counts'], dict(
            EMPTY_REJECTED=12, NONEMPTY_REJECTED=2, PASS=40, WRONG_VOLUME_SUCCESS=9))
        self.assertEqual(self.r['nonempty_gate'], 'FAIL')

    def test_near_contact_add_and_cut_are_not_passes(self):
        # Their error is 33%-150% of the overlap they exist to test.
        for s in SCALES:
            for op in ('add', 'cut'):
                self.assertEqual(state(self.r, s, NEAR, op), 'WRONG_VOLUME_SUCCESS')

    def test_identities_catch_near_contact(self):
        self.assertEqual(self.r['set_identity_counts'], dict(FAIL=2, PASS=15, UNOBSERVABLE=25))
        self.assertEqual(self.r['identity_gate'], 'FAIL')

    def test_dont_trust_producer_pass_or_expected(self):
        d = json.loads(RAW)
        for x in d:
            x['expected'] = 0
            x['pass'] = True
            x['text'] = 'OK'
        self.assertEqual(audited(json.dumps(d).encode())['cases'], self.r['cases'])


class GateBehaviourTests(unittest.TestCase):
    def test_clean_fixture_passes(self):
        r = audited(matrix())
        self.assertEqual(r['nonempty_gate'], 'PASS')
        self.assertEqual(r['identity_gate'], 'PASS')
        self.assertEqual(r['set_identity_counts'], {'PASS': 42})
        self.assertEqual(r['counts'], dict(EMPTY_OK=12, PASS=51))

    def test_sliver_sized_error_on_union_fails(self):
        # Half the overlap missing from the union: 1.25e-7 of total volume, 50% of the feature.
        key = (F(1), NEAR, 'add')
        r = audited(matrix({key: oracle(*key) - F('0.000002')}))
        self.assertEqual(state(r, *key), 'WRONG_VOLUME_SUCCESS')
        self.assertEqual(r['nonempty_gate'], 'FAIL')
        self.assertEqual(r['identity_gate'], 'FAIL')

    def test_tolerance_boundary_is_inclusive(self):
        for s in SCALES:
            for d in (F('0.5'), NEAR, F(3)):
                key, t = (s, d, 'add'), tol(s, d)
                self.assertEqual(state(audited(matrix({key: oracle(*key) + t})), *key), 'PASS')
                self.assertEqual(state(audited(matrix({key: oracle(*key) + t * F(1001, 1000)})), *key),
                                 'WRONG_VOLUME_SUCCESS')

    def test_empty_states(self):
        key = (F(1), F(3), 'intersect')
        self.assertEqual(state(audited(matrix()), *key), 'EMPTY_OK')
        self.assertEqual(state(audited(matrix(ok_override={key: False})), *key), 'EMPTY_REJECTED')
        for ok in (True, False):
            r = audited(matrix({key: F('0.000000001')}, {key: ok}))
            self.assertEqual(state(r, *key), 'WRONG_EMPTY_VOLUME')
            self.assertEqual(r['nonempty_gate'], 'FAIL')

    def test_rejected_nonempty_fails_and_hides_identity(self):
        key = (F(1), F('0.5'), 'intersect')
        r = audited(matrix(ok_override={key: False}))
        self.assertEqual(state(r, *key), 'NONEMPTY_REJECTED')
        self.assertEqual(r['set_identity_counts'], dict(PASS=40, UNOBSERVABLE=2))


class IncompleteEvidenceTests(unittest.TestCase):
    def test_rejected_empty_cannot_certify_identities(self):
        from box_gate import gate_failed
        r = audited(matrix(ok_override={(F(1), F(3), 'intersect'): False}))
        self.assertEqual(r['nonempty_gate'], 'PASS')
        self.assertEqual(r['identity_gate'], 'INCOMPLETE')
        self.assertTrue(gate_failed(r))
        self.assertIn('GATE INCOMPLETE', dashboard(r))
        self.assertNotIn('GATE PASS', dashboard(r))

    def test_exact_fields_preserve_boundary_decision(self):
        key = (F(1), NEAR, 'add')
        r = audited(matrix({key: oracle(*key) + tol(F(1), NEAR) * F(1001, 1000)}))
        row = next(x for x in r['cases'] if x['scale']=='1' and x['offset']=='1.999999' and x['op']=='add')
        self.assertGreater(F(row['exact_abs_error']), F(row['exact_tolerance']))
        self.assertEqual(F(row['exact_expected']), oracle(*key))


class MalformedInputTests(unittest.TestCase):
    def reject(self, raw):
        with self.assertRaises((ValueError, KeyError, TypeError)):
            audited(raw)

    def test_missing_and_duplicate_case(self):
        d = json.loads(RAW)
        self.reject(json.dumps(d[:-1]).encode())
        self.reject(json.dumps(d + [d[0]]).encode())

    def test_nan_infinity_and_non_boolean(self):
        d = json.loads(RAW)
        for k, v in (('vol', float('nan')), ('vol', float('inf')), ('ok', 1), ('vol', '8'),
                     ('vol', True), ('vol', -1), ('op', 'xor'), ('op', ['add'])):
            self.reject(json.dumps([dict(d[0], **{k: v})] + d[1:]).encode())

    def test_duplicate_key_inside_row(self):
        # Without this, {"ok": false, "ok": true} silently keeps the last value.
        raw = matrix().replace(b'"ok": true}', b'"ok": false, "ok": true}', 1)
        self.reject(raw)

    def test_shape_and_size(self):
        self.reject(b'{}')
        self.reject(b'[1]')
        self.reject(b'not json')
        padded = matrix() + b' ' * 2_000_000   # valid content, only the size is wrong
        with self.assertRaisesRegex(ValueError, 'oversized'):
            audited(padded)
        row = json.loads(RAW)[0]
        self.reject(json.dumps([{k: v for k, v in row.items() if k != 'vol'}]).encode())

    def test_absurd_magnitudes(self):
        d = json.loads(RAW)
        for literal in (b'1e999', b'1' + b'0' * 120):
            raw = json.dumps([dict(d[0], vol=0)] + d[1:]).encode().replace(b'"vol": 0,', b'"vol": ' + literal + b',', 1)
            self.reject(raw)


class DashboardTests(unittest.TestCase):
    def test_archived_dashboard(self):
        h = dashboard(audited(RAW))
        self.assertIn('GATE FAIL', h)
        self.assertIn('Largest silent error', h)
        self.assertIn('<b>1000</b>, offset <b>1.999999</b>', h)   # worst case, picked from data
        self.assertEqual(h.count('<tr>'), 66)
        self.assertEqual(h.count('<details open>'), 3)            # every scale has a failure
        for banned in ('<script', 'http', 'src=', '@import', 'url('):
            self.assertNotIn(banned, h)

    def test_clean_dashboard_makes_no_failure_claim(self):
        h = dashboard(audited(matrix()))
        self.assertIn('GATE PASS', h)
        self.assertIn('No nonempty failures', h)
        self.assertNotIn('geometrically wrong', h)
        self.assertNotIn('<details open>', h)

    def test_rejection_only_dashboard(self):
        h = dashboard(audited(matrix(ok_override={(F(1), F('0.5'), 'intersect'): False})))
        self.assertIn('GATE FAIL', h)
        self.assertIn('Nonempty results failed', h)
        self.assertNotIn('Largest silent error', h)


class CliTests(unittest.TestCase):
    def run_gate(self, *args, cwd=HERE):
        return subprocess.run([sys.executable, '-B', str(HERE / 'box_gate.py'), *map(str, args)],
                              capture_output=True, text=True, cwd=cwd)

    def test_exit_codes(self):
        self.assertEqual(self.run_gate(SRC).returncode, 0)
        self.assertEqual(self.run_gate(SRC, '--enforce').returncode, 3)
        with tempfile.TemporaryDirectory() as tmp:
            clean, bad = Path(tmp) / 'clean.json', Path(tmp) / 'bad.json'
            clean.write_bytes(matrix())
            incomplete = Path(tmp) / 'incomplete.json'
            incomplete.write_bytes(matrix(ok_override={(F(1), F(3), 'intersect'): False}))
            self.assertEqual(self.run_gate(incomplete, '--enforce').returncode, 3)
            bad.write_bytes(b'[]')
            self.assertEqual(self.run_gate(clean, '--enforce').returncode, 0)
            r = self.run_gate(bad, '--enforce')
            self.assertEqual(r.returncode, 1)
            self.assertIn('invalid observations', r.stderr)
            self.assertEqual(self.run_gate(Path(tmp) / 'absent.json').returncode, 1)

    def test_runs_from_any_directory_and_reproduces_shipped_artifacts(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            r = self.run_gate(SRC, '--report', out / 'e.json', '--html', out / 'h.html', cwd=tmp)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((out / 'e.json').read_bytes(), (HERE / 'evidence.json').read_bytes())
            self.assertEqual((out / 'h.html').read_bytes(), (HERE / 'Boolean_Truth_Table.html').read_bytes())


if __name__ == '__main__':
    unittest.main()
