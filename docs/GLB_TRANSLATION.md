# A 0.01 nm step after translation

**Verified scope** — real GLB and OBJ exports on Linux x86-64, native Rust release CLI and Node with the checked-in WASM. The plate moves along model Y before export. The control cube stays fixed. The reference is an analytic extrusion authored in mm and m, in single-part and scene modes. Each row covers eight exports of the plate. Baseline [#13](https://github.com/Lyrapower/solida/pull/13) used the same geometry.

| Offset (mm) | Prior rise (nm) | New rise (nm, rounded) | Prior → new triangles |
|---:|---:|---:|---:|
| 0 | 0.01000444 | 0.010000000 | 44 → 44 |
| 0.125 | 0.01455192 | 0.010000000 | 44 → 44 |
| 0.5 | 0 | 0.010000000 | 40 → 44 |
| 1 | 0 | 0.010000000 | 40 → 44 |
| -1 | 0 | 0.010000000 | 40 → 44 |
| 10 | 0 | 0.009999999 | 36 → 44 |

The largest measured error in the final rise was 0.091 ppm rounded up. The acceptance limit for each rise is 1 ppm. At +1 mm the two Y levels are 1.00101010 and 1.00101011 mm. In absolute float32 metres both round to 0.0010010100668296218. A weld-key change alone cannot recover that difference.

## Encoding and reload

For each mesh axis, measure the worst component error of the rounded edge vector divided by the longest component of that edge. Above 1 ppm try the lower endpoint of the shortest affected edge as a local origin. Keep that axis shift only when the worst error improves. Ordinary curved tessellations can exceed the trigger even at their best origin. If the better choice still exceeds 0.1%, the writer rejects the mesh. The [multi-island writer](GLB_BROWSER.md) now tries separate origins for disconnected surfaces before returning a precision error. This guard measures polygon edges and does not certify all possible distances.

The exporter subtracts the origin in model units before rounding, leaves UV projection in the original frame and stores local accessor bounds. The scene writer restores the origin through the instance scale, rotation and translation, then converts axes and units. Rebasing disables float32 GPU instance batches for that prototype. Mesh sharing remains available. The GLB reader welds identical world-space values with canonical signed zero. The previous 10 micrometre import grid could merge distinct points. OBJ and STL import remain unchanged.

## Reproduce

Use fresh output directories and run from the checkout.

~~~sh
cargo test --locked --release -p forma-core --test glb_local_origin
cargo build --locked --release -p forma-cli
SOLIDA_PRECISION_OUT=native-readback node tests/glb_precision_smoke.mjs target/release/forma
SOLIDA_PRECISION_OUT=node-readback node tests/glb_precision_smoke.mjs
diff native-readback/summary.json node-readback/summary.json
npm run build:wasm && npm test
~~~

The JS reader resolves indexed POSITION values from the binary chunk, applies translation in double precision and matches 24 world corners bijectively to OBJ. It checks all four dimensions of the rises, two triangles per riser, their diagonals and winding, 44 nondegenerate triangles, 66 oppositely paired edges and analytic signed volume within 0.5 ppm. The summary reports measured levels in metres and the counterfactual absolute float32 levels separately. Node reloads and re-exports the single parts. Rust repeats the write/read in both up-axis conventions and exercises 16 grouped instances with rotation, nonuniform scale and GPU instancing requested.

Negative controls cover an omitted rise, dropped, duplicated and reversed triangles, translation errors, collapsed and stretched heights, and incompatible detail clusters. The JS reader deliberately rejects transforms outside the translation fixture. The Rust tests exercise the broader TRS path.

See [browser measurements and limits](GLB_BROWSER.md) for Three.js and Babylon.js. Arbitrary feature distributions, exact CAD equivalence and physical GPU coverage remain **NOT YET ACCEPTED**. Re-export from the source model to restore detail already absent from an old GLB.
