#!/usr/bin/env node
/**
 * forma-3d-mcp — Compact stdio JSON-RPC 2.0 MCP server (4 tools, ~1,000 o200k tokens).
 * Powered by Forma's bundled pure-Rust WebAssembly engine (zero external dependencies).
 * Full parity with native `forma-mcp`: fused `eval(out=[...])`, batched `export(paths=[...])`,
 * named `view`, single-part `inspect(part=...)`, staleness tracking, and `--log`/`FORMA_MCP_LOG`.
 */

import { spawn, execFile } from "node:child_process";
import { lstatSync, readFileSync, readdirSync, realpathSync, existsSync, rmSync } from "node:fs";
import { appendFile, mkdir, readFile, rename, rm, stat, writeFile } from "node:fs/promises";
import { basename, dirname, extname, isAbsolute, join, resolve, sep } from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath } from "node:url";
import { loadForma } from "../lib/index.mjs";
import { writeBlendFromGlbBytes } from "./blend-bridge.mjs";

/**
 * File access is confined to a server root (`--root DIR`, FORMA_MCP_ROOT, or the working
 * directory at start-up), as in the native server: export paths and script `load()` files must
 * resolve inside it, through no symlink leaving it; exports never write through a symlink and go
 * through a temporary file + rename; `--no-fs` disables script file reads.
 */
const SANDBOX = (() => {
  const argv = process.argv.slice(2);
  let root = process.env.FORMA_MCP_ROOT && process.env.FORMA_MCP_ROOT.trim() ? process.env.FORMA_MCP_ROOT : null;
  let allowImport = true;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === "--root") root = argv[++i];
    else if (argv[i].startsWith("--root=")) root = argv[i].slice(7);
    else if (argv[i] === "--no-fs") allowImport = false;
  }
  const canon = realpathSync(root ?? process.cwd());
  process.chdir(canon);
  return { root: canon, allowImport };
})();

const within = (p) => p === SANDBOX.root || p.startsWith(SANDBOX.root.endsWith(sep) ? SANDBOX.root : SANDBOX.root + sep);

function deepestExisting(p) {
  let cur = p;
  while (!existsSync(cur)) {
    const up = dirname(cur);
    if (up === cur) break;
    cur = up;
  }
  return cur;
}

/** Resolve a path inside the root, or throw. Used for exports (target may not exist yet). */
function resolveOut(p) {
  if (p.includes("\0")) throw new Error(`path '${p}' contains a NUL byte`);
  if (p.split(/[\\/]+/).includes("..")) throw new Error(`path '${p}' contains '..'; outputs must stay inside the server root`);
  const joined = isAbsolute(p) ? resolve(p) : resolve(SANDBOX.root, p);
  // Resolve the deepest existing ancestor (following symlinks, so /var and /private/var on macOS
  // are the same place) and require it inside the root; append the not-yet-existing rest.
  const parent = dirname(joined);
  const anc = deepestExisting(parent);
  const real = realpathSync(anc);
  if (!within(real)) throw new Error(`path '${p}' is outside the server root '${SANDBOX.root}'`);
  const full = join(real, parent.slice(anc.length), basename(joined));
  if (existsSync(full) || (() => { try { lstatSync(full); return true; } catch { return false; } })()) {
    const st = lstatSync(full);
    if (st.isSymbolicLink()) throw new Error(`refusing to write '${p}': it is a symlink`);
    if (st.isDirectory()) throw new Error(`refusing to write '${p}': it is a directory`);
  }
  return full;
}

/** Resolve a file a script wants to read, or return null (Forma then reports it missing). */
function resolveIn(p) {
  if (!SANDBOX.allowImport || p.includes("\0")) return null;
  const full = isAbsolute(p) ? resolve(p) : resolve(SANDBOX.root, p);
  try {
    const real = realpathSync(full);
    return within(real) ? real : null;
  } catch {
    return null;
  }
}

const MAX_RENDER_SIZE = 4096;
function renderSize(args) {
  if (args.size == null) return 512;
  if (!Number.isInteger(args.size) || args.size < 16 || args.size > MAX_RENDER_SIZE) {
    throw new Error(`'size' must be an integer from 16 to ${MAX_RENDER_SIZE}`);
  }
  return args.size;
}

