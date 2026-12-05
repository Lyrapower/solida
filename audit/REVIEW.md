# Solida independent review — 2026-12-04 Pacific

Status: NOT YET ACCEPTED. No GitHub publication or local production installation performed.

## Executed evidence

Existing bundled WASM: all five npm_smoke groups completed (API/export/session, edge/trap recovery, CLI, recipes, MCP stdio). Full log: baseline.log. These are baseline tests, not proof of the modified Rust source.
Independent axis-aligned box oracle: 63 combinations, 40 meeting success+volume condition, 11 nonempty failures, 12 strict-mode rejections of mathematically empty results. Tolerance is max(1e-15,1e-6*s^3). Cases cover sizes 0.001,1,1000 and coincident/overlapping/face-touching/near-gap/disjoint operands. This is a bounded matrix, not exhaustive verification.
Concrete false success: scale=1, center distance=1.999999, intersection expected volume 0.000004, returned approximately 0.000002 despite WT=ok. Near-disjoint union at scale1000 returned 15999078444 instead of16000000000. Preserve these fixtures; do not relax tests to pass.
Three actual CSG PNG outputs generated and included. Their GIF is a labeled slideshow, not a temporal simulation.

## Candidate code change

boolean_op and boolean_batch now reject NaN/Inf vertices, out-of-range indices, undersized faces and repeated face indices before triangulation/BVH access. Both operands, all batch tools and zero-tool shortcut are covered by a new Rust regression test. This prevents structurally malformed meshes entering unchecked indexing; it does NOT validate manifoldness, self-intersections or exact geometry.
Rust toolchain absent (`rustc: command not found`). Candidate compilation and native tests BLOCKED. Existing WASM intentionally retained unchanged; never imply candidate is loaded. Rollback: restore boolean.rs from original ZIP and remove boolean_input_contract.rs. README replacement is reversible via README.upstream.md.

## Kernel redesign, ordered by acceptance value

1. Establish explicit Empty/Valid/Invalid/Indeterminate results. Strict modeling may reject Empty but kernel set algebra must distinguish it from algorithm failure. Preserve adapter compatibility with an explicit diagnostic.
2. Replace perturb-and-repair acceptance with robust orientation/classification predicates and consistent intersection constructions. Exact predicates alone do not make generated intersection coordinates exact. Evaluate filtered predicates plus exact fallback against rational box oracles before picking a dependency.
3. Separate topology certificate (closed oriented edges/vertex links) from geometry certificate (self-intersection, signed volume, containment and set identities). On exhausted budget report Indeterminate, never Valid. Keep provenance for rejected/perturbed cases.
4. Differential trial of pure-Rust candidates behind an internal backend interface; compare serialized identical operands, face provenance and tags, not screenshots. Never replace with C++ bindings while advertising a pure-Rust kernel.
5. Add disjoint AABB fast paths only with conservative separation bounds and topology-preserving multi-component assembly. Cache BVHs by immutable geometry hash; instrument triangle pair counts, split counts, retries, memory and p50/p95. No speedup claim until matched workloads run.
6. Expand tests: reflected transforms, huge translations, tiny features, coplanar triangles, edge/vertex contacts, duplicate faces, reversed winding, open inputs, self-intersections, permutations, repeated operations. Verify |A union B|+|A intersection B|=|A|+|B|, difference conservation, symmetry and idempotence with independent analytic/reference results.

## MCP and release gates still open

Run native and rebuilt WASM through the same JSON-RPC corpus: invalid params, notifications, oversized frames, depth/geometry budget, transaction rollback after traps, output traversal/symlink escape, export overwrite, log redaction, process cancellation. Audit HTTP binding/auth/CORS separately; stdio smoke is not HTTP authority validation. Existing smoke does not prove all these properties.
Do not ship old wasm/forma.wasm alongside new source without a machine-readable build manifest: source revision, compiler, target, wasm SHA256, feature flags and test evidence. Pin release actions/dependencies; reproduce native and WASM builds in CI. No automatic publication added.
Retain upstream copyright/license; rename package ownership/URLs only when the intended GitHub/npm ownership is confirmed. Never replace upstream attribution with original-authorship claims.

## Repository research and presentation

Read official repositories 2026-12-04 Pacific. These are useful comparators, NOT a verified fastest-growing ranking (no historical star series obtained).
- https://github.com/elalish/manifold : learn explicit robustness contract, runnable examples and evidence-oriented positioning; C++ implementation is not a pure-Rust drop-in.
- https://github.com/komietty/boolmesh : relevant pure-Rust boolean candidate; independently test completeness/license/version before integration.
- https://github.com/ricosjp/truck : broader Rust CAD comparator; keep faceted mesh scope distinct from curved-surface B-rep claims.
- https://github.com/BorgerLand/meshbool : another pure-Rust port candidate; upstream README reports incomplete features, so evaluate rather than assume parity.

README now leads with actual artifact, local quickstart, MCP config, supported features and known limits. Preserve detailed upstream manual separately. Next presentation milestone: a local WASM boolean playground with editable parameters, side-by-side operands/result, wireframe and error diagnostics, downloadable source+GLB, reduced-motion option. Its displayed measurements must come from the same run/hash as its mesh. No fabricated benchmark chart or AI-generated CAD proof image.

## Handoff

First install a Rust toolchain in the authorized development environment, run cargo test --locked --workspace plus malformed-input tests; rebuild WASM and rerun existing smoke and oracle. Fix the concrete near-contact false successes before labeling v0.1 robust. Reproduce on macOS and Linux. Return logs and raw outputs, not just PASS. This package is an optimization candidate and executable audit foundation, not a completed exact-kernel rewrite.
