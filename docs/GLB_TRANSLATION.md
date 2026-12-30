# Translation sensitivity of the GLB staircase

Base 0867e8037b9c9c5c115e823a6ea7d661761bcf32. The same extruded staircase was moved along model Y before export. The reference cube stays fixed in scene mode. Each row was observed in both model units (mm and m), single and scene mode, through the checkout Node CLI and native Rust debug CLI on Linux x86-64. All eight observations per row agreed.

| Y offset (mm) | Measured fourth rise (nm) | Rises lost | Part triangles |
|---:|---:|---:|---:|
| 0 | 0.01000444 | 0 | 44 |
| 0.125 | 0.01455192 | 0 | 44 |
| 0.5 | 0 | 1 | 40 |
| 1 | 0 | 1 | 40 |
| -1 | 0 | 1 | 40 |
| 10 | 0 | 2 | 36 |

At x = 40 mm the intended endpoints are 0.00101010 and 0.00101011 mm plus the offset. OBJ retained both at both extrusion depths in every case. Indexed binary GLB positions at +1 mm give a single level of 0.0010010100668296218 m after undoing the axis sign. Both side triangles disappear and the caps lose two triangles in total. No triangles with repeated corner positions remain. At +0.125 mm the rise survives with about 45.5% height error.

Run from the checkout with fresh output directories.

~~~sh
SOLIDA_PRECISION_OUT=node-readback node tests/glb_precision_smoke.mjs
cargo build --locked -p forma-cli
SOLIDA_PRECISION_OUT=native-readback node tests/glb_precision_smoke.mjs target/debug/forma
diff node-readback/summary.json native-readback/summary.json
~~~

The summary records measured levels in metres separately from binary32 predictions. Each stem identifies offset, scene mode and input units. A zero width requires the merged level at both depths. The omitted-step negative control and full shell checks remain in place. A change to local coordinates or node transforms needs a new world-space readback before updating this characterization.

**NOT YET ACCEPTED** for preserving every translated rise. This test detects the existing loss and does not change the exporter. The sampled offsets do not establish a universal threshold. Rounding depends on both absolute position and alignment with representable values.
