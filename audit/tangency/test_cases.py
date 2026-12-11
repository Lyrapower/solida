"""Checks of the case package itself.

python3 -B -m unittest -v            (from audit/tangency)
SOLIDA_BIN=<solida forma> ...        adds the real-engine check
"""
import json, math, os, stat, tempfile, textwrap, unittest
from pathlib import Path

import cases
import run_cases


class Expected(unittest.TestCase):
    def test_prism_matches_the_closed_form(self):
        for r, h, n in [(1, 2, 64), (2, 2, 64), (1, 3, 48)]:
            self.assertAlmostEqual(cases.prism(r, h, n), 0.5 * n * r * r * math.sin(2 * math.pi / n) * h, places=12)

    def test_clip_of_identical_polygons_is_the_polygon(self):
        p = cases.ngon(1, 64)
        self.assertAlmostEqual(cases.area(cases.clip(p, p)), cases.area(p), places=12)

    def test_core_filling_its_bore_gives_the_solid_cylinder(self):
        self.assertAlmostEqual(cases.tube_plus_core(64), cases.prism(2, 2, 64), places=12)

    def test_a_48_gon_does_not_fill_a_64_gon_bore(self):
        # Unfilled bore = bore minus (core within bore). The core is partly outside the bore, so
        # the gap is at least bore minus core, and less than the whole bore.
        gap = cases.prism(2, 2, 64) - cases.tube_plus_core(48)
        self.assertGreater(gap, cases.prism(1, 2, 64) - cases.prism(1, 2, 48))
        self.assertLess(gap, cases.prism(1, 2, 64) * 0.01)

    def test_diamond_plug_matches_the_closed_form(self):
        # Independent of clip(): for 1 <= r <= 2 the diamond lies in the bore except four tips,
        # each a triangle of area (r - 1)^2 beyond a bore wall, so the union is 12 + 2r^2 - 4(r - 1)^2.
        from fractions import Fraction as F
        for r in (F(1), F(3, 2), 1 + F(1, 1024), F(2)):
            self.assertAlmostEqual(cases.diamond_plug(float(r)), float(12 + 2 * r * r - 4 * (r - 1) ** 2), places=12)
        self.assertEqual(12 + 2 * F(3, 2) ** 2 - 4 * F(1, 2) ** 2, F(31, 2))
        # Healing mutation: a solver that closes the four holes reports 16, which must not pass.
        self.assertGreater(abs(16 - cases.diamond_plug(1.5)), 1e-9 * 16)

    def test_hair_cases_are_exact_in_binary(self):
        # 2^-30 and the shifted positions are exact doubles, so the expected values are exact too.
        from fractions import Fraction as F
        h = F(1, 2 ** 30)
        self.assertEqual(F(cases.HAIR), h)
        self.assertEqual(F(2 - cases.HAIR), 2 - h)
        self.assertEqual(F(2 + cases.HAIR), 2 + h)
        by_id = {c[0]: c for c in cases.CASES}
        self.assertEqual(F(by_id["sliver_cut_2e-30"][3]), 8 - 4 * h)
        # Merging the near-coincident faces would give 8 (cut lost) or one shell (gap bridged): both must fail.
        self.assertGreater(abs(8 - by_id["sliver_cut_2e-30"][3]), cases.tol("sliver_cut_2e-30") * 8)
        # ... which the default tolerance would not catch: that is why the case carries its own.
        self.assertLess(abs(8 - by_id["sliver_cut_2e-30"][3]), 1e-9 * 8)
        self.assertEqual(by_id["gap_union_2e-30"][4], 2)

    def test_rust_table_matches_cases_py(self):
        here = Path(__file__).resolve().parent
        self.assertEqual((here.parent.parent / "crates/forma-lang/tests/cases/tangency.tsv").read_text(), cases.table())

    def test_case_files_match_cases_py(self):
        here = Path(__file__).resolve().parent
        for cid, title, script, *_ in cases.CASES:
            self.assertEqual((here / "cases" / f"{cid}.forma").read_text(), f"# {title}\n{script}\n")


class Verdicts(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="tangency-")

    def fake(self, body):
        p = Path(self.dir, "forma")
        p.write_text("#!/usr/bin/env python3\nimport json, os, sys\n" + textwrap.dedent(body))
        p.chmod(p.stat().st_mode | stat.S_IEXEC)
        return str(p)

    def verdicts(self, engine):
        out = Path(self.dir, "r.json")
        code = run_cases.main([engine, "--json", str(out), "--kernels", "exact"])
        return code, {r["id"]: r["exact"]["verdict"] for r in json.loads(out.read_text())["cases"]}

    def test_classification(self):
        engine = self.fake("""
            if sys.argv[1] == "version":
                print(json.dumps({"commit": "fake", "kernel": "exact"})); sys.exit(0)
            src = sys.stdin.read()
            if "box(2,2,2), at=(2,0,0)" in src:
                print(json.dumps({"ok": False, "error": "non-manifold result"})); sys.exit(0)
            if "segs=48" in src:
                print("not json"); sys.exit(0)
            # everything else: a plausible solid with volume 1
            print(json.dumps({"ok": True, "parts": {"p": {"volume": 1.0, "components": 1, "genus": 0, "watertight": True}}}))
        """)
        code, v = self.verdicts(engine)
        self.assertEqual(code, 1)
        self.assertEqual(v["line_contact"], "REFUSED_VALID")
        self.assertEqual(v["core_in_bore_48_vs_64"], "ENGINE_ERROR")
        self.assertEqual(v["core_in_bore"], "SILENT_WRONG")
        self.assertEqual(v["core_rotated_1e-7_deg"], "g=0, 1 shell")  # intent case: reported, not scored

    def test_right_volume_wrong_shell_count_is_caught(self):
        engine = self.fake("""
            if sys.argv[1] == "version":
                print(json.dumps({"commit": "fake", "kernel": "exact"})); sys.exit(0)
            sys.stdin.read()
            print(json.dumps({"ok": True, "parts": {"p": {"volume": 9.0, "components": 1, "genus": 0, "watertight": True}}}))
        """)
        _, v = self.verdicts(engine)
        self.assertEqual(v["point_contact"], "SILENT_WRONG")  # 9.0 is right, but two cubes fused into one shell

    @unittest.skipUnless(os.environ.get("SOLIDA_BIN"), "set SOLIDA_BIN")
    def test_real_engine(self):
        out = Path(self.dir, "real.json")
        self.assertEqual(run_cases.main([os.environ["SOLIDA_BIN"], "--json", str(out)]), 0)
        rows = {r["id"]: r for r in json.loads(out.read_text())["cases"]}
        self.assertTrue(all(r["exact"]["verdict"] == "PASS" for r in rows.values() if r["kind"] == "exact"))
        self.assertEqual(rows["core_in_bore_48_vs_64"]["legacy"]["verdict"], "SILENT_WRONG")
        self.assertEqual(rows["line_contact"]["legacy"]["verdict"], "REFUSED_VALID")
        self.assertEqual(rows["core_rotated_1e-7_deg"]["exact"]["verdict"], "g=64, 1 shell")


if __name__ == "__main__":
    unittest.main()
