# Can a 0.01 nm step survive a browser draw?

The original [translated plate](GLB_TRANSLATION.md) is 60 mm wide. One input mesh now contains two disconnected plates offset by 1 and 101 mm. The prior writer refused that mesh. Each plate contains four rises of 1000, 10, 0.1 and 0.01 nm. An additional Rust fixture changes just the distant final rise to 1 nm.

## What changed

When a single local origin still leaves more than one part per million of edge-vector error, the writer examines vertex-connected components. It separates them only if independent origins lower the worst error. Face order within each island, corner UVs, material assignments and smoothing options survive. The scene path preserves the part transform and group and shares buffers across repeated references. It limits transform matching error to one part per million of the shortest nonzero candidate edge, while allowing identical parts to share geometry. A split mesh can now appear as multiple nodes. Scene names after the first island gain an __island_N suffix.

For eligible orthogonal components, the [connected profile path](GLB_CONNECTED.md) uses an exactly shared cut. One connected surface can still exceed the existing 0.1% safety limit and return a precision error. The 1 ppm trigger is an optimization threshold. It does not guarantee 1 ppm accuracy for arbitrary shapes or distances between unconnected surfaces.

## Observed pixels

Chromium 158.0.8127.0, WebGL2 via ANGLE Vulkan SwiftShader, Linux x86-64. The renderer is software. Node WASM and the release Rust CLI each exported single and scene files from metre and millimetre inputs. Eight GLBs, two inspection points each. Both engines loaded the actual GLBs through their own glTF importers. Measurements use unlit white materials and a 256 by 256 orthographic viewport spanning 0.02 nm across the rise. Near and far planes isolate the fourth riser. A correctly placed face occupies pixels 64 through 191.

| Engine and path | Measured span in all 16 views |
|---|---:|
| Three.js r170, loader transforms retained | 128 rows |
| Three.js, world positions baked into float32 | 0 rows |
| Three.js, focus subtracted before baking | 128 rows |
| Babylon.js 8.20.0, absolute world, high precision matrices | 0 columns |
| Babylon.js, root and camera shifted together | 128 columns |

The test reads WebGL pixels immediately after each draw. Three.js also checks the world coordinates, four rises at both depths, 24 vertices, 44 triangles, 66 paired edges and signed volume per island. The small height comparison allows 2 ppm for subtraction at the farther location. Direct GLB mutations exercise reversed translation, a collapsed rise, a 25% stretch and reversed triangle winding. Babylon independently rejects the first three by pixel coverage. Absolute paths are diagnostic controls for the pinned engines.

## Use the adapters

The viewer helpers have no runtime imports. Use them on the original static loader result before a float32 world bake. Keep the original for picking and repeated focus changes. The inspection point and camera eye are in glTF world metres. Restore world coordinates of a relative pick by adding the focus.

~~~js
import { relativeView } from 'forma-3d/precision-view';
// Detached Three.js root and camera, with camera already oriented toward focus.
const view = relativeView(gltf.scene, camera, focus);
renderer.render(view.scene, view.camera);
~~~

This creates a snapshot with shared geometry and materials. Recreate it after camera or scene changes. Avoid disposing shared assets. For a flat buffer, update the snapshot world matrices and apply them to cloned geometry. Keep the original scene intact. A single flattened buffer cannot preserve all distant features at once.

~~~js
import { babylonInspection } from 'forma-3d/precision-view';
// Use a right-handed Babylon scene, useHighPrecisionMatrix: true,
// a detached GLB root and an oriented, detached FreeCamera.
const inspection = babylonInspection(imported.meshes[0], camera);
try {
  inspection.set(worldEye, focus);
  scene.render();
} finally {
  inspection.restore();
}
~~~

Use a dedicated inspection scene. Shift other world-space resources consistently if adding lights or overlays. The helper changes root and eye positions only. A viewer that has already rounded away geometry needs a fresh import.

## Repeat on Linux x86-64

Use Node 22.17+ in the 22 series or Node 24 and a fresh output directory. Only the browser tests need the isolated npm dependencies.

~~~sh
cargo build --locked --release -p forma-cli
cargo test --locked --release -p forma-core --test glb_local_origin
npm ci --prefix tests/glb-browser --ignore-scripts --no-audit --no-fund
TMPDIR="$(mktemp -d)" node tests/glb-browser/run.mjs ./pixel-run target/release/forma
~~~

Inspect report.json, the generated Forma inputs, GLBs and framebuffer PNGs. The paths named shift, collapse, stretch and flip are deliberate corruptions. The browser harness serves only a fixed set of local files and uses bundled headless Chromium for these generated fixtures. Do not use the test harness to open untrusted sites.

**NOT YET ACCEPTED** — physical GPU drivers, WebGPU, arbitrary third-party viewers, animated or skinned assemblies, general connected surfaces outside the two-chart path and recovering lost detail from previously flattened coordinates.

### Optional system Chrome run

On a Mac with a display and a native Rust build, use the same locked test packages. Select local Chrome instead of bundled Chromium. The engine and driver can change the absolute baseline. Keep the complete report and record host, OS and GPU independently.

~~~sh
GLB_CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
GLB_HEADED=1 GLB_REJECT_SOFTWARE=1 \
node tests/glb-browser/run.mjs ./mac-pixels target/release/forma
~~~

The optional filter rejects known software renderer strings. An unfamiliar driver label alone cannot establish physical GPU execution.

### Translation sweep

The Rust regression places a second copy at −110, −80, −55, +50, +75 and +120 mm relative to the first plate at +1 mm. A prior single-part path independently rounded each local copy, giving a 1.305 ppm final-rise error at −109 mm after world reconstruction. Both default paths now share one reference frame for copies that meet the feature-scale matching criterion. The sweep checks both rises to 1 ppm in both writer paths. Explicit scene export with deduplication disabled does not receive that reuse benefit.

See the [mixed-scale acceptance matrix](GLB_ACCEPTANCE.md) for through-holes, foil thickness, hierarchical transforms and package comparisons.