let TMP_SEQ = 0;
/** Write via a temporary file next to the target and rename it into place. */
async function atomicWrite(target, data, encoding) {
  const tmp = join(dirname(target), `.${basename(target)}.solida-tmp-${process.pid}-${TMP_SEQ++}${extname(target)}`);
  try {
    await writeFile(tmp, data, encoding);
    await rename(tmp, target);
  } catch (e) {
    await rm(tmp, { force: true });
    throw e;
  }
}

const VERSION = JSON.parse(
  readFileSync(new URL("../package.json", import.meta.url), "utf-8")
).version;

function buildToolsSchema(specPipe) {
  return [
    {
      name: "eval",
      description: `Run Forma-Pipe (strict=true default auto-rolls back; auto-lints; out[] exports + inline PNG).\n${specPipe}`,
      inputSchema: {
        type: "object",
        properties: {
          code: { type: "string" },
          strict: { type: "boolean" },
          out: {
            type: "array",
            items: { type: "string" },
            description: "Export/render paths (.png returns inline).",
          },
          part: { type: "string" },
          scene: { type: "boolean", description: "All parts." },
          size: { type: "integer" },
          view: {
            type: "string",
            enum: ["quad", "front", "back", "right", "left", "top", "iso"],
          },
        },
        required: ["code"],
      },
    },
    {
      name: "inspect",
      description: "Scene invariants, single-part features, full lint/contacts, or topic spec.",
      inputSchema: {
        type: "object",
        properties: {
          topic: {
            type: "string",
            enum: ["deform", "curves", "uv", "remesh", "scene"],
            description: "Spec topic.",
          },
          part: { type: "string" },
          lint: { type: "boolean" },
        },
      },
    },
    {
      name: "tx",
      description: "CoW snapshot (eval strict=true already auto-rolls back errors).",
      inputSchema: {
        type: "object",
        properties: {
          action: { type: "string", enum: ["checkpoint", "rollback", "undo", "reset"] },
          tag: { type: "string" },
        },
        required: ["action"],
      },
    },
    {
      name: "export",
      description: "Export .glb/.step/.3mf/.stl/.obj/.svg/.blend/.png (PNGs return inline).",
      inputSchema: {
        type: "object",
        properties: {
          path: { type: "string" },
          paths: { type: "array", items: { type: "string" } },
          part: { type: "string" },
          scene: { type: "boolean", description: "All parts." },
          size: { type: "integer", description: "PNG px." },
          view: { type: "string", description: "quad|front|back|right|left|top|iso" },
        },
      },
    },
  ];
}

function parseLogPath(argv, envLog) {
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--log" && i + 1 < argv.length) {
      const val = argv[i + 1].trim();
      if (val) return val;
    } else if (argv[i].startsWith("--log=")) {
      const val = argv[i].slice("--log=".length).trim();
      if (val) return val;
    }
  }
  const envVal = typeof envLog === "string" ? envLog.trim() : "";
  return envVal || null;
}

function collectEvalOutPaths(args) {
  if (args?.out == null) return [];
  if (typeof args.out === "string") {
    const s = args.out.trim();
    if (!s) throw new Error("'out' path must be non-empty");
    return [s];
  }
  if (!Array.isArray(args.out)) {
    throw new Error("'out' must be a path string or array of path strings");
  }
  const out = [];
  for (const item of args.out) {
    if (typeof item !== "string" || !item.trim()) {
      throw new Error("every entry in 'out' must be a non-empty string");
    }
    const s = item.trim();
    if (!out.includes(s)) out.push(s);
  }
  return out;
}

function collectExportPaths(args) {
  const out = [];
  if (args?.path !== undefined) {
    if (typeof args.path !== "string" || !args.path.trim()) {
      throw new Error("'path' must be a non-empty string");
    }
    out.push(args.path.trim());
  }
  if (args?.paths !== undefined) {
    if (!Array.isArray(args.paths)) {
      throw new Error("'paths' must be an array of non-empty strings");
    }
    for (const item of args.paths) {
      if (typeof item !== "string" || !item.trim()) {
        throw new Error("every entry in 'paths' must be a non-empty string");
      }
      const s = item.trim();
      if (!out.includes(s)) out.push(s);
    }
  }
  if (out.length === 0) {
    throw new Error("missing 'path' or non-empty 'paths'");
  }
  return out;
}

