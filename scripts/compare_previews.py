"""Compare two native Forma builds on Linux.

python3 scripts/compare_previews.py /path/to/baseline target/release/forma
Peak RSS includes parsing, geometry and rendering. It is descriptive, not a CI threshold.
"""
import argparse
import itertools
import os
from pathlib import Path
import statistics
import subprocess
import tempfile

MODELS = [
    "a = box(3, 2, 0.4) | cut(cyl(0.5, 1))",
    "a = sphere(1, 64) | smooth(angle=35)",
    'a = sphere(1, 48) | smooth(angle=35) | mat("glass", color=(0.1,0.5,0.9,0.5))\n'
    "b = box(1, 1, 1, at=(2,0,0))",
]
VIEWS = ["quad", "front", "back", "right", "left", "top", "iso"]


def preview(binary, model, view, size):
    with tempfile.TemporaryDirectory() as directory:
        png = Path(directory) / "preview.png"
        glb = Path(directory) / "scene.glb"
        result = subprocess.run(
            [binary, "eval", "--strict", "--scene", "--render", png,
             "--view", view, "--size", str(size), "--out", glb],
            input=model, text=True, stdout=subprocess.PIPE, check=True, timeout=30,
        )
        if "WT=ok" not in result.stdout or not png.stat().st_size or not glb.stat().st_size:
            raise RuntimeError(result.stdout)
        return png.read_bytes(), glb.read_bytes()


def dense_scene(binaries, shading):
    with tempfile.TemporaryDirectory() as directory:
        source = Path(directory) / "dense.forma"
        source.write_text("\n".join(
            f"a{j} = sphere(1,96,at=({j*3},0,0)) | {shading}" for j in range(12)
        ))
        reference = None
        samples = [[], []]
        for index in (0, 1, 1, 0, 0, 1):
            png = Path(directory) / "dense.png"
            pid = os.posix_spawn(
                binaries[index],
                [binaries[index], "eval", str(source), "--scene", "--render", str(png)],
                os.environ,
                file_actions=[(os.POSIX_SPAWN_OPEN, 1, os.devnull, os.O_WRONLY, 0)],
            )
            _, status, usage = os.wait4(pid, 0)
            if status:
                raise RuntimeError(f"render failed: wait status {status}")
            samples[index].append(usage.ru_maxrss)
            data = png.read_bytes()
            if not data or (reference is not None and reference != data):
                raise RuntimeError(f"inconsistent preview for {shading}")
            reference = data
            png.unlink()
        print(shading, "median peak RSS (KiB)", *map(statistics.median, samples))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline")
    parser.add_argument("candidate")
    args = parser.parse_args()
    binaries = [str(Path(p).resolve(strict=True)) for p in (args.baseline, args.candidate)]
    cases = itertools.product(MODELS, VIEWS, [128, 513])
    for count, case in enumerate(cases, 1):
        if preview(binaries[0], *case) != preview(binaries[1], *case):
            raise RuntimeError(f"PNG or GLB mismatch for {case}")
    print(count, "identical PNG and GLB pairs")
    for shading in ["flat()", "smooth(angle=35)"]:
        dense_scene(binaries, shading)


if __name__ == "__main__":
    main()
