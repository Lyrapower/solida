# Mixed-scale GLB acceptance

Reproduce from the repository root with Python 3.10+, Rust, Node 22+ and the pinned browser test dependencies. Use fresh output directories. Keep the checked-in WASM run before rebuilding.

```sh
python3 tests/glb_matrix.py checked node bin/forma.mjs
cargo build --release --locked -p forma-cli
npm run build:wasm
npm test
npm ci --prefix tests/glb-browser --ignore-scripts --no-audit --no-fund
TMPDIR="$(mktemp -d)" node tests/glb-browser/run.mjs pixels target/release/forma
```

Each matrix saves the source, actual GLB, process results, SHA-256, active mesh counts, per-part bounds, errors in SI units and relative errors in results.json. The browser runner invokes both CLIs and serves the files over loopback. See [engine details and hardware mode](GLB_BROWSER.md). To compare a separate installation, run the Python command with its CLI in a new directory. A baseline outside tolerance exits nonzero after writing results. Supply that directory as the last optional browser argument to measure standalone bore and foil pixels without including them in acceptance.

## Frozen inputs and tolerances

Each unit system (mm and m) has six exports. Plates start at 0 and −1 mm or as an array at +1 and +101 mm. Four consecutive rises measure 1000, 10, 0.1 and 0.01 nm. The two other standalone solids are an 8 × 5 mm foil of thickness 2 µm and a 16-sided pipe of height 4 mm with outer radius 3 mm and inner radius 2 µm. The grouped scene combines the array, foil and pipe. Each grouped GLB also supplies a derived hierarchy control. Only its JSON changes to add a child translation, parent half-turn and nonuniform scale. These transforms test consumers separately from native group generation.

Compare each dimension, level, adjacent rise and inner radius to 1 ppm. Use 3 ppm for signed volume to account for three dimensions. Float32 spacing near unity is about 0.12 ppm. The smallest rise thus has an absolute allowance of 1e-17 m before scaling. Match unique world vertices one to one within one ppm of each axis extent plus four binary64 ulps of that coordinate. Compare rises on both end faces separately so a large box cannot hide a small error. Require exact counts, connected vertices, oppositely paired edges, nonzero triangle areas and Euler characteristic 2 for solids or 0 for the pipe. Check the full bore axis against every projected triangle. The oracle expects Solida's packed static indexed triangles and TRS node layout. It is specific to these fixtures.

## Measured comparison

| Writer | Native | Node/WASM | Observation |
| --- | --- | --- | --- |
| Upstream forma-3d 0.4.5, npm tarball SHA-1 7faa4600205595efce18b2e744b7c17d1712f82f | untested | 0/12 | 36 triangles on the origin plate vs 44 required, first inner radius error 0.08769%, foil volume error 0.16221% |
| Solida #14 b4f5116 | 8/12 | 8/12 | Both array and grouped inputs refused in both units |
| Solida #15 e93345d | 12/12 | 12/12 | Worst relative metric about 0.164 ppm including derived hierarchies |

The npm package comes from a separate upstream distribution. A different node layout alone can fail the part contract. Its array also has 72 triangles against the expected 88. A correct 128-pixel span on both upstream samples coexists with measurable dimensional errors.

Chromium 158.0.8127.0 on ANGLE Vulkan SwiftShader measured 128 pixels for both stock Three.js r170 and camera-relative rendering across 20 bore and foil probes. At 256 × 256, require a continuous central span of 128 ± 1 pixels and both endpoints within one pixel. The report records each orthographic camera. For the smallest step, Three.js measured 128 pixels, a forced float32 world bake measured zero, and Babylon.js 8.20.0 world-space rendering measured zero. Both relative paths measured 128. The adapters require viewer integration. Hardware GPUs and arbitrary third-party viewers remain NOT YET ACCEPTED.

Nine mutations per grouped file exercise lost and repeated children, a cycle, missing rotation, wrong translation, blocked bore, reversed winding, collapsed rise and stretched rise. The browser separately rejects the blocked bore and absent foil in both runtimes, alongside the prior plate controls.

A separate connected profile has 0.01 nm steps at two heights 100 mm apart. Its OBJ export produces 16 vertices. Both GLB routes must report incompatible scales and leave no file. This unsupported case is excluded from the success numerator and denominator. A single float32 origin cannot retain both transitions here. No automatic surface cuts or changes to acceptance thresholds are made.