async function exportSinglePath(session, p, { part, isScene, size, view, target }) {
  const label = p;
  p = target;
  await mkdir(dirname(p), { recursive: true });
  if (!within(realpathSync(dirname(p)))) throw new Error(`'${label}' resolves outside the server root`);
  const ext = extname(p).replace(/^\./, "").toLowerCase();
  if (isScene) {
    const partsCount = Object.keys(session.inspect().parts ?? {}).length;
    if (ext === "png") {
      const t0 = performance.now();
      const bytes = session.exportViewPngBytes({ size, view, scene: true });
      await atomicWrite(p, bytes);
      const ms = performance.now() - t0;
      return [
        `OK rendered ${size}x${size} scene ${view} preview '${label}' (parts=${partsCount}) [${ms.toFixed(2)}ms]`,
        bytes,
      ];
    }
    if (ext === "svg") {
      const t0 = performance.now();
      const svg = session.exportSceneSvg();
      await atomicWrite(p, svg, "utf-8");
      const ms = performance.now() - t0;
      return [
        `OK drew scene engineering blueprint '${label}' (parts=${partsCount}) [${ms.toFixed(2)}ms]`,
        null,
      ];
    }
    if (ext === "blend") {
      await writeBlendFromGlbBytes(session.exportSceneBytes("glb"), p);
      const byteLen = (await stat(p)).size;
      return [`OK exported multi-node scene '${label}' (${byteLen} bytes, parts=${partsCount})`, null];
    }
    const bytes = session.exportSceneBytes(ext);
    await atomicWrite(p, bytes);
    return [`OK exported multi-node scene '${label}' (${bytes.length} bytes, parts=${partsCount})`, null];
  }

  const t0 = performance.now();
  if (ext === "png") {
    const bytes = session.exportViewPngBytes({ part, size, view, scene: false });
    await atomicWrite(p, bytes);
    const ms = performance.now() - t0;
    return [`OK rendered ${size}x${size} ${view} preview '${label}' [${ms.toFixed(2)}ms]`, bytes];
  }
  if (ext === "blend") {
    await writeBlendFromGlbBytes(session.exportBytes("glb", { part }), p);
  } else {
    const writtenBytes = session.exportBytes(ext, { part, size });
    await atomicWrite(p, writtenBytes);
  }
  const ms = performance.now() - t0;
  if (ext === "svg") {
    return [`OK drew engineering blueprint '${label}' [${ms.toFixed(2)}ms]`, null];
  }
  const inv = session.invariants(part);
  return [
    `OK exported '${label}' V=${inv.verts} F=${inv.faces} WT=${inv.watertight ? "ok" : "BAD"} NM=${inv.non_manifold_edges} vol=${Number(inv.volume).toFixed(3)}`,
    null,
  ];
}

function multiPartSingleExportNote(session, part, isScene) {
  if (isScene || part) return null;
  const sync = session.syncStatus();
  const count = Number(sync.parts ?? 0);
  if (count <= 1) return null;
  const last = sync.last_part || "last";
  return `NOTE: exported last part '${last}' only (parts=${count}); pass scene=true for all parts`;
}

