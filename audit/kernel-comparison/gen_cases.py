"""Inputs for the kernel comparison, all as triangle soups: the 2,600 box sequences of
audit/box_fuzz.py (same RNG, same exact volume by cell decomposition), Astra's 63-case cube
matrix, and the 3-tier lattice mast (40 beams, union only)."""
import json, math, random, sys

def box_soup(lo, hi, R=None, T=(0, 0, 0)):
    xs = [(x, y, z) for z in (lo[2], hi[2]) for y in (lo[1], hi[1]) for x in (lo[0], hi[0])]
    if R:
        xs = [tuple(sum(R[i][j] * p[j] for j in range(3)) for i in range(3)) for p in xs]
    xs = [(p[0] + T[0], p[1] + T[1], p[2] + T[2]) for p in xs]
    # vertex index = x + 2y + 4z ; faces CCW seen from outside
    quads = [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4), (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)]
    t = []
    for a, b, c, d in quads:
        t += [a, b, c, a, c, d]
    return {"p": [v for p in xs for v in p], "t": t}

def fuzz(n, seed, grid):
    out = []
    for i in range(n):
        rng = random.Random(seed * 100003 + i)
        k = rng.randint(2, 6)
        boxes = []
        for _ in range(k):
            lo = [rng.randint(0, 6) * grid for _ in range(3)]
            hi = [l + rng.randint(1, 4) * grid for l in lo]
            boxes.append((lo, hi))
        ops = [rng.choice(["add", "add", "cut", "intersect"]) for _ in range(k - 1)]
        xs = [sorted({b[0][a] for b in boxes} | {b[1][a] for b in boxes}) for a in range(3)]
        vol = 0.0
        for ix in range(len(xs[0]) - 1):
            for iy in range(len(xs[1]) - 1):
                for iz in range(len(xs[2]) - 1):
                    c = [(xs[0][ix] + xs[0][ix + 1]) / 2, (xs[1][iy] + xs[1][iy + 1]) / 2, (xs[2][iz] + xs[2][iz + 1]) / 2]
                    inside = lambda b: all(b[0][a] < c[a] < b[1][a] for a in range(3))
                    s = inside(boxes[0])
                    for op, b in zip(ops, boxes[1:]):
                        s = (s or inside(b)) if op == "add" else (s and not inside(b)) if op == "cut" else (s and inside(b))
                    if s:
                        vol += (xs[0][ix + 1] - xs[0][ix]) * (xs[1][iy + 1] - xs[1][iy]) * (xs[2][iz + 1] - xs[2][iz])
        out.append({"id": f"fuzz-s{seed}-{i}", "solids": [box_soup(*b) for b in boxes], "ops": ops, "exact": vol})
    return out

def matrix():
    out = []
    for s in [0.001, 1, 1000]:
        for d in [0, 0.5, 1, 1.999999, 2, 2.000001, 3]:
            for op in ["add", "cut", "intersect"]:
                ov = max(0, 2 - d) * 4 * s ** 3
                exp = 16 * s ** 3 - ov if op == "add" else 8 * s ** 3 - ov if op == "cut" else ov
                a = box_soup((-s, -s, -s), (s, s, s))
                b = box_soup((d * s - s, -s, -s), (d * s + s, s, s))
                feat = min(v for v in (8 * s ** 3, ov, 8 * s ** 3 - ov) if v > 0)
                out.append({"id": f"matrix-s{s}-d{d}-{op}", "solids": [a, b], "ops": [op], "exact": exp,
                            "tol": max(1e-13 * s ** 3, 1e-6 * feat)})
    return out

def rz(deg):
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    return [[c, -s, 0], [s, c, 0], [0, 0, 1]]

def ry(deg):
    c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
    return [[c, 0, s], [0, 1, 0], [-s, 0, c]]

def mul(A, B):
    return [[sum(A[i][k] * B[k][j] for k in range(3)) for j in range(3)] for i in range(3)]

def mast(tiers):
    t, a, h = 0.6, 5.0, 8.0
    sol = []
    for sx, sy in [(1, 1), (1, -1), (-1, -1), (-1, 1)]:
        sol.append(box_soup((sx * a - t / 2, sy * a - t / 2, 0), (sx * a + t / 2, sy * a + t / 2, tiers * h)))
    dl = math.hypot(2 * a, h)
    ang = math.degrees(math.atan2(h, 2 * a))
    for k in range(tiers):
        zc = k * h + h / 2
        for face in range(4):
            Z = rz(90 * face)
            for s in (1, -1):
                R = mul(Z, ry(s * ang))
                T = [sum(Z[i][j] * (0, a, zc)[j] for j in range(3)) for i in range(3)]
                sol.append(box_soup((-dl / 2, -t / 2, -t / 2), (dl / 2, t / 2, t / 2), R, T))
            sol.append(box_soup((-a, a - t / 2, (k + 1) * h - t / 2), (a, a + t / 2, (k + 1) * h + t / 2), Z))
    return {"id": f"mast-{tiers}", "solids": sol, "ops": ["add"] * (len(sol) - 1), "exact": None}

cases = []
for n, seed, grid in [(300, 1, 0.5), (300, 2, 0.5), (200, 3, 0.37)] + [(300, s, 0.5) for s in range(11, 17)]:
    cases += fuzz(n, seed, grid)
cases += matrix()
cases += [mast(3), mast(6)]
json.dump(cases, open(sys.argv[1], "w"))
print(len(cases), "cases")
