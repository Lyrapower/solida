# Solida

**Headless 3D modeling for agents. Pure Rust geometry, CLI, WASM and MCP.**

Experimental fork of [Forma](https://github.com/wrong-nebula/forma), based on supplied 0.4.5 sources. GPL-3.0-or-later; upstream attribution and license retained. Internal executable and package names remain `forma` for compatibility. Do not install the upstream npm package expecting Solida patches.

![Actual bundled-engine boolean outputs](assets/solida-booleans.gif)

The three frames are actual renders of union, difference and intersection, not an animation of intermediate geometry. Reproduce with `node audit/gallery.mjs`.

## Start locally

**Native build (exact boolean kernel).** Rust 1.82+ (workspace `rust-version`; evidence below was produced with 1.97):

```sh
cargo build --locked --release        # target/release/forma and target/release/forma-mcp
target/release/forma spec
target/release/forma eval --strict --out part.glb --render part.png part.forma
```

```text
part = box(2,2,2) | cut(cyl(0.7,3))
```

MCP configuration for the native server (replace the absolute path):

```json
{"mcpServers":{"solida":{"command":"/absolute/solida/target/release/forma-mcp"}}}
```

Four tools: `eval` builds; `inspect` measures; `tx` rolls back; `export` emits artifacts. Treat exports as local filesystem writes, not a security sandbox. Run untrusted agents in a dedicated restricted workspace. Local models and workers without MCP: see [docs/local-workers.md](docs/local-workers.md).

**Node + bundled WASM (no Rust needed) still runs the old tolerance kernel.** `wasm/forma.wasm` is upstream 0.4.5's build and has not been rebuilt from this source (CI's `wasm-npm-smoke` job rebuilds it):

```sh
node bin/forma.mjs eval --strict --out part.glb part.forma
```

## What exists

- Exact mesh CSG (native): manifold-rust 0.19.6, a pure-Rust port of Manifold (Apache-2.0), behind forma's `boolean_op`; per-face tags, lineage and materials carried through. `SOLIDA_BOOLEAN=legacy` selects the old tolerance kernel (native only) for comparison.
- Named parts and materials, transactional modeling, topology diagnostics.
- GLB, STL, OBJ, 3MF and **faceted** STEP; PNG/SVG previews.
- Native Rust and bundled WASM entry points; the WASM is not rebuilt yet (see above).

## Current acceptance

**NOT YET ACCEPTED as a release.** Native Linux x86_64 evidence for commit `a737cde` is in `audit/v0.1/`:

| Check | Result |
| --- | --- |
| `cargo test --release --workspace` | 283 passed, 0 failed (exact kernel and `SOLIDA_BOOLEAN=legacy`) |
| Astra truth table v3, kernel-level matrix | 51 PASS + 12 EMPTY_OK, set identities 42/42, `--enforce` exit 0 |
| Same, strict mode | 51 PASS, 12 empty results refused by design, identities INCOMPLETE, exit 3 |
| Old kernel, strict mode, native | 40 / 9 wrong / 2 rejected, identical to the archived WASM observations |
| 2,600-case axis-aligned box fuzz | 0 wrong; max relative volume error 2.2e-15 |
| MCP stdio smoke | 6/6 |

Not built or run: wasm32 and macOS (CI jobs exist, not yet run). Scope: axis-aligned boxes and the regression suite; no general B-rep or manufacturing certification. Output coordinates are f64; checks on the output use a tolerance of 1e-9 of the part size. Input coordinates closer than max(1e-12 x size, 4 ulp) on one axis are welded together (the only place an input coordinate moves). Shells that touch along an edge are correct geometry but export as an edge shared by four faces; some tools report that as not watertight.

## Reproduce

```sh
cargo test --locked --release --workspace
cargo build --locked --release
python3 -m unittest discover -s audit/truth-table-v3
python3 audit/export_observations.py target/release/forma kernel obs.json
python3 audit/truth-table-v3/box_gate.py obs.json --report ev.json --html tt.html --enforce
python3 audit/mcp_smoke.py target/release/forma-mcp
python3 audit/box_fuzz.py target/release/forma 300 1 fuzz.json 0.5   # needs trimesh
```

[Upstream feature documentation](README.upstream.md) · [Review and next implementation gates](audit/REVIEW.md) · [Truth table v3](audit/truth-table-v3/README.md)