async function preloadLocalAssets(session, code) {
  const re = /\b(?:load|import)\s*\(\s*(?:(?:path|file)\s*=\s*)?["']([^"']+)["']/g;
  const seen = new Set();
  for (const m of code.matchAll(re)) {
    const key = m[1].trim();
    if (!key || seen.has(key)) continue;
    seen.add(key);
    const real = resolveIn(key);
    if (!real) continue; // outside the root, --no-fs, or missing: Forma reports it
    try {
      const bytes = await readFile(real);
      session.insertAsset(key, bytes);
    } catch {
      // Let Forma's own load() report missing/invalid files cleanly
    }
  }
}

async function handleToolCall(engine, session, name, args) {
  const [isError, text, pngs] = await handleToolCallInner(engine, session, name, args);
  return [isError, text, pngs, REPLAY.op];
}

/** How to redo the current call's effect on the scene (no file output); read by the supervisor. */
const REPLAY = { op: null };

async function handleToolCallInner(engine, session, name, args) {
  REPLAY.op = null;
  try {
    if (name === "eval") {
      if (typeof args?.code !== "string") {
        return [true, "ERR: missing 'code' string", []];
      }
      const outPaths = collectEvalOutPaths(args);
      // Every output path and the render size are checked before the script runs.
      const targets = outPaths.map(resolveOut);
      const size = renderSize(args);
      const strict = args.strict == null ? true : Boolean(args.strict);
      REPLAY.op = { tool: "eval", code: args.code, strict };
      await preloadLocalAssets(session, args.code);
      const obs = session.eval(args.code, { strict });
      const lines = [obs.text];
      const critique = session.lint().critique;
      if (typeof critique === "string" && critique.length > 0) {
        lines.push(critique);
      }
      if (outPaths.length === 0) {
        return [false, lines.join("\n"), []];
      }
      const part = typeof args.part === "string" ? args.part.trim() : "";
      const isScene = args.scene === true;
      const view =
        typeof args.view === "string" && args.view.trim().length > 0 ? args.view.trim() : "quad";
      const pngs = [];
      for (const [i, p] of outPaths.entries()) {
        try {
          const [msg, pngBytes] = await exportSinglePath(session, p, { part, isScene, size, view, target: targets[i] });
          lines.push(msg);
          if (pngBytes) pngs.push(pngBytes);
        } catch (exportErr) {
          const detail = exportErr instanceof Error ? exportErr.message : String(exportErr);
          const rev = session.syncStatus().rev;
          lines.push(`ERR: export '${p}' failed after eval succeeded (scene at r${rev}): ${detail}`);
          return [true, lines.join("\n"), []];
        }
      }
      const note = multiPartSingleExportNote(session, part, isScene);
      if (note) lines.push(note);
      return [false, lines.join("\n"), pngs];
    }
    if (name === "inspect") {
      if (typeof args?.topic === "string" && args.topic.trim().length > 0) {
        return [false, engine.specTopic(args.topic), []];
      }
      if (args?.lint === true) {
        return [false, session.lint().text, []];
      }
      if (typeof args?.part === "string" && args.part.trim().length > 0) {
        const partName = args.part.trim();
        const obsText = session.inspectPart(partName);
        const featText = session.features(partName).text;
        return [false, `${obsText}\n${featText}`, []];
      }
      const obs = session.inspect();
      return [false, obs.text, []];
    }
    if (name === "tx") {
      const action = typeof args?.action === "string" ? args.action : "";
      const tag = typeof args?.tag === "string" ? args.tag : "default";
      REPLAY.op = { tool: "tx", action, tag };
      const msg = session.tx(action, tag);
      return [false, msg, []];
    }
    if (name === "export") {
      const paths = collectExportPaths(args);
      const targets = paths.map(resolveOut);
      const size = renderSize(args);
      const part = typeof args.part === "string" ? args.part.trim() : "";
      const isScene = args.scene === true;
      const view =
        typeof args.view === "string" && args.view.trim().length > 0 ? args.view.trim() : "quad";
      const lines = [];
      const pngs = [];
      for (const [i, p] of paths.entries()) {
        const [msg, pngBytes] = await exportSinglePath(session, p, { part, isScene, size, view, target: targets[i] });
        lines.push(msg);
        if (pngBytes) pngs.push(pngBytes);
      }
      const note = multiPartSingleExportNote(session, part, isScene);
      if (note) lines.push(note);
      return [false, lines.join("\n"), pngs];
    }
    return [true, `ERR: unknown tool '${name}' (valid: eval, inspect, tx, export)`, []];
  } catch (err) {
    return [true, `ERR: ${err instanceof Error ? err.message : String(err)}`, []];
  }
}

async function appendJournal(logPath, recSeq, tool, args, session, isError, text, pngs, ms) {
  try {
    const parent = dirname(logPath);
    if (parent && parent !== ".") {
      await mkdir(parent, { recursive: true });
    }
    let sync = { rev: 0, stale_render: false, stale_export: false };
    try {
      sync = session.syncStatus();
    } catch {
      // Ignore if session trapped
    }
    const entry = {
      rec: `r${recSeq}`,
      tool,
      rev: sync.rev,
      ms: Math.round(ms * 100) / 100,
      ok: !isError,
      stale_render: sync.stale_render,
      stale_export: sync.stale_export,
      images: isError ? 0 : pngs.length,
      args,
      summary: String(text || "").split("\n")[0] || "",
      text,
    };
    await appendFile(logPath, JSON.stringify(entry) + "\n", "utf-8");
  } catch {
    // Non-fatal journal write failure
  }
}

/** Largest accepted request line; longer lines are skipped without being kept in memory. */
const MAX_FRAME = 16 << 20;
const TOO_LARGE = Symbol("too large");

async function* boundedLines(stream) {
  let parts = [];
  let size = 0;
  let dropping = false;
  for await (const chunk of stream) {
    let start = 0;
    for (;;) {
      const nl = chunk.indexOf(10, start);
      const piece = nl === -1 ? chunk.subarray(start) : chunk.subarray(start, nl);
      if (!dropping) {
        size += piece.length;
        if (size > MAX_FRAME) {
          dropping = true;
          parts = [];
        } else {
          parts.push(piece);
        }
      }
      if (nl === -1) break;
      if (dropping) yield TOO_LARGE;
      else yield Buffer.concat(parts).toString("utf8");
      parts = [];
      size = 0;
      dropping = false;
      start = nl + 1;
    }
  }
  if (!dropping && size > 0) yield Buffer.concat(parts).toString("utf8");
}

async function runServer(worker) {
  const logPath = parseLogPath(process.argv.slice(2), process.env.FORMA_MCP_LOG);
  let engine = await loadForma();
  const specPipe = engine.spec({ dialect: "pipe", gbnf: false });
  const tools = buildToolsSchema(specPipe);
  let session = engine.createSession();
  let recSeq = 0;

  const send = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");
  let buildInfo;
  try {
    buildInfo = engine.buildInfo();
  } catch {
    buildInfo = { commit: "unknown", kernel: "unknown (this forma.wasm has no build identity)" };
  }

  for await (const frame of boundedLines(process.stdin)) {
    if (frame === TOO_LARGE) {
      send({ jsonrpc: "2.0", id: null, error: { code: -32600, message: `request larger than ${MAX_FRAME} bytes; skipped` } });
      continue;
    }
    const line = frame;
    const trimmed = line.trim();
    if (!trimmed) continue;

    let req;
    try {
      req = JSON.parse(trimmed);
    } catch (err) {
      send({
        jsonrpc: "2.0",
        id: null,
        error: { code: -32700, message: `parse error: ${err.message}` },
      });
      continue;
    }

    if (!req || typeof req !== "object" || Array.isArray(req)) continue;
    if (req.id === undefined) continue;
    const { id, method } = req;

    if (worker && method === "solida/replay") {
      const ops = Array.isArray(req.params?.ops) ? req.params.ops : [];
      for (const op of ops) {
        try {
          if (op?.tool === "eval") {
            await preloadLocalAssets(session, op.code);
            session.eval(op.code, { strict: op.strict !== false });
          } else if (op?.tool === "tx") {
            session.tx(op.action, op.tag);
          }
        } catch {
          // The original call failed the same way; its effect (none) is reproduced.
        }
      }
      send({ jsonrpc: "2.0", id, result: { replayed: ops.length, rev: session.syncStatus().rev } });
    } else if (method === "initialize") {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: "2024-11-05",
          capabilities: { tools: {} },
          serverInfo: {
            name: "forma-mcp",
            version: VERSION,
            solida: { commit: buildInfo.commit, kernel: buildInfo.kernel, entry: "node + wasm", isolated_calls: false },
          },
        },
      });
    } else if (method === "ping") {
      send({ jsonrpc: "2.0", id, result: {} });
    } else if (method === "tools/list") {
      send({ jsonrpc: "2.0", id, result: { tools } });
    } else if (method === "tools/call") {
      const name = req.params?.name ?? "";
      const args = req.params?.arguments ?? {};
      recSeq += 1;
      const t0 = performance.now();
      const [isError, text, pngs, replayOp] = await handleToolCall(engine, session, name, args);
      if (engine._trapped) {
        engine = await loadForma(undefined, { fresh: true });
        session = engine.createSession();
      }
      if (logPath) {
        await appendJournal(
          logPath,
          recSeq,
          name,
          args,
          session,
          isError,
          text,
          pngs,
          performance.now() - t0
        );
      }
      const content = [{ type: "text", text }];
      if (!isError && Array.isArray(pngs)) {
        for (const pngBytes of pngs) {
          if (pngBytes instanceof Uint8Array && pngBytes.length > 0) {
            content.push({
              type: "image",
              data: Buffer.from(pngBytes).toString("base64"),
              mimeType: "image/png",
            });
          }
        }
      }
      const resp = { jsonrpc: "2.0", id, result: { content, isError } };
      if (worker) resp._replay = replayOp ?? null;
      send(resp);
    } else {
      send({
        jsonrpc: "2.0",
        id,
        error: { code: -32601, message: `method not found: ${method}` },
      });
    }
  }
  session.free();
}

