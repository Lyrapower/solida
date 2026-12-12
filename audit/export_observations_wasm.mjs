// Export the 63-case analytic box matrix (same design as audit/export_observations.py) from the
// WASM build through the Node API (lib/index.mjs), so the WASM entry point is measured on its own
// and never borrows the native results.
//
//   node audit/export_observations_wasm.mjs <strict|kernel> <out.json> [--expect-commit SHA]
//
// Before measuring, the module must report the exact kernel (and the expected commit when given)
// through getBuildInfo(). Each case must return a boolean `ok` and, for ok=true, finite
// non-negative part volumes; otherwise the export aborts with exit 2 and writes no file. A
// provenance file <out>.provenance.json records the wasm sha256 and build identity.
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync, renameSync, rmSync, existsSync } from "node:fs";
import { evalPipe, getBuildInfo } from "../lib/index.mjs";

const [mode, out, ...rest] = process.argv.slice(2);
if (!["strict", "kernel"].includes(mode) || !out) {
  console.error("usage: node audit/export_observations_wasm.mjs <strict|kernel> <out.json> [--expect-commit SHA]");
  process.exit(64);
}
const expect = rest.includes("--expect-commit") ? rest[rest.indexOf("--expect-commit") + 1] : null;
const abort = (msg) => {
  console.error(`export_observations_wasm: ABORT: ${msg}`);
  process.exit(2);
};
for (const p of [out, `${out}.provenance.json`]) if (existsSync(p)) rmSync(p);

let build;
try {
  build = await getBuildInfo();
} catch (e) {
  abort(`getBuildInfo failed (an old forma.wasm without build identity?): ${e}`);
}
if (build?.kernel !== "exact") abort(`wasm reports kernel ${build?.kernel}, wanted exact`);
if (expect && build.commit !== expect) abort(`wasm reports commit ${build.commit}, wanted ${expect}`);

const rows = [];
for (const s of [0.001, 1, 1000]) {
  for (const d of [0, 0.5, 1, 1.999999, 2, 2.000001, 3]) {
    for (const op of ["add", "cut", "intersect"]) {
      const where = `case s=${s} d=${d} ${op}`;
      const overlap = Math.max(0, 2 - d) * 4 * s ** 3;
      const expected = op === "add" ? 16 * s ** 3 - overlap : op === "cut" ? 8 * s ** 3 - overlap : overlap;
      const code = `a = box(${2 * s},${2 * s},${2 * s}) | ${op}(box(${2 * s},${2 * s},${2 * s}) | move(${d * s},0,0))`;
      let r;
      try {
        r = await evalPipe(code, { strict: mode === "strict" });
      } catch (e) {
        // A thrown error is a rejection only when it is the engine's own message.
        if (mode === "strict" && /invariant violation|empty result/.test(String(e))) {
          r = { ok: false, text: String(e) };
        } else {
          abort(`${where}: threw ${e}`);
        }
      }
      if (typeof r?.ok !== "boolean") abort(`${where}: 'ok' is ${JSON.stringify(r?.ok)}, not a boolean`);
      let vol = 0;
      if (r.ok) {
        const parts = r.parts;
        if (!parts || typeof parts !== "object" || !Object.keys(parts).length) abort(`${where}: ok without parts`);
        for (const [name, p] of Object.entries(parts)) {
          const v = p?.volume;
          if (typeof v !== "number" || !Number.isFinite(v) || v < 0) abort(`${where}: part ${name} volume ${v} is not a finite non-negative number`);
          vol += v;
        }
      }
      rows.push({ s, d, op, expected, vol, ok: r.ok, pass: r.ok && Math.abs(vol - expected) <= Math.max(1e-15, 1e-6 * s ** 3), text: String(r.text ?? "") });
    }
  }
}
writeFileSync(`${out}.partial`, JSON.stringify(rows, null, 2));
renameSync(`${out}.partial`, out);
const sha = (p) => createHash("sha256").update(readFileSync(p)).digest("hex");
const wasmPath = new URL("../wasm/forma.wasm", import.meta.url);
writeFileSync(
  `${out}.provenance.json`,
  JSON.stringify({ entry: "node lib/index.mjs + wasm/forma.wasm", wasm_sha256: sha(wasmPath), build, mode, observations_sha256: sha(out), cases: rows.length }, null, 2),
);
console.log(JSON.stringify({ entry: "wasm", mode, kernel: build.kernel, commit: build.commit, cases: rows.length, ok: rows.filter((r) => r.ok).length }));
