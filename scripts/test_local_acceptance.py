"""Fault injection for scripts/solida_local_acceptance.sh.

The script is run against a small synthetic repository (bundle + MANIFEST.json) whose `cargo`,
`rustc`, engine and MCP server are stand-ins on PATH, so each stage can be made to fail on
purpose. For every fault the script must exit non-zero, name the failing stage, and never print
"ACCEPTANCE PASSED" or a binary path. The audit scripts it runs (mcp_smoke.py,
export_observations.py, box_gate.py) are the real ones, copied from this repository.

Run: python3 -m unittest scripts/test_local_acceptance.py -v   (from the repo root)
"""
import hashlib, json, os, shutil, subprocess, tempfile, textwrap, unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SCRIPT = os.path.join(ROOT, "scripts", "solida_local_acceptance.sh")

FAKE_CARGO = textwrap.dedent(r'''
    #!/bin/bash
    set -u
    case "$1" in
      -V) echo "cargo 0.0.0-fake"; exit 0 ;;
      build)
        [ "${FAULT:-}" = build ] && { echo "error: injected build failure" >&2; exit 101; }
        printf 'CARGO_HOME=%s\nTMPDIR=%s\nCARGO_TARGET_DIR=%s\n' "${CARGO_HOME:-}" "${TMPDIR:-}" "${CARGO_TARGET_DIR:-}" > ../env-seen
        mkdir -p target/release
        C=$(git rev-parse HEAD)
        sed "s/@COMMIT@/$C/" "$FAKES/fake_forma.py" > target/release/forma
        sed "s/@COMMIT@/$C/" "$FAKES/fake_mcp.py" > target/release/forma-mcp
        chmod +x target/release/forma target/release/forma-mcp
        echo "    Finished release [fake]"; exit 0 ;;
      test)
        [ "${FAULT:-}" = test ] && { echo "test result: FAILED. 0 passed; 1 failed;"; exit 101; }
        echo "test result: ok. 3 passed; 0 failed; 0 ignored"; exit 0 ;;
    esac
    exit 2
''').lstrip()

FAKE_FORMA = textwrap.dedent(r'''
    #!/usr/bin/env python3
    import json, os, re, sys
    fault = os.environ.get("FAULT", "")
    if sys.argv[1] == "version":
        legacy = fault == "kernel" or os.environ.get("SOLIDA_BOOLEAN") == "legacy"
        print(json.dumps({"version": "0", "commit": "@COMMIT@", "kernel": "legacy" if legacy else "exact", "kernel_impl": "fake"})); sys.exit(0)
    code = sys.stdin.read()
    w, op, m = re.match(r"a = box\(([^,]+),.*\| (\w+)\(box\([^)]*\) \| move\(([^,]+),", code).groups()
    s = float(w) / 2; d = float(m) / s if s else 0
    ov = max(0.0, 2 - d) * 4 * s ** 3
    v = {"add": 16 * s ** 3 - ov, "cut": 8 * s ** 3 - ov, "intersect": ov}[op]
    if fault == "gate" and op == "add":
        v *= 1.01
    print(json.dumps({"ok": True, "parts": {"a": {"volume": v}}, "text": "OK"}))
''').lstrip()

FAKE_ADVERSARIAL = textwrap.dedent(r'''
    #!/usr/bin/env python3
    # Stand-in for audit/mcp_adversarial.py (the real suite needs a real server).
    import os, sys
    if os.environ.get("FAULT") == "adversarial":
        print("FAIL cancel: no response for the cancelled request"); print("55/56 checks passed"); sys.exit(1)
    print("56/56 checks passed")
''').lstrip()

FAKE_MCP = textwrap.dedent(r'''
    #!/usr/bin/env python3
    import json, os, sys
    fault = os.environ.get("FAULT", "")
    for line in sys.stdin:
        req = json.loads(line)
        if "id" not in req:
            continue
        i, m = req["id"], req["method"]
        if m == "initialize":
            kernel = "legacy" if fault == "smoke" or os.environ.get("SOLIDA_BOOLEAN") == "legacy" else "exact"
            r = {"serverInfo": {"name": "forma-mcp", "version": "0", "solida": {"commit": "@COMMIT@", "kernel": kernel}}}
        elif m == "tools/list":
            r = {"tools": [{"name": n} for n in ("eval", "inspect", "tx", "export")]}
        else:
            code = req["params"]["arguments"]["code"]
            if code.startswith("p ="):
                open("p.glb", "wb").write(b"glTF")
                r = {"content": [{"type": "text", "text": "OK - p: WT=ok vol=12.500"}]}
            elif code.startswith("q ="):
                r = {"isError": True, "content": [{"type": "text", "text": "ERR: empty result"}]}
            else:
                r = {"content": [{"type": "text", "text": "OK WARN: part 'e' is empty"}]}
        print(json.dumps({"jsonrpc": "2.0", "id": i, "result": r}), flush=True)
''').lstrip()