/**
 * Isolated execution for tool calls (same design as the native server's supervisor.rs).
 *
 * The process the client starts is a supervisor: it owns the JSON-RPC connection and runs every
 * tool call in a worker process (this script with `--worker`) that holds the WASM engine and the
 * scene. That lets a call be stopped for real:
 * - cancel (`notifications/cancelled` for the running call): the worker is killed at once and no
 *   response is sent for that request (MCP spec); a cancel for a queued request drops it;
 * - time budget (`--call-timeout-ms`, default 120000; 0 = none): the worker is killed and the
 *   call answered with an error;
 * - memory budget (`--mem-limit-mb`, default 4096; 0 = none): the worker's resident memory is
 *   sampled every 100 ms while a call runs; growth beyond the budget kills the worker and the
 *   call is answered with an error. (The native server caps the heap itself instead.)
 * The kill is awaited before anything else happens, so a stopped call leaves no background
 * computation and cannot write a file later; temporary export files it left are removed. The
 * scene is rebuilt in a fresh worker by replaying every earlier scene-changing call (eval
 * scripts, tx actions; no file output).
 */
const MAX_PENDING = 64;

function argValue(argv, name) {
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === name) return argv[i + 1];
    if (argv[i].startsWith(`${name}=`)) return argv[i].slice(name.length + 1);
  }
  return undefined;
}

