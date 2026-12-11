#!/usr/bin/env python3
"""Run the tangency cases on a forma/solida binary, on both kernels, and judge each result
against the expected values in cases.py (computed without the engine).

usage: python3 -B run_cases.py <forma-binary> [--json out.json] [--kernels exact,legacy]

Verdicts per case and kernel:
  PASS            valid solid, volume within the case's relative tolerance (1e-9 unless cases.py
                  sets a tighter one), expected shell count (and genus
                  where the case pins it)
  SILENT_WRONG    reported as a valid solid, but volume, shells or genus are wrong
  REFUSED_VALID   the input is valid, the engine refused it
  ENGINE_ERROR    no usable answer (crash, timeout, oversized or malformed output)
Cases of kind "intent" have no verdict: the exact answer is right for the input but probably
not what a modeller meant, so the table shows what each kernel made (genus, shells; see
docs/solida-known-issues.md). Exit 0 when the exact kernel passes every "exact" case, 1
otherwise. The legacy kernel only exists in
solida builds; on a plain forma binary run with --kernels exact (its only kernel).
"""
import argparse, json, math, os, signal, subprocess, sys, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from cases import CASES, tol  # noqa: E402

TIMEOUT, MAX_OUT = 120, 2_000_000


def run(binary, kernel, script):
    env = {k: v for k, v in os.environ.items() if k != "SOLIDA_BOOLEAN"}
    if kernel == "legacy":
        env["SOLIDA_BOOLEAN"] = "legacy"
    p = subprocess.Popen([binary, "eval", "--json", "--no-strict", "-"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, env=env, start_new_session=True)
    try:
        out, _ = p.communicate(script.encode(), timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        return None, "timeout"
    finally:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
    if len(out) > MAX_OUT:
        return None, "output too large"
    try:
        return json.loads(out.decode("utf-8"), parse_constant=lambda c: (_ for _ in ()).throw(ValueError(c))), None
    except (ValueError, UnicodeDecodeError) as e:
        return None, f"malformed output ({e})"


def judge(j, err, exp_vol, exp_shells, exp_genus, rel_tol=1e-9):
    if j is None:
        return "ENGINE_ERROR", {"error": err}
    part = (j.get("parts") or {}).get("p") if isinstance(j, dict) else None
    if j.get("ok") is not True:
        return "REFUSED_VALID", {"message": str(j.get("error") or j.get("text") or "")[:160]}
    try:
        vol, shells, genus, wt = float(part["volume"]), int(part["components"]), int(part["genus"]), part["watertight"] is True
    except (KeyError, TypeError, ValueError):
        return "ENGINE_ERROR", {"error": "missing part fields"}
    got = {"volume": vol, "shells": shells, "genus": genus, "watertight": wt}
    ok = (wt and math.isfinite(vol) and abs(vol - exp_vol) <= rel_tol * exp_vol and shells == exp_shells
          and (exp_genus is None or genus == exp_genus))
    return ("PASS" if ok else "SILENT_WRONG"), dict(got, rel_volume_error=abs(vol - exp_vol) / exp_vol)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("binary")
    ap.add_argument("--json", type=Path)
    ap.add_argument("--kernels", default="exact,legacy")
    a = ap.parse_args(argv)
    kernels = [k for k in a.kernels.split(",") if k]
    ver = subprocess.run([a.binary, "version", "--json"], capture_output=True, text=True, timeout=30,
                         env={k: v for k, v in os.environ.items() if k != "SOLIDA_BOOLEAN"})
    try:
        build = json.loads(ver.stdout)
    except ValueError:
        build = {"commit": "unknown (no `version --json`)", "kernel": "unknown"}
    rows = []
    t0 = time.time()
    for cid, title, script, vol, shells, genus, kind in CASES:
        row = {"id": cid, "title": title, "kind": kind, "script": script,
               "expected": {"volume": vol, "shells": shells, "genus": genus, "rel_tol": tol(cid)}}
        for k in kernels:
            j, err = run(a.binary, k, script)
            verdict, detail = judge(j, err, vol, shells, genus, tol(cid))
            if kind == "intent" and verdict in ("PASS", "SILENT_WRONG"):
                # No right answer to score: report what the engine made.
                verdict = f"g={detail['genus']}, {detail['shells']} shell" + ("s" if detail["shells"] != 1 else "")
            row[k] = {"verdict": verdict, "detail": detail}
        rows.append(row)
    width = max(len(r["id"]) for r in rows)
    print(f"engine: commit {build.get('commit')}, default kernel {build.get('kernel')}")
    print(f"{'case':{width}}  " + "  ".join(f"{k:14}" for k in kernels) + "  expected volume")
    for r in rows:
        cells = []
        for k in kernels:
            v, d = r[k]["verdict"], r[k]["detail"]
            note = f" {d['rel_volume_error']:.0e}" if v == "SILENT_WRONG" and "rel_volume_error" in d else ""
            cells.append(f"{v + note:14}")
        print(f"{r['id']:{width}}  " + "  ".join(cells) + f"  {r['expected']['volume']:.12g}" + ("   (intent case)" if r["kind"] == "intent" else ""))
    report = {"engine": build, "kernels": kernels, "seconds": round(time.time() - t0, 2), "cases": rows}
    if a.json:
        a.json.write_text(json.dumps(report, indent=2) + "\n")
    return 0 if "exact" in kernels and all(r["exact"]["verdict"] == "PASS" for r in rows if r["kind"] == "exact") else 1


if __name__ == "__main__":
    raise SystemExit(main())
