# Tangency cases: where CAD kernels quietly go wrong

Agents that build CAD models tend to report "done" on geometry that is wrong. Public reports put
much of that at exact tangency: two surfaces exactly on top of each other, or solids that touch
only along a line or at a point. One example is ModelRift's CadQuery/OpenCascade run, where a
union silently dropped a core cylinder.

This folder holds twelve such cases written as forma scripts. Each one comes with an expected
answer computed **without the engine**. A `cyl(r, h, segs=n)` is a prism over a regular n-gon,
so every volume follows from polygon areas and convex clipping in about 40 lines of Python
(`cases.py`).

## Run

```
python3 -B run_cases.py /path/to/forma            # solida build: exact and legacy kernels
python3 -B run_cases.py /path/to/forma --kernels exact --json results.json
python3 -B -m unittest -v                         # checks of the expected values and the judge
cargo test -p forma-lang --test edge_cases        # the same cases inside the Rust test suite
```

The scripts need only the Python standard library. Exit code 0 means the exact kernel passed
every case of kind `exact`.

## Results (solida `5ff1f6b`, Linux x86_64)

| case | exact kernel | legacy kernel (forma 0.4.5) |
| --- | --- | --- |
| core added into the exact bore of a tube | PASS | PASS |
| 48-segment core into a 64-segment bore | PASS (relative volume error 3.8e-15) | **SILENT_WRONG**: reported valid with no warning, volume off by 1.6e-5 (relative) |
| tube with bore = core radius, added onto the core | PASS | PASS |
| two coaxial cylinders sharing a side wall | PASS | PASS |
| box face exactly on a cylinder end | PASS | PASS |
| box side touching a cylinder along one edge | PASS, 2 shells | **REFUSED_VALID**: "non-manifold" |
| two cubes touching at one corner | PASS, 2 shells | **REFUSED_VALID**: "non-manifold" |
| core rotated 1e-7° in its bore | genus 64 | genus 0 |
| diamond plug in a square bore (4 through-holes) | PASS, genus 4 | PASS, genus 4 |
| diamond tips touching the bore walls | PASS, 2 shells | **REFUSED_VALID**: not watertight |
| diamond tips 1/1024 into the stock | PASS, genus 4 | PASS, genus 4 |
| diamond edges through the bore corners | PASS, genus 0 | PASS, genus 0 |
| cut leaving a 2^-30-thick slice removed (added 2026-12-10) | PASS, volume exact | **SILENT_WRONG**: volume 8, the cut was skipped |
| two cubes 2^-30 apart (added 2026-12-10) | PASS, 2 shells | **SILENT_WRONG**: 1 shell, the gap bridged (volume 16.0000000037) |

How to read the verdicts:

- **PASS** means watertight, with the volume within 1e-9 (relative), the expected number of
  shells and, where the case pins it, the expected genus.
- **SILENT_WRONG** means the engine reported success, but the volume, the shell count or the
  genus is wrong.
- **REFUSED_VALID** means the input is valid and the engine refused it.

The last row is not scored. The rotated core really does leave 64 slivers, each about 1e-9 wide.
The exact kernel reports them as 64 through holes; the legacy kernel closes them by moving
vertices. The exact answer is correct for the input, but it is probably not what anyone meant.
It is tracked as an open issue in [`docs/solida-known-issues.md`](../../docs/solida-known-issues.md).

