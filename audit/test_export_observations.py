"""Fault injection for audit/export_observations.py: a fake engine misbehaves in one way per test;
the exporter must exit non-zero, name the problem, and leave no observation file.

Run: python3 -m unittest audit/test_export_observations.py -v   (from the repo root)
Optional: SOLIDA_BIN=target/release/forma also runs the real engine end to end.
"""
import json, os, subprocess, sys, tempfile, textwrap, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
EXPORTER = os.path.join(HERE, "export_observations.py")

FAKE = textwrap.dedent(r'''
    #!/usr/bin/env python3
    import json, os, sys, time
    mode = os.environ["FAKE_MODE"]
    if sys.argv[1] == "version":
        kernel = "legacy" if mode == "wrong_kernel" else "exact"
        print(json.dumps({"version": "0", "commit": "f" * 40, "kernel": kernel, "kernel_impl": "fake"}))
        sys.exit(0)
    sys.stdin.read()
    good = {"ok": True, "parts": {"a": {"volume": 1.0}}, "text": "OK"}
    if mode == "good":
        print(json.dumps(good)); sys.exit(0)
    if mode == "ok_but_nonzero_exit":
        print(json.dumps(good)); sys.exit(1)
    if mode == "ok_is_string":
        print(json.dumps({"ok": "false", "parts": {}})); sys.exit(0)
    if mode == "ok_missing":
        print(json.dumps({"parts": {"a": {"volume": 1.0}}})); sys.exit(0)
    if mode == "not_object":
        print(json.dumps([1, 2, 3])); sys.exit(0)
    if mode == "nan_volume":
        print('{"ok": true, "parts": {"a": {"volume": NaN}}}'); sys.exit(0)
    if mode == "inf_volume":
        print('{"ok": true, "parts": {"a": {"volume": Infinity}}}'); sys.exit(0)
    if mode == "negative_volume":
        print(json.dumps({"ok": True, "parts": {"a": {"volume": -1.0}}})); sys.exit(0)
    if mode == "volume_is_string":
        print(json.dumps({"ok": True, "parts": {"a": {"volume": "1.0"}}})); sys.exit(0)
    if mode == "truncated":
        sys.stdout.write('{"ok": true, "parts": {"a": {"vol'); sys.exit(0)
    if mode == "oversized":
        sys.stdout.write(json.dumps({"ok": True, "parts": {"a": {"volume": 1.0}}, "text": "x" * 1_200_000})); sys.exit(0)
    if mode == "crash":
        sys.exit(139)
    if mode == "reject_bad_exit":
        print(json.dumps({"ok": False, "error": "boom"})); sys.exit(1)
    if mode == "timeout":
        time.sleep(5); print(json.dumps(good)); sys.exit(0)
    raise SystemExit("unknown mode")
''').lstrip()


class ExporterFaults(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._tmp = tempfile.TemporaryDirectory(prefix="solida-export-test-")
        cls.dir = cls._tmp.name
        cls.fake = os.path.join(cls.dir, "fake-forma")
        with open(cls.fake, "w") as f:
            f.write(FAKE)
        os.chmod(cls.fake, 0o755)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()

    def load(self, path):
        with open(path) as f:
            return json.load(f)

    def run_exporter(self, mode, binary=None, extra_env=None, args=("kernel",)):
        out = os.path.join(self.dir, f"obs-{mode}.json")
        env = dict(os.environ, FAKE_MODE=mode, **(extra_env or {}))
        r = subprocess.run([sys.executable, "-I", EXPORTER, binary or self.fake, *args[:1], out, *args[1:]],
                           capture_output=True, text=True, env=env, timeout=600)
        return r, out

    def assert_aborts(self, mode, needle, **kw):
        r, out = self.run_exporter(mode, **kw)
        self.assertEqual(r.returncode, 2, f"{mode}: exit {r.returncode}\n{r.stderr}")
        self.assertIn("ABORT", r.stderr)
        self.assertIn(needle, r.stderr, f"{mode}: {r.stderr}")
        self.assertFalse(os.path.exists(out), f"{mode}: an observation file was written")
        self.assertFalse(os.path.exists(out + ".partial"))

    def test_good_fake_writes_file_and_provenance(self):
        r, out = self.run_exporter("good")
        self.assertEqual(r.returncode, 0, r.stderr)
        rows = self.load(out)
        self.assertEqual(len(rows), 63)
        prov = self.load(out + ".provenance.json")
        self.assertEqual(prov["kernel"], "exact")
        self.assertEqual(len(prov["binary_sha256"]), 64)

    def test_ok_but_nonzero_exit(self):
        self.assert_aborts("ok_but_nonzero_exit", "says ok but exited 1")

    def test_ok_is_string(self):
        self.assert_aborts("ok_is_string", "not a boolean")

    def test_ok_missing(self):
        self.assert_aborts("ok_missing", "not a boolean")

    def test_not_object(self):
        self.assert_aborts("not_object", "not an object")

    def test_nan_volume(self):
        self.assert_aborts("nan_volume", "non-finite number NaN")

    def test_inf_volume(self):
        self.assert_aborts("inf_volume", "non-finite number Infinity")

    def test_negative_volume(self):
        self.assert_aborts("negative_volume", "not a finite non-negative number")

    def test_volume_is_string(self):
        self.assert_aborts("volume_is_string", "not a finite non-negative number")

    def test_truncated_json(self):
        self.assert_aborts("truncated", "not one JSON value")

    def test_oversized_stdout(self):
        self.assert_aborts("oversized", "larger than")

    def test_crash(self):
        self.assert_aborts("crash", "not one JSON value")

    def test_rejection_with_bad_exit(self):
        self.assert_aborts("reject_bad_exit", "unexpected exit 1")

    def test_wrong_kernel(self):
        self.assert_aborts("wrong_kernel", "wanted exact")

    def test_env_cannot_switch_kernel(self):
        # SOLIDA_BOOLEAN=legacy in the caller's environment is removed before the engine runs.
        r, out = self.run_exporter("good", extra_env={"SOLIDA_BOOLEAN": "legacy"})
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_timeout(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("exporter", EXPORTER)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        mod.TIMEOUT = 1
        out = os.path.join(self.dir, "obs-timeout.json")
        os.environ["FAKE_MODE"] = "timeout"
        try:
            with self.assertRaises(mod.Abort) as cm:
                mod.main(["x", self.fake, "kernel", out])
        finally:
            os.environ.pop("FAKE_MODE", None)
        self.assertIn("no result within 1 s", str(cm.exception))
        self.assertFalse(os.path.exists(out))

    @unittest.skipUnless(os.environ.get("SOLIDA_BIN"), "set SOLIDA_BIN to run the real engine")
    def test_real_engine_kernel_matrix(self):
        r, out = self.run_exporter("good", binary=os.environ["SOLIDA_BIN"])
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(self.load(out)), 63)


if __name__ == "__main__":
    unittest.main()