function wholeNumber(argv, name, dflt) {
  const v = argValue(argv, name);
  if (v === undefined) return dflt;
  if (!/^\d+$/.test(String(v).trim())) {
    process.stderr.write(`forma-mcp: ${name} needs a whole number, got '${v}'\n`);
    process.exit(2);
  }
  return Number(v);
}

class Channel {
  constructor() {
    this.items = [];
    this.waiter = null;
  }
  push(ev) {
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      w(ev);
    } else this.items.push(ev);
  }
  /** Next event, or null after `ms` milliseconds (ms = null waits for ever). */
  next(ms) {
    if (this.items.length) return Promise.resolve(this.items.shift());
    return new Promise((res) => {
      let timer = null;
      this.waiter = (ev) => {
        if (timer) clearTimeout(timer);
        res(ev);
      };
      if (ms != null) {
        timer = setTimeout(() => {
          this.waiter = null;
          res(null);
        }, Math.max(0, ms));
      }
    });
  }
}

function rssBytes(pid) {
  try {
    const m = /VmRSS:\s+(\d+)\s+kB/.exec(readFileSync(`/proc/${pid}/status`, "utf8"));
    if (m) return Promise.resolve(Number(m[1]) * 1024);
  } catch {
    // no /proc (macOS): ask ps
  }
  return new Promise((res) => {
    execFile("ps", ["-o", "rss=", "-p", String(pid)], (err, out) => res(err ? null : Number(String(out).trim()) * 1024));
  });
}