The four diamond-plug cases were drafted by dots for [brep-bench](https://github.com/bmander/brep-bench).
Open CASCADE (cadquery-ocp 8.0.1.1.0, `BRepAlgoAPI_Cut` then `BRepAlgoAPI_Fuse`) also builds all four
with the expected volume and area (base case: 31/2 and 51 + 2√2) and a valid solid. Only the
tips-touching variant separates the kernels here: the legacy kernel reports it as not watertight.

## Upstream check: Sculta 0.4.6 (2026-12-08)

forma has been renamed **Sculta** (wrong-nebula/forma now resolves to
[wrong-nebula/sculta](https://github.com/wrong-nebula/sculta); same HEAD). The cases were run unchanged on
Sculta 0.4.6 at `ef4024e`, built from source (`cargo build --release -p sculta-cli`, Linux x86_64):

```
python3 -B run_cases.py /path/to/sculta --kernels exact --json results/sculta-0.4.6-ef4024e.json
```

| case | Sculta 0.4.6 |
| --- | --- |
| core added into the exact bore of a tube | PASS |
| 48-segment core into a 64-segment bore | **SILENT_WRONG**: reported watertight, volume off by 1.56e-5 (relative), genus 36 instead of 0 |
| tube with bore = core radius, added onto the core | PASS |
| two coaxial cylinders sharing a side wall | PASS |
| box face exactly on a cylinder end | PASS |
| box side touching a cylinder along one edge | **REFUSED_VALID**: `WT=BAD` |
| two cubes touching at one corner | **REFUSED_VALID**: `WT=BAD` |
| core rotated 1e-7° in its bore | genus 0, 1 shell (not scored) |
| diamond plug in a square bore (4 through-holes) | PASS, genus 4 |
| diamond tips touching the bore walls | **REFUSED_VALID**: `WT=BAD` |
| diamond tips 1/1024 into the stock | PASS, genus 4 |
| diamond edges through the bore corners | PASS, genus 0 |

Same verdicts as forma 0.4.5 on every case. The full per-case output is in
[`results/sculta-0.4.6-ef4024e.json`](results/sculta-0.4.6-ef4024e.json). Only the binary was run;
no Sculta code is copied here.

## Upstream check: Sculta main at `739a894` (2026-12-10)

Same cases, same command, on Sculta main at `739a894` (version still 0.4.6). The three contact
cases that `ef4024e` refused are now **accepted with a wrong answer**:

| case | `ef4024e` | `739a894` |
| --- | --- | --- |
| 48-segment core into a 64-segment bore | SILENT_WRONG (genus 36) | SILENT_WRONG (genus 36, volume off by 1.61e-5) |
| box side touching a cylinder along one edge | REFUSED_VALID | **SILENT_WRONG**: watertight, 1 shell (expected 2), the box's far face at x = 2.9999479 instead of 3 |
| two cubes touching at one corner | REFUSED_VALID | **SILENT_WRONG**: watertight, volume 9.000057 (expected 9), the small cube's corner at (2.0000232, 1.9999884, 2.0000268) instead of (2, 2, 2) |
| diamond tips touching the bore walls | REFUSED_VALID | **SILENT_WRONG**: watertight, 1 shell and genus 3 (expected 2 shells, genus 1), top at z = 0.5000268 |

The other eight cases are unchanged. In each new failure the second operand comes back moved by
about 2–5e-5, so the two solids no longer touch, and `eval --json` reports `ok: true` with no
warning, with or without `--strict`. Building each commit between the two, the change comes
from `9c9b985` (PR #385, "localized booleans and incremental self-intersection certificate"),
whose message says pinched vertices now trigger the perturbation retries; its parent `ef4024e`
still refuses all three. Full output:
[`results/sculta-0.4.6-739a894.json`](results/sculta-0.4.6-739a894.json).

## Upstream check: the two 2^-30 cases on Sculta main `739a894` (2026-12-10)

Both are wrong there too, reported as valid with no warning: the 2^-30 cut is skipped (volume
exactly 8, expected 8 - 2^-28) and the two cubes 2^-30 apart come back as one shell (volume
16.0000000037). Full output: [`results/sculta-0.4.6-739a894-hair.json`](results/sculta-0.4.6-739a894-hair.json).
Not yet reported upstream.

## Bring a case

Add a `(id, title, script, volume, shells, genus, kind)` row to `CASES` in `cases.py`. Compute
its expected values without the engine, as the existing rows do. If the default relative volume
tolerance (1e-9) is coarser than what the case tests, set a tighter one in `TOLERANCE` (the 2^-30
slice is 3.7e-9 of the volume, so a kernel that skips it would pass at 1e-9). Then:

```
python3 -B cases.py --write ../../crates/forma-lang/tests/cases/tangency.tsv
python3 -B run_cases.py /path/to/forma
cargo test -p forma-lang --test edge_cases
```

The Rust harness (`crates/forma-lang/tests/edge_cases.rs`) reads every `tests/cases/*.tsv`, runs
each case at kernel level and reports all failures together; CI fails if the table and
`cases.py` disagree. The cases that break something are the most useful ones.
