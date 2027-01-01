# Two 10 pm steps on a single surface

At 1 and 101 mm the same solid has two 0.01 nm steps, with the high side shifted by 10 pm on half of its 20 mm width. Depth is 5 mm. Both strict GLB routes refused this profile at 57fce7b. The input remains unchanged in connected-mm-1-single.forma. Run the [acceptance commands](GLB_ACCEPTANCE.md) for the original and new suites.

## Representation and limits

If the existing single-origin estimate exceeds 0.1% on a component, try an axis-aligned midpoint cut on each axis. Limit this fallback to static flat faces, pure translation, and no smoothing across an edge. [Slanted faces](#slanted-faces) add four checks. Interpolate UVs on cut edges and retain the material. Reject a cut touching an existing vertex plane or crossing a face more than twice. Emit two standard TRS nodes with positive uniform scale. Both sides use the same binary grid for anchors. Their seam maps to exactly +1 and −1 locally. The charts remain open at the join. There is no internal wall. Consumers must keep both nodes and apply transforms before joining equal positions. The result is one closed surface in world coordinates. It is not one shared glTF index buffer.

For each chart, verify the predicted packed positions, winding, triangulation, opposite directed edges and local error before serialization. Subtract coordinates on the shortest common decimal grid that round-trips both source numbers when available. Check decoded edge vectors at 1 ppm. Disable transform refitting and GPU instancing in scenes requiring charts. This can increase output size. An unsafe cut still fails explicitly.

The independent reader checks 24 exports per runtime, 12 square and 12 slanted, covering m and mm, 0, +1 and −51 mm starting levels and single and scene modes. Require 20 unique positions including four bit-equal seam positions after world reconstruction, 54 edges, 36 triangles, connectivity, no cap, paired winding, bounds, all four rise measurements per export within 1 ppm, and the signed volume (10⁻⁵ m³ square, 1.025 × 10⁻⁵ m³ slanted) within 3 ppm. See connected.json for individual readings. Each export is mutated six ways, introducing a 10⁻¹⁴ m crack, missing chart, unequal scales, winding reversal, collapsed rise and 25% stretch. Slanted exports get a seventh, which moves the wall's two seam corners in both charts by 20 ppm. The surface stays closed, but the wall is bent.

## Slanted faces

Moving one corner of the profile from X = 20 to 21 mm slants a 100 mm wall. Before this change both GLB routes refused it. Now the same two steps survive at 10 pm.

A cut through a slanted edge lands between its corners, so the seam point has to be interpolated. Each chart computes it once from the same end of the edge, in source coordinates, and the shared point must decode to the same bits in both. The other two axes are measured from the part's own corner, so a part 3 m from the origin keeps its walls.

The writer still returns an error and leaves no file in these cases. Every row except the last has a test that fails if the shape is accepted. The triangle limit is NOT TESTED.

| Shape | Reason |
| --- | --- |
| A face that is not flat | Cutting it would change the surface |
| Faces that meet at less than the smoothing angle (35° by default) | Each chart sees half a face, so averaged normals could differ |
| A slant that would lose more than 0.1% of its own width, such as 1 nm over 100 mm | Float32 would flatten it |
| Two walls that rounding would push through each other | The result would intersect itself |
| Steps turned off the axes, or at more than two heights | One axis-aligned cut cannot carry them |
| More than 4096 triangles after the cut | The intersection check compares all pairs |

OBJ export still works for the refused fixtures.

## Details that used to vanish silently

Short edges are not the only detail float32 can lose. Four cases exported with exit code 0 and no message, and now have tests.

| Case | Before | Now |
| --- | --- | --- |
| Two lips of a narrow notch with no edge between them | Both lips landed on one position, so the surface was no longer closed | The origin moves next to the notch. If no origin keeps every pair of corners apart, the export is an error |
| A wall that leans very slightly, such as 10 pm over 100 mm | Written square, or with the wrong lean | The origin moves next to the wall, or the part is cut into two charts |
| A straight part and a slightly leaning copy in one scene | Both used the mesh of whichever came first | Parts share a mesh only if they differ by rounding alone |
| Reading a two-chart GLB back into Solida | Node numbers could be off in the last bit, which opened the seam | Numbers are read exactly |

A lean that neither an origin nor two charts can keep is still written flat. The export succeeds and prints `WARN: N face(s) lean by less than GLB can store`. The count is also in `asset.extras.forma_flattened_faces` for callers that use the library, WASM or MCP. It is not an error because remeshed models contain leans of the same size from rounding, and refusing them would block normal work. Those models can also get the warning.

Two walls passing through each other after rounding are checked only on the two-chart path. On the ordinary path this is NOT YET ACCEPTED.

## Viewer evidence

Three.js r170 and Babylon.js 8.20.0 each load the same eight positive GLBs, four of them slanted, and ten corrupt controls. Inspect from opposite sides of X = 10 mm at depth 2.5 mm with a 1 mm eye distance. The orthographic field is 20 pm × 4 mm, with near and far planes 0.5 and 1.5 mm. Check all 65,536 pixels of both views against the central 128 columns. Record default world rendering independently. On Chromium 158.0.8127.0 with ANGLE Vulkan SwiftShader the default Three.js mask matched and Babylon showed zero covered pixels. Camera-relative rendering matched in both. A stretched step covered 40,960 pixels instead of 32,768. The seam, missing-node and collapse checks also examine loader geometry. Winding reversal is tested by the independent reader.

## Offline Mac probe

Build after the browser suite with the pinned esbuild 0.25.12 dev dependency from a clean tracked checkout.

```sh
python3 tests/glb-browser/mac.py pixels mac-probe
node tests/glb-browser/mac-test.mjs mac-probe/Solida-Mac.html offline-test.json
```

Open Solida-Mac.html in a normal hardware-accelerated Chrome window on the Mac. No server, shell, Node, Rust, network or model upload is needed on the Mac. The page runs automatically and offers a local JSON download with both renderer strings, engine versions, input digests, masks and PNG samples. If automatic downloads are blocked, click Save evidence JSON. The replay uses archived exports from the two CLIs. It does not build or execute a native Mac exporter.

The automated offline Chromium test verifies software rejection and corrupt digest handling. Hardware status is only a candidate for review. Browser strings and local JSON are self-reported and can be edited. Verify the device, input hashes against independent exports and recorded masks before attributing a hardware result. Physical GPU, WebGPU, arbitrary viewers, curved or multi-cut surfaces, steps off the axes and broader transform support remain NOT YET ACCEPTED.
