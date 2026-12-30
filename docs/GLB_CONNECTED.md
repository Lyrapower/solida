# Two 10 pm steps on a single surface

At 1 and 101 mm the same solid has two 0.01 nm steps, with the high side shifted by 10 pm on half of its 20 mm width. Depth is 5 mm. Both strict GLB routes refused this profile at 57fce7b. The input remains unchanged in connected-mm-1-single.forma. Run the [acceptance commands](GLB_ACCEPTANCE.md) for the original and new suites.

## Representation and limits

If the existing single-origin estimate exceeds 0.1% on a component, try an axis-aligned midpoint cut on each axis. Limit this fallback to static, axis-aligned planar polygons with orthogonal edges, pure translation, and no smoothing across right angles. Interpolate UVs on cut edges and retain the material. Reject a cut touching an existing vertex plane or crossing a face more than twice. Emit two standard TRS nodes with positive uniform scale. Both sides use the same binary grid for anchors. Their seam maps to exactly +1 and −1 locally. The charts remain open at the join. There is no internal wall. Consumers must keep both nodes and apply transforms before joining equal positions. The result is one closed surface in world coordinates. It is not one shared glTF index buffer.

For each chart, verify the predicted packed positions, winding, triangulation, opposite directed edges and local error before serialization. Subtract coordinates on the shortest common decimal grid that round-trips both source numbers when available. Check decoded edge vectors at 1 ppm. Disable transform refitting and GPU instancing in scenes requiring charts. This can increase output size. An unsafe cut still fails explicitly. The negative profile changes one X coordinate from 20 to 21 mm, making a side slanted. OBJ succeeds, both GLB routes reject it and leave no partial file.

The independent reader checks 12 exports per runtime, covering m and mm, 0, +1 and −51 mm starting levels and single and scene modes. Require 20 unique positions including four bit-equal seam positions after world reconstruction, 54 edges, 36 triangles, connectivity, no cap, paired winding, bounds, all four rise measurements per export within 1 ppm, and 10⁻⁵ m³ signed volume within 3 ppm. See connected.json for individual readings. Each export is mutated six ways, introducing a 10⁻¹⁴ m crack, missing chart, unequal scales, winding reversal, collapsed rise and 25% stretch.

## Viewer evidence

Three.js r170 and Babylon.js 8.20.0 each load the same four positive GLBs and ten corrupt controls. Inspect from opposite sides of X = 10 mm at depth 2.5 mm with a 1 mm eye distance. The orthographic field is 20 pm × 4 mm, with near and far planes 0.5 and 1.5 mm. Check all 65,536 pixels of both views against the central 128 columns. Record default world rendering independently. On Chromium 158.0.8127.0 with ANGLE Vulkan SwiftShader the default Three.js mask matched and Babylon showed zero covered pixels. Camera-relative rendering matched in both. A stretched step covered 40,960 pixels instead of 32,768. The seam, missing-node and collapse checks also examine loader geometry. Winding reversal is tested by the independent reader.

## Offline Mac probe

Build after the browser suite with the pinned esbuild 0.25.12 dev dependency from a clean tracked checkout.

```sh
python3 tests/glb-browser/mac.py pixels mac-probe
node tests/glb-browser/mac-test.mjs mac-probe/Solida-Mac.html offline-test.json
```

Open Solida-Mac.html in a normal hardware-accelerated Chrome window on the Mac. No server, shell, Node, Rust, network or model upload is needed on the Mac. The page runs automatically and offers a local JSON download with both renderer strings, engine versions, input digests, masks and PNG samples. If automatic downloads are blocked, click Save evidence JSON. The replay uses archived exports from the two CLIs. It does not build or execute a native Mac exporter.

The automated offline Chromium test verifies software rejection and corrupt digest handling. Hardware status is only a candidate for review. Browser strings and local JSON are self-reported and can be edited. Verify the device, input hashes against independent exports and recorded masks before attributing a hardware result. Physical GPU, WebGPU, arbitrary viewers, oblique or multi-cut surfaces and broader transform support remain NOT YET ACCEPTED.
