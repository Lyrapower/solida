# v3 independent review update

Changes from Fable v2:
- Identity evidence is FAIL if any tested identity fails, INCOMPLETE if any is unobservable, otherwise PASS. Nonempty volume success remains separately reported. Empty rejection is not recategorized as a geometry defect.
- Overall dashboard reports INCOMPLETE instead of PASS for missing identity evidence. --enforce returns 3 for either failure or incompleteness.
- Exact rational expected/observed/error/tolerance fields accompany rounded display values. Schema is now 3.
- CLI reads at most 2,000,001 bytes, enforcing the existing 2 MB limit before loading an arbitrarily large file.

Runtime evidence: tests.log, baseline-review.log, gate-summary.json. The archived candidate output remains unchanged. 25 tests include actual CLI subprocesses, malformed-input cases, threshold boundaries, artifact regeneration and the incomplete-evidence regression.

Reproduce:
    python3 -m unittest discover -v
    python3 box_gate.py fixtures/candidate-v0-observations.json --report evidence.json --html Boolean_Truth_Table.html --enforce
The archived candidate must exit 3. This is the expected rejection, not a test infrastructure failure.

Scope: offline fixture checker executed; engine not rerun in this review. No kernel correction, source authenticity certification, new runtime provenance, topology proof or production acceptance is claimed. Browser visual/mobile rendering was not exercised. Engine remains NOT YET ACCEPTED.
Rollback: restore original v2 ZIP. No external dependencies or network calls added.

--- Original v2 documentation ---

# Solida Boolean Truth Table

Open **Boolean_Truth_Table.html** locally. No network, dependencies or execution of Solida is needed to inspect the matrix.

## What this is

An independent gate over archived Boolean measurements: two equal axis-aligned cubes (half-width `s`, the second shifted by `d x s`) combined with add / cut / intersect at 3 scales and 7 offsets, 63 cases. Expected volumes are exact rationals computed from the dimensions. The checker ignores the producer's own `expected`, `pass` and `text` fields. Independently written, not a copy of Forma or fframes code.

## Result on the archived candidate

**40 pass, 9 return success with a wrong volume, 2 nonempty results are rejected, 12 exact-empty results are rejected in strict mode.** Set identities: 15 pass, 2 fail, 25 unobservable. Gate: **FAIL**.

All 11 nonempty failures sit at near contact (`d = 1.999999` and `d = 2.000001`). The largest silent error is the union at half-width 1000, `d = 1.999999`: it is short by 150% of the overlap it is supposed to merge.

Empty rejections are a separate strict-mode contract question, not nonempty failures, and are not enforced.

## Tolerance

    max(1e-13 x s^3, 1e-6 x smallest positive feature volume)
    features = {cube, overlap, cube - overlap}

Error is measured against the smallest feature of the configuration, not against the total volume. A near-contact case exists to test a sliver about 1e-6 of the cube; a tolerance relative to the total would accept an error the size of that sliver on add and cut. This is a proposed audit threshold, not a statement of Solida's production tolerance.

Identity checks (`union + intersection = 2 cubes`, `difference + intersection = 1 cube`) use the sum of the component tolerances and are unobservable when a component was rejected. They cross-check the oracle; they never substitute for the individual cases.

## Changes from the first version

- Tolerance is feature-relative. Six cases the first version passed (add and cut at `d = 1.999999`, all three scales) are wrong by 33% to 150% of the overlap. Counts moved from 46 / 3 to 40 / 9. The two versions' counts are not comparable scores.
- Identity failures are reported as `identity_gate` and enforced with `--enforce`. Two identities that passed before now fail.
- The dashboard headline is chosen from the data (worst silent error, or a clean statement when there is none), so it stays true after a kernel fix. It shows the gate verdict, identity counts, the tolerance rule and error against the smallest feature, and opens every scale that has a failure.
- Input hardening: duplicate keys inside a row, absurd integer magnitudes and pathological nesting are rejected with exit 1.
- Tests run from any directory, check that the shipped `evidence.json` and HTML are exactly what the script produces, and were mutation-checked (11 deliberate breaks of the gate, all caught).
- `evidence.json` is schema 2: adds `ok`, `feature`, `error_vs_feature_pct`, `tolerance`, `tolerance_rule`, `identity_gate`.

## Limits

Axis-aligned equal cubes only; volume only. Topology, bounding boxes and part counts in the producer's `text` field are not checked. Neither native Rust nor bundled WASM was rebuilt or rerun; no kernel code changed. This is not a general B-rep certificate.

## Reproduce

Python 3.9+, standard library only:

    python3 -B -m unittest -v
    python3 -B box_gate.py fixtures/candidate-v0-observations.json --report evidence.json --html Boolean_Truth_Table.html
    python3 -B box_gate.py fixtures/candidate-v0-observations.json --enforce

Exit codes: 0 checked (or enforcement passed), 1 malformed or incomplete data, 3 gate failure under `--enforce`. The archived baseline intentionally returns 3, so do not whitelist it in CI. After a kernel fix, export a fresh same-design matrix from each target, record commit, compiler, target and engine-artifact hash outside the observation file, rerun this gate and keep the artifacts.

Input provenance: unmodified `solida/audit/analytic-boxes.json` from `Solida_Aster_Optimization_Candidate.zip`, user-provided. Its SHA-256 is embedded in the report. No upstream engine code or binaries are redistributed here.