async function runSupervisor(argv) {
  const timeoutMs = wholeNumber(argv, "--call-timeout-ms", 120000);
  const memMb = wholeNumber(argv, "--mem-limit-mb", 4096);
  const workerArgs = [];
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === "--call-timeout-ms" || argv[i] === "--mem-limit-mb") i += 1;
    else if (!argv[i].startsWith("--call-timeout-ms=") && !argv[i].startsWith("--mem-limit-mb=")) workerArgs.push(argv[i]);
  }
  workerArgs.push("--root", SANDBOX.root, "--worker");
  const script = fileURLToPath(import.meta.url);
  const ch = new Channel();
  const send = (obj) => process.stdout.write(JSON.stringify(obj) + "\n");
  const toolError = (id, text) => ({ jsonrpc: "2.0", id, result: { content: [{ type: "text", text }], isError: true } });
  let gen = 0;
  let w = null;
  const journal = [];
  const pending = [];
  let clientClosed = false;

  const spawnWorker = () => {
    gen += 1;
    const g = gen;
    const child = spawn(process.execPath, [script, ...workerArgs], { stdio: ["pipe", "pipe", "inherit"] });
    const exited = new Promise((res) => child.once("exit", (code, signal) => res({ code, signal })));
    let buf = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (d) => {
      buf += d;
      let nl;
      while ((nl = buf.indexOf("\n")) !== -1) {
        ch.push({ type: "out", gen: g, line: buf.slice(0, nl) });
        buf = buf.slice(nl + 1);
      }
    });
    exited.then(() => ch.push({ type: "exit", gen: g }));
    child.stdin.on("error", () => {});
    w = { gen: g, child, pid: child.pid, exited, memHit: false };
  };

  const killWorker = async () => {
    try {
      w.child.kill("SIGKILL");
    } catch {
      // already gone
    }
    await w.exited;
  };

  const parse = (frame) => {
    if (frame === TOO_LARGE) {
      send({ jsonrpc: "2.0", id: null, error: { code: -32600, message: `request larger than ${MAX_FRAME} bytes; skipped` } });
      return null;
    }
    const t = frame.trim();
    if (!t) return null;
    try {
      const v = JSON.parse(t);
      return v && typeof v === "object" && !Array.isArray(v) ? v : null;
    } catch (err) {
      send({ jsonrpc: "2.0", id: null, error: { code: -32700, message: `parse error: ${err.message}` } });
      return null;
    }
  };
  const cancelledId = (req) => (req.method === "notifications/cancelled" ? req.params?.requestId : undefined);

  /** A client message during a call: returns true if it cancels `runningId`. */
  const onClient = (ev, runningId) => {
    if (ev.eof) {
      clientClosed = true;
      return false;
    }
    const req = parse(ev.frame);
    if (!req) return false;
    const cid = cancelledId(req);
    if (cid !== undefined) {
      if (runningId !== undefined && cid === runningId) return true;
      const i = pending.findIndex((p) => p.id === cid);
      if (i >= 0) pending.splice(i, 1);
      return false;
    }
    if (req.id === undefined) return false;
    if (req.method === "ping") send({ jsonrpc: "2.0", id: req.id, result: {} });
    else if (pending.length >= MAX_PENDING) send({ jsonrpc: "2.0", id: req.id, error: { code: -32000, message: `server busy: more than ${MAX_PENDING} requests waiting` } });
    else pending.push(req);
    return false;
  };

  const removeTemps = (req, pid) => {
    const args = req.params?.arguments ?? {};
    let paths = [];
    try {
      paths = req.params?.name === "eval" ? collectEvalOutPaths(args) : req.params?.name === "export" ? collectExportPaths(args) : [];
    } catch {
      paths = [];
    }
    const mark = `.solida-tmp-${pid}-`;
    for (const p of paths) {
      try {
        const dir = dirname(resolveOut(p));
        for (const n of readdirSync(dir)) if (n.includes(mark)) rmSync(join(dir, n), { force: true });
      } catch {
        // path refused or directory missing: nothing was written there
      }
    }
  };

  const replay = async () => {
    const id = "solida-replay";
    w.child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method: "solida/replay", params: { ops: journal } }) + "\n");
    const deadline = timeoutMs > 0 ? Date.now() + timeoutMs * (journal.length + 1) : null;
    for (;;) {
      const ev = await ch.next(deadline == null ? null : deadline - Date.now());
      if (ev == null) throw new Error("replay took longer than its time budget");
      if (ev.type === "out" && ev.gen === w.gen) {
        let v;
        try {
          v = JSON.parse(ev.line);
        } catch {
          continue;
        }
        if (v.id === id) {
          if (v.error) throw new Error(v.error.message);
          return;
        }
      } else if (ev.type === "exit" && ev.gen === w.gen) throw new Error("worker stopped during replay");
      else if (ev.type === "client") onClient(ev, undefined);
    }
  };

  /** Start a fresh worker with the scene rebuilt; returns a note if it could not be restored. */
  const restart = async () => {
    await killWorker();
    spawnWorker();
    if (!journal.length) return null;
    try {
      await replay();
      return null;
    } catch (err) {
      process.stderr.write(`forma-mcp: scene replay failed (${err.message}); starting with an empty scene\n`);
      journal.length = 0;
      await killWorker();
      spawnWorker();
      return "the scene could not be restored and was reset";
    }
  };
  const suffix = (note) => (note ? ` (NOTE: ${note})` : "");

  const runCall = async (req) => {
    const { id } = req;
    w.child.stdin.write(JSON.stringify(req) + "\n");
    const deadline = timeoutMs > 0 ? Date.now() + timeoutMs : null;
    let base = memMb > 0 ? await rssBytes(w.pid) : null;
    let poll = null;
    if (memMb > 0 && base != null) {
      const pid = w.pid;
      const me = w;
      poll = setInterval(async () => {
        const r = await rssBytes(pid);
        if (r != null && r - base > memMb * 1048576 && w === me && !me.memHit) {
          me.memHit = true;
          try {
            me.child.kill("SIGKILL");
          } catch {
            // already gone
          }
        }
      }, 100);
    }
    const stop = async () => {
      const pid = w.pid;
      await killWorker();
      removeTemps(req, pid);
      return restart();
    };
    try {
      for (;;) {
        const ev = await ch.next(deadline == null ? null : deadline - Date.now());
        if (ev == null) {
          const note = await stop();
          send(toolError(id, `ERR: tool call exceeded its time budget (${timeoutMs / 1000} s, --call-timeout-ms) and was stopped; no output was written and the scene is as before the call${suffix(note)}`));
          return;
        }
        if (ev.type === "out" && ev.gen === w.gen) {
          let v;
          try {
            v = JSON.parse(ev.line);
          } catch {
            continue;
          }
          if (v.id !== id) continue;
          if (v._replay) journal.push(v._replay);
          delete v._replay;
          send(v);
          return;
        }
        if (ev.type === "exit" && ev.gen === w.gen) {
          const mem = w.memHit;
          const how = await w.exited;
          const note = await stop();
          const msg = mem
            ? `ERR: tool call exceeded the memory budget (${memMb} MiB, --mem-limit-mb) and was stopped; no output was written and the scene is as before the call`
            : `ERR: the engine process stopped unexpectedly (${how.signal ?? `exit ${how.code}`}); the scene is as before the call`;
          send(toolError(id, msg + suffix(note)));
          return;
        }
        if (ev.type === "client" && onClient(ev, id)) {
          await stop();
          return; // cancelled: no response, as the MCP spec asks
        }
      }
    } finally {
      if (poll) clearInterval(poll);
    }
  };

  const handle = async (req) => {
    if (req.id === undefined) return;
    const { id, method } = req;
    if (method === "initialize") {
      let buildInfo;
      try {
        buildInfo = (await loadForma()).buildInfo();
      } catch {
        buildInfo = { commit: "unknown", kernel: "unknown (this forma.wasm has no build identity)" };
      }
      send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: "2024-11-05",
          capabilities: { tools: {} },
          serverInfo: { name: "forma-mcp", version: VERSION, solida: { commit: buildInfo.commit, kernel: buildInfo.kernel, entry: "node + wasm", isolated_calls: true } },
        },
      });
    } else if (method === "ping") send({ jsonrpc: "2.0", id, result: {} });
    else if (method === "tools/list") {
      const engine = await loadForma();
      send({ jsonrpc: "2.0", id, result: { tools: buildToolsSchema(engine.spec({ dialect: "pipe", gbnf: false })) } });
    } else if (method === "tools/call") await runCall(req);
    else send({ jsonrpc: "2.0", id, error: { code: -32601, message: `method not found: ${method}` } });
  };

  (async () => {
    for await (const frame of boundedLines(process.stdin)) ch.push({ type: "client", frame });
    ch.push({ type: "client", eof: true });
  })();
  spawnWorker();
  for (;;) {
    if (pending.length) {
      await handle(pending.shift());
      continue;
    }
    if (clientClosed) break;
    const ev = await ch.next(null);
    if (ev.type === "client") {
      if (ev.eof) break;
      const req = parse(ev.frame);
      if (req && cancelledId(req) === undefined) await handle(req);
    } else if (ev.type === "exit" && ev.gen === w.gen) {
      await restart(); // the worker died while idle: start a new one with the same scene
    }
  }
  await killWorker();
}

const ENTRY_ARGS = process.argv.slice(2);
(ENTRY_ARGS.includes("--worker") ? runServer(true) : runSupervisor(ENTRY_ARGS)).catch((err) => {
  process.stderr.write(`ERR: ${err instanceof Error ? err.message : String(err)}\n`);
  process.exit(1);
});
