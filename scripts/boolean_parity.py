"""Run analytic solids through native and Node/WASM CLIs. See docs/boolean-parity.md."""
import argparse
import collections
import hashlib
import json
import math
from pathlib import Path
import statistics
import struct
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BOX = "box(2,2,2)"
CASES = [
    ("control", BOX, 8),
    ("coplanar_union", BOX+" | add(box(2,2,2,at=(1,0,0)))", 12),
    ("coplanar_cut", BOX+" | cut(box(2,2,2,at=(1,0,0)))", 4),
    ("coplanar_intersection", BOX+" | intersect(box(2,2,2,at=(1,0,0)))", 4),
    ("shared_face", BOX+" | add(box(2,2,2,at=(2,0,0)))", 16),
    ("through_hole", BOX+" | cut(box(1,1,4))", 6),
    ("cavity", BOX+" | cut(box(1,1,1))", 7),
    ("thin_overlap", BOX+" | intersect(box(2,2,2,at=(1.999,0,0)))", .004),
    ("translated", "box(2,2,2,at=(100,0,0)) | cut(box(1,1,4,at=(100,0,0)))", 6),
]
# Bounds (min X, max X) and total surface area, including interior walls.
ORACLE = {
    "control": (-1, 1, 24),
    "coplanar_union": (-1, 2, 32),
    "coplanar_cut": (-1, 0, 16),
    "coplanar_intersection": (0, 1, 16),
    "shared_face": (-1, 3, 40),
    "through_hole": (-1, 1, 30),
    "cavity": (-1, 1, 30),
    "thin_overlap": (.999, 1, 8.008),
    "translated": (99, 101, 30),
}
TRI = struct.Struct("<12fH")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def sub(a, b):
    return tuple(x-y for x, y in zip(a, b))


def cross(a, b):
    x, y, z = a
    u, v, w = b
    return y*w-z*v, z*u-x*w, x*v-y*u


def inspect(data, expected, oracle):
    if len(data) < 84:
        raise ValueError("short STL")
    n, = struct.unpack_from("<I", data, 80)
    if not n or len(data) != 84 + TRI.size*n:
        raise ValueError("invalid STL length")
    edges = collections.Counter()
    volumes, areas, points = [], [], []
    degenerate = 0
    for row in TRI.iter_unpack(data[84:]):
        if not all(map(math.isfinite, row[:12])):
            raise ValueError("nonfinite STL")
        a, b, c = row[3:6], row[6:9], row[9:12]
        points.extend((a, b, c))
        edges.update([(a, b), (b, c), (c, a)])
        normal = cross(sub(b, a), sub(c, a))
        areas.append(math.hypot(*normal)/2)
        degenerate += math.hypot(*normal) <= 1e-12
        volumes.append(math.fsum(x*y for x, y in zip(a, normal))/6)
    volume = math.fsum(volumes)
    bad = sum(1 for a, b in edges if edges[a, b] != 1 or edges[b, a] != 1)
    error = abs(volume-expected)
    lo, hi, area = oracle
    bounds = [value for axis in zip(*points) for value in (min(axis), max(axis))]
    bounds_ok = all(abs(a-b) <= 1e-6 for a, b in zip(bounds, [lo, hi, -1, 1, -1, 1]))
    area_error = abs(math.fsum(areas)-area)
    return dict(bounds=bounds, bounds_ok=bounds_ok, area_error=area_error,
                triangles=n, degenerate=degenerate, bad_directed_edges=bad,
                signed_volume=volume, abs_error=error, stl_sha256=digest(data),
                ok=bounds_ok and area_error <= 1e-5 and not bad and not degenerate and error <= max(1e-6, expected*1e-5))


def measure(cmd, source, expected, oracle, repeats):
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "solid.stl"
        times, hashes = [], set()
        for _ in range(repeats):
            out.unlink(missing_ok=True)
            start = time.perf_counter()
            p = subprocess.run([*cmd, "eval", "--strict", "--out", str(out)],
                               input=source, capture_output=True, timeout=30, cwd=tmp)
            times.append((time.perf_counter()-start)*1000)
            if p.returncode or not out.is_file():
                return dict(ok=False, exit=p.returncode, missing_output=not out.is_file())
            mesh = inspect(out.read_bytes(), expected, oracle)
            hashes.add(mesh["stl_sha256"])
            if not mesh["ok"]:
                return mesh
        return dict(mesh, median_process_ms=round(statistics.median(times), 3),
                    distinct_exports=len(hashes), ok=len(hashes) == 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", type=Path, default=ROOT/"target/release/forma")
    parser.add_argument("--wasm-root", type=Path, default=ROOT)
    parser.add_argument("--repeats", type=int, default=3, choices=range(1, 11))
    args = parser.parse_args()
    native = args.native.resolve()
    root = args.wasm_root.resolve()
    cli, wasm = root/"bin/forma.mjs", root/"wasm/forma.wasm"
    report = dict(native_sha256=digest(native.read_bytes()), wasm_sha256=digest(wasm.read_bytes()),
                  node_cli_sha256=digest(cli.read_bytes()), repeats=args.repeats, cases=[])
    for name, model, expected in CASES:
        source = ("a = "+model+"\n").encode("ascii")
        case = dict(name=name, source_sha256=digest(source), expected=expected)
        for target, cmd in (("native", [native]), ("wasm", ["node", cli])):
            try:
                case[target] = measure(cmd, source, expected, ORACLE[name], args.repeats)
            except (ValueError, OSError, subprocess.TimeoutExpired) as exc:
                case[target] = dict(ok=False, error=type(exc).__name__)
        case["ok"] = case["native"]["ok"] and case["wasm"]["ok"]
        if case["ok"]:
            case["byte_identical"] = case["native"]["stl_sha256"] == case["wasm"]["stl_sha256"]
            case["ok"] = case["byte_identical"]
        report["cases"].append(case)
    print(json.dumps(report, indent=2))
    return int(not all(case["ok"] for case in report["cases"]))


if __name__ == "__main__":
    raise SystemExit(main())
