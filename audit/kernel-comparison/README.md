# Same inputs, three pure-Rust boolean kernels

Compared on 2026-12-05, Linux x86_64, rustc 1.97, release builds, one process at a time:

| Kernel | Source / license | Fuzz, 2,600 box sequences | Cube matrix, 63 cases | Lattice mast, 3 and 6 tiers |
| --- | --- | --- | --- | --- |
| **manifold-rust 0.19.6** (in solida) | crates.io, Apache-2.0 | 2,600 correct, closed | 63 correct | closed; volumes agree with the others to 1e-15 |
| boolmesh 0.2.3 | crates.io, MPL-2.0 | 2,600 correct, closed | 63 correct | closed; same volumes |
| meshbool (git 28d2925) | GitHub only, Apache-2.0 | 2,600 correct, closed | 63 correct | closed; same volumes |

Total time over the fuzz corpus, four runs each: manifold-rust 394–445 ms, boolmesh 438–484 ms,
meshbool 395–504 ms. Masts (both): 123–136, 163–175 and 123–135 ms. Same order of magnitude; no
kernel wins clearly on speed.

What the comparison does and does not show:

- **Inputs:** identical triangle meshes for every kernel. The 2,600 box sequences are the ones
  `audit/box_fuzz.py` generates (same RNG, exact volume by cell decomposition). The 63 cases are
  Astra's two-cube matrix, with the truth table's tolerance. The masts are rotated box beams, union
  only.
- **Judging:** done by this harness from the output triangles, the same way for all three: volume
  by the divergence theorem about the bbox centre, and closedness (every directed edge matched by
  its reverse after welding identical positions). Kernel-reported volumes are not used.
- **Result:** all three are correct on this corpus. The worst error against the exact answer is
  2.1e-10 relative (half-width 0.001, d = 1.999999, intersect; it is the f64 rounding of the
  input `d·s`). It is the same in all three.
- **Not covered:** curved primitives, decimal near-coincidences under rotation, very large
  meshes, threading. It is a correctness and speed check on box-based inputs, not a full ranking.

Differences that matter for solida:

- **boolmesh** cannot represent an empty result: a boolean whose result is empty returns
  `Err("empty pos matrix")`. Without handling, 1,255 of the 2,600 sequences error out on an
  empty intermediate. The adapter here maps that one error to "empty" and applies the set rules;
  no other error occurred. It is licensed MPL-2.0 (file-level copyleft, compatible with GPL-3.0).
- **meshbool** is not published on crates.io, and its manifest builds only a staticlib. It must
  be vendored with `crate-type` changed to `rlib` (see `prepare_meshbool.sh`). It uses edition
  2024 and rust-version 1.91, which is above solida's 1.82. Its README says many features are
  unported.
- **manifold-rust** is on crates.io and pinned (`=0.19.6`). Its timing code is wasm32-safe,
  and it exposes the exact predicates and `rebuild_solid` that solida uses for flap removal.

Decision: keep manifold-rust. On this evidence none of the others is more correct or clearly
faster, and switching would cost the packaging (meshbool) or empty-result handling (boolmesh).

Reproduce:

    ./prepare_meshbool.sh
    cargo build --release
    python3 gen_cases.py cases.json
    for k in mr bm mb; do target/release/boolcmp $k cases.json > out_$k.jsonl; done
    python3 tally.py

`results-raw.jsonl.gz` holds every per-case result of the last run;
`results-summary.json` is its tally.
