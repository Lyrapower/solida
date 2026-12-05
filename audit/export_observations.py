"""Export Astra's 63-case analytic box matrix (audit/boolean-oracle.mjs design) from a native
solida/forma CLI, in the truth-table fixture format: rows {s, d, op, expected, vol, ok, pass, text}.

usage: python3 export_observations.py <forma-binary> <strict|kernel> <out.json> [legacy]

  strict  eval --strict, exactly as boolean-oracle.mjs: an exactly empty result is refused (ok=false).
  kernel  eval --no-strict: the kernel's set-algebra result. An empty result is reported as a
          success with volume 0; an invalid solid is still ok=false.
  legacy  run SOLIDA_BOOLEAN=legacy (the old tolerance kernel) for comparison. Without it the
          variable is removed from the environment, so the exact kernel is what gets measured.

Trust boundary: the engine's output is checked, never patched. Before anything is measured,
`forma version --json` must name the requested kernel. Every run must exit 0 (or 3: strict
refusal), print exactly one JSON object no larger than MAX_STDOUT, finish within TIMEOUT, carry a
boolean `ok`, and for ok=true finite non-negative part volumes. Anything else aborts the export
with the case, the stage and the exit status on stderr, exit code 2, and no output file: a
volume is never made up. A rejected run (ok=false, well formed) is recorded with vol 0, as in the
archived fixture. A provenance file <out>.provenance.json records binary sha256, build identity,
mode and environment.
"""
import hashlib, json, math, os, subprocess, sys

TIMEOUT = 120
MAX_STDOUT = 1_000_000


class Abort(Exception):
    pass


def strict_json(text, where):
    def bad_constant(name):
        raise Abort(f"{where}: non-finite number {name} in JSON")
    try:
        return json.loads(text, parse_constant=bad_constant)
    except Abort:
        raise
    except ValueError as e:
        raise Abort(f"{where}: stdout is not one JSON value ({e})")


def run(cmd, env, stdin, where):
    try:
        r = subprocess.run(cmd, input=stdin, capture_output=True, text=True, env=env, timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        raise Abort(f"{where}: no result within {TIMEOUT} s")
    if len(r.stdout) > MAX_STDOUT:
        raise Abort(f"{where}: stdout larger than {MAX_STDOUT} bytes (exit {r.returncode})")
    return r


def main(argv):
    if len(argv) < 4 or argv[2] not in ("strict", "kernel"):
        print(__doc__, file=sys.stderr)
        return 64
    B, mode, out = argv[1], argv[2], argv[3]
    legacy = len(argv) > 4 and argv[4] == "legacy"
    want = "legacy" if legacy else "exact"
    env = dict(os.environ)
    for k in ("SOLIDA_BOOLEAN", "SOLIDA_CHAIN_CACHE"):
        env.pop(k, None)
    if legacy:
        env["SOLIDA_BOOLEAN"] = "legacy"
    for p in (out, out + ".provenance.json"):
        if os.path.exists(p):
            os.remove(p)

    r = run([B, "version", "--json"], env, None, "version")
    if r.returncode != 0:
        raise Abort(f"version: exit {r.returncode}")
    build = strict_json(r.stdout, "version")
    if not isinstance(build, dict) or build.get("kernel") != want:
        raise Abort(f"version: binary reports kernel {build.get('kernel') if isinstance(build, dict) else build!r}, wanted {want}")

    flag = "--strict" if mode == "strict" else "--no-strict"
    rows = []
    for s in [0.001, 1, 1000]:
        for d in [0, 0.5, 1, 1.999999, 2, 2.000001, 3]:
            for op in ["add", "cut", "intersect"]:
                where = f"case s={s} d={d} {op}"
                overlap = max(0, 2 - d) * 4 * s**3
                expected = 16 * s**3 - overlap if op == "add" else 8 * s**3 - overlap if op == "cut" else overlap
                code = f"a = box({2*s},{2*s},{2*s}) | {op}(box({2*s},{2*s},{2*s}) | move({d*s},0,0))"
                r = run([B, "eval", "--json", flag, "-"], env, code, where)
                j = strict_json(r.stdout, where)
                if not isinstance(j, dict):
                    raise Abort(f"{where}: JSON is not an object (exit {r.returncode})")
                ok = j.get("ok")
                if type(ok) is not bool:
                    raise Abort(f"{where}: 'ok' is {ok!r}, not a boolean (exit {r.returncode})")
                if ok:
                    if r.returncode != 0:
                        raise Abort(f"{where}: says ok but exited {r.returncode}")
                    parts = j.get("parts")
                    if not isinstance(parts, dict) or not parts:
                        raise Abort(f"{where}: ok without parts")
                    vols = []
                    for name, p in parts.items():
                        v = p.get("volume") if isinstance(p, dict) else None
                        if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v) or v < 0:
                            raise Abort(f"{where}: part {name!r} volume {v!r} is not a finite non-negative number")
                        vols.append(v)
                    vol = sum(vols)
                else:
                    if r.returncode not in (0, 3):
                        raise Abort(f"{where}: rejected with unexpected exit {r.returncode}")
                    if mode == "strict" and r.returncode != 3:
                        raise Abort(f"{where}: strict rejection must exit 3, got {r.returncode}")
                    if not isinstance(j.get("error", j.get("text")), str):
                        raise Abort(f"{where}: rejection without a message")
                    vol = 0
                rows.append(dict(s=s, d=d, op=op, expected=expected, vol=vol, ok=ok,
                                 **{"pass": ok and abs(vol - expected) <= max(1e-15, 1e-6 * s**3)},
                                 text=j.get("text") or j.get("error") or ""))
    tmp = out + ".partial"
    with open(tmp, "w") as f:
        json.dump(rows, f, indent=2)
    os.replace(tmp, out)
    with open(B, "rb") as f:
        sha = hashlib.sha256(f.read()).hexdigest()
    with open(out, "rb") as f:
        obs_sha = hashlib.sha256(f.read()).hexdigest()
    prov = dict(binary=os.path.basename(B), binary_sha256=sha, build=build, mode=mode, kernel=want,
                observations_sha256=obs_sha, cases=len(rows))
    with open(out + ".provenance.json", "w") as f:
        json.dump(prov, f, indent=2)
    print(json.dumps({"mode": mode, "kernel": want, "commit": build.get("commit"), "cases": len(rows),
                      "ok": sum(r["ok"] for r in rows)}))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except Abort as e:
        print(f"export_observations: ABORT: {e}", file=sys.stderr)
        sys.exit(2)
