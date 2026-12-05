# Solida

**Headless 3D modeling for agents. Pure Rust geometry, CLI, WASM and MCP.**

Experimental fork of [Forma](https://github.com/wrong-nebula/forma), based on supplied 0.4.5 sources. GPL-3.0-or-later; upstream attribution and license retained. Internal executable and package names remain `forma` for compatibility. Do not install the upstream npm package expecting Solida patches.

![Actual bundled-engine boolean outputs](assets/solida-booleans.gif)

The three frames are actual renders of union, difference and intersection, not an animation of intermediate geometry. Reproduce with `node audit/gallery.mjs`.

## Start locally

Node 18+; no download needed for the bundled WASM:

```sh
node bin/forma.mjs spec
node bin/forma.mjs eval --strict --out part.glb --render part.png part.forma
```

```text
part = box(2,2,2) | cut(cyl(0.7,3))
```

MCP configuration (replace the absolute path):

```json
{"mcpServers":{"solida":{"command":"node","args":["/absolute/solida/bin/forma-mcp.mjs"]}}}
```

Four tools: `eval` builds; `inspect` measures; `tx` rolls back; `export` emits artifacts. Treat exports as local filesystem writes, not a security sandbox. Run untrusted agents in a dedicated restricted workspace.

## What exists

- Tolerance-based mesh CSG, named parts and materials.
- Transactional modeling and topology diagnostics.
- GLB, STL, OBJ, 3MF and **faceted** STEP; PNG/SVG previews.
- Native Rust and bundled WASM entry points; source modifications require rebuilding each independently.

## Current acceptance

**NOT YET ACCEPTED as a robust/exact boolean kernel.** The shipped WASM passes the existing five smoke groups, but an independent 63-case box oracle finds 11 nonempty cases outside its accuracy/success requirement. Another 12 cases are mathematically empty and rejected by strict mode: a semantic distinction, not 12 additional geometry defects. See `audit/REVIEW.md`.

Watertight topology does not certify correct volume or absence of self-intersection. No exact-arithmetic, universal manifold guarantee or manufacturing certification is claimed.

## Reproduce

```sh
node tests/npm_smoke.mjs
node audit/boolean-oracle.mjs
node audit/gallery.mjs
cargo test --locked --workspace
```

The Rust input-validation candidate in this package has NOT been compiled here. Bundled WASM is unchanged and does not contain it. Do not publish either as a tested replacement release.

[Upstream feature documentation](README.upstream.md) · [Review and next implementation gates](audit/REVIEW.md)