class LocalAcceptanceFaults(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="solida-accept-test-")
        t = self._tmp.name
        # Synthetic source repository with the real audit scripts.
        src = os.path.join(t, "src")
        os.makedirs(os.path.join(src, "audit", "truth-table-v3"))
        for rel in ["audit/mcp_smoke.py", "audit/export_observations.py", "audit/truth-table-v3/box_gate.py"]:
            shutil.copy(os.path.join(ROOT, rel), os.path.join(src, rel))
        with open(os.path.join(src, "audit", "mcp_adversarial.py"), "w") as f:
            f.write(FAKE_ADVERSARIAL)
        git = lambda *a: subprocess.run(["git", "-C", src, *a], check=True, capture_output=True, text=True).stdout.strip()
        git("init", "-q", "-b", "astra-candidate")
        git("-c", "user.name=t", "-c", "user.email=t@t", "add", ".")
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "synthetic")
        self.commit = git("rev-parse", "HEAD")
        # Package dir: script, bundle, manifest.
        self.pkg = os.path.join(t, "pkg")
        os.makedirs(self.pkg)
        shutil.copy(SCRIPT, self.pkg)
        bundle = os.path.join(self.pkg, "solida.bundle")
        git("bundle", "create", bundle, "astra-candidate")
        with open(bundle, "rb") as f:
            sha = hashlib.sha256(f.read()).hexdigest()
        self.manifest = dict(commit=self.commit, branch="astra-candidate", bundle="solida.bundle", bundle_sha256=sha)
        self.write_manifest()
        # Stand-ins on PATH.
        self.fakes = os.path.join(t, "fakes")
        os.makedirs(self.fakes)
        for name, body in [("cargo", FAKE_CARGO), ("fake_forma.py", FAKE_FORMA), ("fake_mcp.py", FAKE_MCP),
                           ("rustc", "#!/bin/sh\necho rustc 0.0.0-fake\n")]:
            p = os.path.join(self.fakes, name)
            with open(p, "w") as f:
                f.write(body)
            os.chmod(p, 0o755)
        self.target = os.path.join(t, "target")

    def tearDown(self):
        self._tmp.cleanup()

    def write_manifest(self):
        with open(os.path.join(self.pkg, "MANIFEST.json"), "w") as f:
            json.dump(self.manifest, f)

    def run_script(self, fault="", extra_env=None):
        env = dict(os.environ, PATH=self.fakes + os.pathsep + os.environ["PATH"], FAKES=self.fakes, FAULT=fault,
                   **(extra_env or {}))
        shell = os.environ.get("ACCEPT_BASH", "bash")
        return subprocess.run([shell, os.path.join(self.pkg, "solida_local_acceptance.sh"), self.target],
                              capture_output=True, text=True, env=env, timeout=600)

    def assert_fails(self, r, stage):
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("ACCEPTANCE PASSED", r.stdout)
        self.assertNotIn("MCP:", r.stdout)
        self.assertIn(f"ACCEPTANCE FAILED at stage: {stage}", r.stderr, r.stderr)

    def test_all_good_passes_and_keeps_full_logs(self):
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"ACCEPTANCE PASSED: commit {self.commit}, kernel exact", r.stdout)
        logs = [p for p in os.listdir(self.target) if p.startswith("logs-")]
        self.assertEqual(len(logs), 1)
        names = set(os.listdir(os.path.join(self.target, logs[0])))
        for n in ["00-preflight.log", "02-build.log", "04-tests.log", "05-mcp-smoke.log", "06-mcp-adversarial.log",
                  "08-gate.log", "09-SHA256SUMS"]:
            self.assertIn(n, names)

    def test_build_failure(self):
        self.assert_fails(self.run_script("build"), "build")

    def test_test_failure(self):
        self.assert_fails(self.run_script("test"), "tests")

    def test_mcp_smoke_failure(self):
        self.assert_fails(self.run_script("smoke"), "mcp-smoke")

    def test_mcp_adversarial_failure(self):
        self.assert_fails(self.run_script("adversarial"), "mcp-adversarial")

    def test_caller_target_dir_is_ignored(self):
        elsewhere = os.path.join(self._tmp.name, "elsewhere")
        r = self.run_script(extra_env={"CARGO_TARGET_DIR": elsewhere})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(os.path.join(self.target, "env-seen")) as f:
            self.assertIn("CARGO_TARGET_DIR=\n", f.read(), "cargo still saw the caller's CARGO_TARGET_DIR")
        self.assertFalse(os.path.exists(elsewhere), "the build went to the caller's CARGO_TARGET_DIR")
        self.assertTrue(os.path.exists(os.path.join(self.target, "solida", "target", "release", "forma")))

    def test_cargo_home_and_tmp_stay_inside_the_target(self):
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(os.path.join(self.target, "env-seen")) as f:
            seen = dict(line.strip().split("=", 1) for line in f if "=" in line)
        for k in ("CARGO_HOME", "TMPDIR"):
            self.assertTrue(seen[k].startswith(self.target), f"{k}={seen[k]} is outside the target")

    def test_gate_failure(self):
        self.assert_fails(self.run_script("gate"), "truth-table")

    def test_binary_on_wrong_kernel(self):
        self.assert_fails(self.run_script("kernel"), "build")

    def test_caller_cannot_switch_to_legacy(self):
        r = self.run_script(extra_env={"SOLIDA_BOOLEAN": "legacy"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_tampered_bundle_hash(self):
        self.manifest["bundle_sha256"] = "0" * 64
        self.write_manifest()
        self.assert_fails(self.run_script(), "preflight")

    def test_manifest_commit_not_bundle_head(self):
        self.manifest["commit"] = "1" * 40
        self.write_manifest()
        self.assert_fails(self.run_script(), "clone")

    def test_existing_target_is_left_alone(self):
        os.makedirs(os.path.join(self.target, "solida"))
        marker = os.path.join(self.target, "solida", "mine.txt")
        with open(marker, "w") as f:
            f.write("keep")
        r = self.run_script()
        self.assertEqual(r.returncode, 11)
        self.assertNotIn("ACCEPTANCE PASSED", r.stdout)
        self.assertEqual(os.listdir(os.path.join(self.target, "solida")), ["mine.txt"])


if __name__ == "__main__":
    unittest.main()
