# Native and WASM Boolean regression checks

Run from the repository root with Python 3.9+, Node and Rust. The default compares
the locally built CLI against the checked-in WASM through its actual Node CLI.

```sh
cargo build --locked --release -p forma-cli
python3 -m unittest discover -s scripts -p test_boolean_parity.py
python3 scripts/boolean_parity.py > parity.json
```

To check a fresh WASM build without replacing the shipped binary, use a separate
checkout of the same revision with the wasm32-unknown-unknown Rust target installed.

```sh
scratch=$(mktemp -d)
git archive HEAD | tar -x -C "$scratch"
(cd "$scratch" && npm run build:wasm && npm test)
python3 scripts/boolean_parity.py --wasm-root "$scratch" > rebuilt.json
```

Run only trusted builds. The script executes the specified binary and Node entry point.
Use --native to override the release CLI. Each case sends identical ASCII bytes to
both clients with eval --strict. Source hashes identify the actual input. The
three default repetitions start fresh processes, delete previous output and check
every export. Timings include process startup and I/O. No throughput claim is made.

## Independent expectations

All boxes have side length 2 except the cutters. Volumes are signed using the
triangle winding. Areas include internal cavity walls. The translated hole moves
100 units along X. The thin intersection has width 0.001.

| Solid | Volume | Surface | X range |
|---|---:|---:|---|
| Control | 8 | 24 | -1 to 1 |
| Union | 12 | 32 | -1 to 2 |
| Difference | 4 | 16 | -1 to 0 |
| Intersection | 4 | 16 | 0 to 1 |
| Shared face union | 16 | 40 | -1 to 3 |
| Through hole | 6 | 30 | -1 to 1 |
| Enclosed cavity | 7 | 30 | -1 to 1 |
| Thin overlap | 0.004 | 8.008 | 0.999 to 1 |
| Translated hole | 6 | 30 | 99 to 101 |

Y and Z bounds are [-1, 1]. Require finite binary STL records, exact file length,
one oppositely directed mate per edge at exported precision and triangle double
area above 1e-12. Absolute tolerances are 1e-6 for bounds, 1e-5 for surface area
and max(1e-6, expected volume times 1e-5) for volume. A missing export, failed
check, nondeterministic repetition or byte difference fails the run. Byte equality
is deliberately stricter than geometric equivalence. Inspect both metrics before
diagnosing a kernel defect. These small axis-aligned fixtures cannot establish
self-intersection freedom or arbitrary mesh correctness.

## Observed on 8c7624bbf79d

Rust 1.90.0, Node 24.24.0, Linux. Nine cases per comparison, three repetitions.
All native and WASM pairs exported identical bytes. Maximum absolute volume
error was 5.15e-8 on the thin overlap. The distributed and rebuilt modules had
different SHA-256 prefixes (f95ace5dd0a4 and 750eb736442a). These observations
only establish agreement on the listed cases. No kernel or release artifact changes.
