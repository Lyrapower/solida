"""Adversarial fuzz of forma's boolean kernel with axis-aligned boxes.
Exact volume comes from coordinate compression, so every coplanar/touching case has a known answer."""
import json, random, subprocess, sys, itertools, os, tempfile
from concurrent.futures import ThreadPoolExecutor
B = sys.argv[1]; N = int(sys.argv[2]); SEED = int(sys.argv[3]); OUT = sys.argv[4]
GRID = float(sys.argv[5]) if len(sys.argv) > 5 else 0.5

def rbox(rng):
    lo = [rng.randint(0, 6) * GRID for _ in range(3)]
    hi = [l + rng.randint(1, 4) * GRID for l in lo]
    return lo, hi

def case(i):
    rng = random.Random(SEED * 100003 + i)
    n = rng.randint(2, 6)
    boxes = [rbox(rng) for _ in range(n)]
    ops = [rng.choice(["add", "add", "cut", "intersect"]) for _ in range(n - 1)]
    # exact volume
    xs = [sorted({b[0][k] for b in boxes} | {b[1][k] for b in boxes}) for k in range(3)]
    vol = 0.0
    for ix in range(len(xs[0]) - 1):
        for iy in range(len(xs[1]) - 1):
            for iz in range(len(xs[2]) - 1):
                c = [(xs[0][ix] + xs[0][ix+1]) / 2, (xs[1][iy] + xs[1][iy+1]) / 2, (xs[2][iz] + xs[2][iz+1]) / 2]
                inside = lambda b: all(b[0][k] < c[k] < b[1][k] for k in range(3))
                s = inside(boxes[0])
                for op, b in zip(ops, boxes[1:]):
                    s = (s or inside(b)) if op == "add" else (s and not inside(b)) if op == "cut" else (s and inside(b))
                if s:
                    vol += (xs[0][ix+1]-xs[0][ix]) * (xs[1][iy+1]-xs[1][iy]) * (xs[2][iz+1]-xs[2][iz])
    def prim(b):
        size = [b[1][k] - b[0][k] for k in range(3)]; ctr = [(b[1][k] + b[0][k]) / 2 for k in range(3)]
        return f"box({size[0]:g},{size[1]:g},{size[2]:g})", f"({ctr[0]:g},{ctr[1]:g},{ctr[2]:g})"
    p0, c0 = prim(boxes[0])
    src = f"p = {p0} | move{c0}"
    for op, b in zip(ops, boxes[1:]):
        p, c = prim(b)
        src += f"\n  | {op}({p}, at={c})" if op != "intersect" else f"\n  | intersect({p} | move{c})"
    with tempfile.TemporaryDirectory() as d:
        stl = os.path.join(d, "o.stl")
        r = subprocess.run([B, "eval", "--json", "--strict", "--out", stl, "-"], input=src, capture_output=True, text=True, timeout=60)
        rec = {"i": i, "src": src, "exact_vol": vol, "rc": r.returncode, "stderr": r.stderr[-400:]}
        try:
            j = json.loads(r.stdout)
            part = j["parts"].get("p")
            rec.update(ok=j.get("ok"), part=part and {k: part[k] for k in ("volume","watertight","components","non_manifold_edges","boundary_edges","bbox_min","bbox_max","genus")},
                       warnings=j.get("warnings"))
        except Exception as e:
            rec["parse_error"] = repr(e)[:200]; rec["stdout"] = r.stdout[-300:]
        if os.path.exists(stl):
            import trimesh
            m = trimesh.load(stl, force="mesh")
            rec["tm"] = {"watertight": bool(m.is_watertight), "volume": float(m.volume) if len(m.faces) else 0.0, "faces": int(len(m.faces))}
    return rec

with ThreadPoolExecutor(8) as ex:
    recs = list(ex.map(case, range(N)))
json.dump(recs, open(OUT, "w"))
def bad(r):
    ev = r["exact_vol"]
    if ev == 0:
        return r.get("part") is not None and (r["part"] or {}).get("volume", 0) > 1e-6 and "empty-but-volume"
    if r.get("parse_error") or not r.get("part"):
        return "no-result"
    v = r["part"]["volume"]
    if abs(v - ev) > 1e-6 * max(1, ev): return "vol"
    if not r["part"]["watertight"]: return "not-watertight(self)"
    if r.get("tm") and not r["tm"]["watertight"]: return "not-watertight(trimesh)"
    if r.get("tm") and abs(r["tm"]["volume"] - ev) > 1e-4 * max(1, ev): return "vol(trimesh)"
    return None
from collections import Counter
cnt = Counter(bad(r) for r in recs)
print("cases", N, dict(cnt))
