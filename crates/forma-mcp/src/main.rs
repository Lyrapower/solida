//! forma-mcp: Compact stdio JSON-RPC 2.0 MCP server (~1,000 o200k tokens across 4 tools).
//!
//! Tools:
//!   1. `eval`    — Execute transactional Forma-Pipe code; returns compact state & spatial diff
//!   2. `inspect` — Return scene invariants/tags or a domain topic spec without mutating state
//!   3. `tx`      — Copy-on-write snapshot control (`checkpoint`, `rollback`, `undo`, `reset`)
//!   4. `export`  — Export `.glb`, `.step`, `.3mf`, `.stl`, `.obj`, `.svg`, `.blend` (via Blender bridge), or 4-view `.png`

mod budget;
mod supervisor;

#[global_allocator]
static ALLOC: budget::Budget = budget::Budget;

use forma_core::{Scene, SceneError};
use forma_lang::{eval_script, spec_topic, Dialect, SPEC_PIPE};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

struct ToolCallResult {
    is_error: bool,
    text: String,
    png_blocks: Vec<Vec<u8>>,
    /// How to redo this call's effect on the scene in a fresh worker (no file output), if it
    /// had one. Kept by the supervisor; never sent to the client.
    replay: Option<Value>,
}

impl ToolCallResult {
    fn ok(text: impl Into<String>) -> Self {
        Self {
            is_error: false,
            text: text.into(),
            png_blocks: Vec::new(),
            replay: None,
        }
    }

    fn ok_with_pngs(text: impl Into<String>, png_blocks: Vec<Vec<u8>>) -> Self {
        Self {
            is_error: false,
            text: text.into(),
            png_blocks,
            replay: None,
        }
    }

    fn err(text: impl Into<String>) -> Self {
        Self {
            is_error: true,
            text: text.into(),
            png_blocks: Vec::new(),
            replay: None,
        }
    }

    fn with_replay(mut self, op: Value) -> Self {
        self.replay = Some(op);
        self
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn tools_schema() -> Value {
    json!([
        {
            "name": "eval",
            "description": format!("Run Forma-Pipe (strict=true default auto-rolls back; auto-lints; out[] exports + inline PNG).\n{SPEC_PIPE}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "code": { "type": "string" },
                    "strict": { "type": "boolean" },
                    "out": { "type": "array", "items": { "type": "string" }, "description": "Export/render paths (.png returns inline)." },
                    "part": { "type": "string" },
                    "scene": { "type": "boolean", "description": "All parts." },
                    "size": { "type": "integer" },
                    "view": { "type": "string", "enum": ["quad", "front", "back", "right", "left", "top", "iso"] }
                },
                "required": ["code"]
            }
        },
        {
            "name": "inspect",
            "description": "Scene invariants, single-part features, full lint/contacts, or topic spec.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "topic": {
                        "type": "string",
                        "enum": ["deform", "curves", "uv", "remesh", "scene"],
                        "description": "Spec topic."
                    },
                    "part": { "type": "string" },
                    "lint": { "type": "boolean" }
                }
            }
        },
        {
            "name": "tx",
            "description": "CoW snapshot (eval strict=true already auto-rolls back errors).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["checkpoint", "rollback", "undo", "reset"] },
                    "tag": { "type": "string" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "export",
            "description": "Export .glb/.step/.3mf/.stl/.obj/.svg/.blend/.png (PNGs return inline).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "paths": { "type": "array", "items": { "type": "string" } },
                    "part": { "type": "string" },
                    "scene": { "type": "boolean", "description": "All parts." },
                    "size": { "type": "integer", "description": "PNG px." },
                    "view": { "type": "string", "description": "quad|front|back|right|left|top|iso" }
                }
            }
        }
    ])
}

fn collect_eval_out_paths(args: &Value) -> Result<Vec<String>, String> {
    let Some(val) = args.get("out") else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err("ERR: 'out' path must be non-empty".to_string());
        }
        out.push(trimmed.to_string());
        return Ok(out);
    }
    let Some(arr) = val.as_array() else {
        return Err("ERR: 'out' must be a path string or array of path strings".to_string());
    };
    for item in arr {
        let s = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "ERR: every entry in 'out' must be a non-empty string".to_string())?;
        if !out.iter().any(|existing| existing == s) {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

fn collect_export_paths(args: &Value) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = args.get("path") {
        let s = p
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "ERR: 'path' must be a non-empty string".to_string())?;
        out.push(s.to_string());
    }
    if let Some(arr) = args.get("paths") {
        let items = arr
            .as_array()
            .ok_or_else(|| "ERR: 'paths' must be an array of non-empty strings".to_string())?;
        for item in items {
            let s = item
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "ERR: every entry in 'paths' must be a non-empty string".to_string())?;
            if !out.iter().any(|existing| existing == s) {
                out.push(s.to_string());
            }
        }
    }
    if out.is_empty() {
        return Err("ERR: missing 'path' or non-empty 'paths'".to_string());
    }
    Ok(out)
}

/// Where the server may read and write files. In normal operation `root` is the canonical server
/// root (`--root DIR`, `FORMA_MCP_ROOT`, or the working directory at start-up): every export path
/// and every script `load()` must resolve inside it, through no symlink that leaves it, and no
/// export may write through a symlink. `root: None` (unit tests only) means unconfined.
#[derive(Clone, Debug)]
struct Sandbox {
    root: Option<PathBuf>,
    allow_import: bool,
}

impl Sandbox {
    #[cfg(test)]
    fn unconfined() -> Self {
        Sandbox { root: None, allow_import: true }
    }

    fn new_scene(&self) -> Scene {
        let mut s = Scene::new();
        s.allow_fs_import = self.allow_import;
        s.fs_import_root = self.root.clone();
        s
    }

    /// Resolve an export path inside the root. Checked before anything is written: no `..`, no
    /// absolute path outside the root, no existing ancestor that resolves outside it (symlinked
    /// directory), no symlink or directory at the final name.
    fn resolve(&self, p: &str) -> Result<PathBuf, String> {
        if p.contains('\0') {
            return Err(format!("ERR: path '{}' contains a NUL byte", p.escape_debug()));
        }
        let given = Path::new(p);
        let Some(root) = &self.root else {
            return Ok(given.to_path_buf());
        };
        if given.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err(format!("ERR: path '{p}' contains '..'; outputs must stay inside the server root"));
        }
        let joined = if given.is_absolute() { given.to_path_buf() } else { root.join(given) };
        let Some(name) = joined.file_name().map(|n| n.to_os_string()) else {
            return Err(format!("ERR: path '{p}' names no file"));
        };
        // Resolve the deepest existing ancestor (following symlinks, so /var and /private/var
        // on macOS are the same place) and require it inside the root; the not-yet-existing rest
        // of the path is appended to that canonical prefix.
        let parent = joined.parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
        let mut anc = parent;
        let mut rest: Vec<std::ffi::OsString> = Vec::new();
        while !anc.exists() {
            match (anc.file_name().map(|n| n.to_os_string()), anc.parent()) {
                (Some(n), Some(up)) => {
                    rest.push(n);
                    anc = up.to_path_buf();
                }
                _ => break,
            }
        }
        let canon = std::fs::canonicalize(&anc).map_err(|e| format!("ERR: cannot resolve '{}': {e}", anc.display()))?;
        if !canon.starts_with(root) {
            return Err(format!("ERR: path '{p}' is outside the server root '{}'", root.display()));
        }
        let mut full = canon;
        for n in rest.into_iter().rev() {
            full.push(n);
        }
        full.push(name);
        if let Ok(meta) = std::fs::symlink_metadata(&full) {
            if meta.file_type().is_symlink() {
                return Err(format!("ERR: refusing to write '{p}': it is a symlink"));
            }
            if meta.is_dir() {
                return Err(format!("ERR: refusing to write '{p}': it is a directory"));
            }
        }
        Ok(full)
    }

    /// Create the missing parent directories of an already resolved path, then check again that
    /// the parent resolves inside the root.
    fn prepare_parent(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| format!("ERR: {e}"))?;
            if let Some(root) = &self.root {
                let canon = std::fs::canonicalize(parent).map_err(|e| format!("ERR: {e}"))?;
                if !canon.starts_with(root) {
                    return Err(format!("ERR: '{}' resolves outside the server root", parent.display()));
                }
            }
        }
        Ok(())
    }
}

/// Largest accepted render size (pixels per side).
const MAX_RENDER_SIZE: u64 = 4096;

fn render_size(args: &Value) -> Result<usize, String> {
    match args.get("size") {
        None | Some(Value::Null) => Ok(512),
        Some(v) => match v.as_u64() {
            Some(n) if (16..=MAX_RENDER_SIZE).contains(&n) => Ok(n as usize),
            _ => Err(format!("ERR: 'size' must be an integer from 16 to {MAX_RENDER_SIZE}")),
        },
    }
}

/// Write one output: render or export to a temporary file next to the target, then rename it over
/// the target. A rename replaces a name; it never writes through a symlink, and a failed export
/// leaves no partial file behind.
#[expect(clippy::too_many_arguments, reason = "one call site per tool; the options are plain values")]
fn export_single_path(
    sb: &Sandbox,
    scene: &mut Scene,
    p: &str,
    target: &Path,
    part: Option<&str>,
    is_scene: bool,
    size: usize,
    view: &str,
) -> Result<(String, Option<Vec<u8>>), String> {
    sb.prepare_parent(target)?;
    let ext_of_target = target.extension().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let tmp = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stem = target.file_name().and_then(|s| s.to_str()).unwrap_or("out");
        let name = format!(".{stem}.solida-tmp-{}-{n}.{ext_of_target}", std::process::id());
        target.with_file_name(name)
    };
    let res = export_to(scene, p, &tmp, part, is_scene, size, view);
    match res {
        Ok(ok) => match std::fs::rename(&tmp, target) {
            Ok(()) => Ok(ok),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(format!("ERR: cannot move output into place: {e}"))
            }
        },
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn export_to(
    scene: &mut Scene,
    p: &str,
    path: &Path,
    part: Option<&str>,
    is_scene: bool,
    size: usize,
    view: &str,
) -> Result<(String, Option<Vec<u8>>), String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    if is_scene {
        if ext == "png" {
            let t0 = Instant::now();
            let bytes = scene
                .render_preview_scene_view_bytes(size, view)
                .and_then(|bytes| {
                    std::fs::write(path, &bytes)
                        .map(|()| bytes)
                        .map_err(|e| SceneError::OpFailed(e.to_string()))
                })
                .map_err(|e| format!("ERR: {e}"))?;
            scene.mark_rendered();
            let msg = format!(
                "OK rendered {size}x{size} scene {view} preview '{p}' (parts={}) [{:.2}ms]",
                scene.part_names().len(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
            Ok((msg, Some(bytes)))
        } else if ext == "svg" {
            let t0 = Instant::now();
            scene
                .export_blueprint_svg_scene(path)
                .map_err(|e| format!("ERR: {e}"))?;
            scene.mark_exported();
            let msg = format!(
                "OK drew scene engineering blueprint '{p}' (parts={}) [{:.2}ms]",
                scene.part_names().len(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
            Ok((msg, None))
        } else {
            let byte_len = scene
                .export_scene_path(path)
                .map_err(|e| format!("ERR: {e}"))?;
            scene.mark_exported();
            let msg = format!(
                "OK exported multi-node scene '{p}' ({byte_len} bytes, parts={})",
                scene.part_names().len()
            );
            Ok((msg, None))
        }
    } else if ext == "png" {
        let t0 = Instant::now();
        let bytes = scene
            .render_preview_view_bytes(part, size, view)
            .and_then(|bytes| {
                std::fs::write(path, &bytes)
                    .map(|()| bytes)
                    .map_err(|e| SceneError::OpFailed(e.to_string()))
            })
            .map_err(|e| format!("ERR: {e}"))?;
        scene.mark_rendered();
        let msg = format!(
            "OK rendered {size}x{size} {view} preview '{p}' [{:.2}ms]",
            t0.elapsed().as_secs_f64() * 1000.0
        );
        Ok((msg, Some(bytes)))
    } else if ext == "svg" {
        let t0 = Instant::now();
        scene
            .export_blueprint_svg(path, part)
            .map_err(|e| format!("ERR: {e}"))?;
        scene.mark_exported();
        let msg = format!(
            "OK drew engineering blueprint '{p}' [{:.2}ms]",
            t0.elapsed().as_secs_f64() * 1000.0
        );
        Ok((msg, None))
    } else {
        let inv = scene.export(path, part).map_err(|e| format!("ERR: {e}"))?;
        scene.mark_exported();
        let msg = format!(
            "OK exported '{p}' V={} F={} WT={} NM={} vol={:.3}",
            inv.verts,
            inv.faces,
            if inv.watertight { "ok" } else { "BAD" },
            inv.non_manifold_edges,
            inv.volume
        );
        Ok((msg, None))
    }
}

fn multi_part_single_export_note(scene: &Scene, part: Option<&str>, is_scene: bool) -> Option<String> {
    if is_scene || part.is_some() {
        return None;
    }
    let count = scene.part_names().len();
    if count <= 1 {
        return None;
    }
    let last = scene.last_part_name().unwrap_or("last");
    Some(format!(
        "NOTE: exported last part '{last}' only (parts={count}); pass scene=true for all parts"
    ))
}

#[cfg(test)]
fn handle_tool_call(scene: &mut Scene, name: &str, args: &Value) -> ToolCallResult {
    handle_tool_call_in(&Sandbox::unconfined(), scene, name, args)
}

fn handle_tool_call_in(sb: &Sandbox, scene: &mut Scene, name: &str, args: &Value) -> ToolCallResult {
    match name {
        "eval" => {
            let Some(code) = args.get("code").and_then(|v| v.as_str()) else {
                return ToolCallResult::err("ERR: missing 'code' string");
            };
            let out_paths = match collect_eval_out_paths(args) {
                Ok(p) => p,
                Err(e) => return ToolCallResult::err(e),
            };
            // Every output path (and the render size) is checked before the script runs, so a
            // bad path leaves neither files nor a changed scene behind.
            let targets: Vec<PathBuf> = match out_paths.iter().map(|p| sb.resolve(p)).collect() {
                Ok(t) => t,
                Err(e) => return ToolCallResult::err(e),
            };
            let size = match render_size(args) {
                Ok(n) => n,
                Err(e) => return ToolCallResult::err(e),
            };
            let strict = args.get("strict").and_then(|v| v.as_bool()).unwrap_or(true);
            let replay = json!({ "tool": "eval", "code": code, "strict": strict });
            scene.strict_manifold = strict;
            let mut after_eval = || -> ToolCallResult {
                let obs = match eval_script(scene, Dialect::Pipe, code) {
                    Ok(obs) => obs,
                    Err(e) => return ToolCallResult::err(format!("ERR: {e}")),
                };
                let mut lines = vec![obs.text];
                if let Some(crit) = scene.lint(forma_core::LintOptions::default()).critique_text() {
                    lines.push(crit);
                }
                if out_paths.is_empty() {
                    return ToolCallResult::ok(lines.join("\n"));
                }
                let part = args
                    .get("part")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let is_scene = args.get("scene").and_then(|v| v.as_bool()).unwrap_or(false);
                let view = args
                    .get("view")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("quad");
                let mut pngs = Vec::new();
                for (p, target) in out_paths.iter().zip(&targets) {
                    match export_single_path(sb, scene, p, target, part, is_scene, size, view) {
                        Ok((msg, maybe_png)) => {
                            lines.push(msg);
                            if let Some(bytes) = maybe_png {
                                pngs.push(bytes);
                            }
                        }
                        Err(e) => {
                            let detail = e.strip_prefix("ERR: ").unwrap_or(&e);
                            lines.push(format!(
                                "ERR: export '{p}' failed after eval succeeded (scene at r{}): {detail}",
                                scene.revision()
                            ));
                            return ToolCallResult::err(lines.join("\n"));
                        }
                    }
                }
                if let Some(note) = multi_part_single_export_note(scene, part, is_scene) {
                    lines.push(note);
                }
                ToolCallResult::ok_with_pngs(lines.join("\n"), pngs)
            };
            after_eval().with_replay(replay)
        }
        "inspect" => {
            if let Some(topic) = args
                .get("topic")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                match spec_topic(topic) {
                    Ok(s) => ToolCallResult::ok(s),
                    Err(e) => ToolCallResult::err(format!("ERR: {e}")),
                }
            } else if args.get("lint").and_then(|v| v.as_bool()).unwrap_or(false) {
                let rep = scene.lint(forma_core::LintOptions::default());
                ToolCallResult::ok(rep.full_text())
            } else if let Some(part) = args
                .get("part")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                match scene.observe_part(part) {
                    Ok(mut text) => {
                        if let Ok((name, feats)) = scene.features(Some(part)) {
                            text.push('\n');
                            text.push_str(&feats.summary(name, scene.unit));
                        }
                        ToolCallResult::ok(text)
                    }
                    Err(e) => ToolCallResult::err(format!("ERR: {e}")),
                }
            } else {
                let mut text = scene.observe(0.0, None).text;
                if !text.contains("\nsync: ") {
                    if let Some(sync) = scene.sync_status(false) {
                        text.push('\n');
                        text.push_str(&sync);
                    }
                }
                ToolCallResult::ok(text)
            }
        }
        "tx" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let tag = args.get("tag").and_then(|v| v.as_str()).unwrap_or("default");
            let res: Result<String, String> = match action {
                "checkpoint" => {
                    scene.checkpoint(tag);
                    Ok(format!(
                        "OK checkpoint '{tag}' saved (parts={}, rev=r{})",
                        scene.part_names().len(),
                        scene.revision()
                    ))
                }
                "rollback" => scene
                    .rollback(tag)
                    .map(|_| format!("OK rolled back to '{tag}'\n{}", scene.observe(0.0, None).text))
                    .map_err(|e| e.to_string()),
                "undo" => scene
                    .undo()
                    .map(|_| format!("OK undo\n{}", scene.observe(0.0, None).text))
                    .map_err(|e| e.to_string()),
                "reset" => {
                    *scene = sb.new_scene();
                    Ok("OK scene reset".into())
                }
                _ => Err(format!(
                    "unknown tx action '{action}' (valid: checkpoint, rollback, undo, reset)"
                )),
            };
            let r = match res {
                Ok(msg) => ToolCallResult::ok(msg),
                Err(e) => ToolCallResult::err(format!("ERR: {e}")),
            };
            r.with_replay(json!({ "tool": "tx", "args": args }))
        }
        "export" => {
            let paths = match collect_export_paths(args) {
                Ok(p) => p,
                Err(e) => return ToolCallResult::err(e),
            };
            let targets: Vec<PathBuf> = match paths.iter().map(|p| sb.resolve(p)).collect() {
                Ok(t) => t,
                Err(e) => return ToolCallResult::err(e),
            };
            let size = match render_size(args) {
                Ok(n) => n,
                Err(e) => return ToolCallResult::err(e),
            };
            let part = args
                .get("part")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let is_scene = args.get("scene").and_then(|v| v.as_bool()).unwrap_or(false);
            let view = args
                .get("view")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("quad");

            let mut messages = Vec::with_capacity(paths.len() + 1);
            let mut pngs = Vec::new();
            for (p, target) in paths.iter().zip(&targets) {
                match export_single_path(sb, scene, p, target, part, is_scene, size, view) {
                    Ok((msg, maybe_png)) => {
                        messages.push(msg);
                        if let Some(bytes) = maybe_png {
                            pngs.push(bytes);
                        }
                    }
                    Err(e) => return ToolCallResult::err(e),
                }
            }
            if let Some(note) = multi_part_single_export_note(scene, part, is_scene) {
                messages.push(note);
            }
            ToolCallResult::ok_with_pngs(messages.join("\n"), pngs)
        }
        other => ToolCallResult::err(format!(
            "ERR: unknown tool '{other}' (valid: eval, inspect, tx, export)"
        )),
    }
}

fn tool_call_content(res: ToolCallResult) -> (Vec<Value>, bool) {
    let mut content = vec![json!({ "type": "text", "text": res.text })];
    if !res.is_error {
        for bytes in res.png_blocks {
            if !bytes.is_empty() {
                content.push(json!({
                    "type": "image",
                    "data": base64_encode(&bytes),
                    "mimeType": "image/png"
                }));
            }
        }
    }
    (content, res.is_error)
}

fn parse_log_path_from<I, S>(args: I, env_log: Option<String>) -> Option<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        if s == "--log" {
            if let Some(val) = iter.next() {
                let trimmed = val.as_ref().trim();
                if !trimmed.is_empty() {
                    return Some(PathBuf::from(trimmed));
                }
            }
        } else if let Some(rest) = s.strip_prefix("--log=") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed));
            }
        }
    }
    env_log
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn append_journal_record(
    log_path: &Path,
    rec_seq: u64,
    tool: &str,
    args: &Value,
    scene: &Scene,
    res: &ToolCallResult,
    elapsed_ms: f64,
) {
    if let Some(parent) = log_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    let summary = res.text.lines().next().unwrap_or("");
    let entry = json!({
        "rec": format!("r{rec_seq}"),
        "tool": tool,
        "rev": scene.revision(),
        "ms": (elapsed_ms * 100.0).round() / 100.0,
        "ok": !res.is_error,
        "stale_render": scene.is_stale_since_render(),
        "stale_export": scene.is_stale_since_export(),
        "images": if res.is_error { 0 } else { res.png_blocks.len() },
        "args": args,
        "summary": summary,
        "text": res.text,
    });
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = writeln!(file, "{entry}");
    }
}

fn write_line(out: &io::Stdout, payload: &Value) -> bool {
    let mut lock = io::BufWriter::new(out.lock());
    writeln!(lock, "{payload}").is_ok() && lock.flush().is_ok()
}

/// Largest accepted request line (bytes). Longer lines are skipped with a JSON-RPC error, without
/// being held in memory.
const MAX_FRAME: usize = 16 << 20;

enum Frame {
    Line(String),
    TooLarge,
    Eof,
}

fn read_frame(stdin: &io::Stdin) -> Frame {
    use std::io::{BufRead, Read};
    let mut lock = stdin.lock();
    let mut buf = Vec::new();
    match (&mut lock).take(MAX_FRAME as u64 + 1).read_until(b'\n', &mut buf) {
        Ok(0) => return Frame::Eof,
        Ok(_) => {}
        Err(_) => return Frame::Eof,
    }
    if buf.len() > MAX_FRAME && buf.last() != Some(&b'\n') {
        // Drain the rest of the oversized line in bounded chunks.
        loop {
            let mut sink = Vec::new();
            match (&mut lock).take(1 << 20).read_until(b'\n', &mut sink) {
                Ok(0) | Err(_) => return Frame::TooLarge,
                Ok(_) if sink.last() == Some(&b'\n') => return Frame::TooLarge,
                Ok(_) => {}
            }
        }
    }
    match String::from_utf8(buf) {
        Ok(s) => Frame::Line(s),
        Err(_) => Frame::Line(String::from("\u{FFFD}")), // invalid UTF-8: answered as a parse error
    }
}

fn sandbox_from(args: &[String], env_root: Option<String>) -> Result<Sandbox, String> {
    let mut root: Option<String> = env_root.filter(|s| !s.trim().is_empty());
    let mut allow_import = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                root = args.get(i + 1).cloned();
                i += 1;
            }
            s if s.starts_with("--root=") => root = Some(s["--root=".len()..].to_string()),
            "--no-fs" => allow_import = false,
            _ => {}
        }
        i += 1;
    }
    let dir = match root {
        Some(r) => PathBuf::from(r),
        None => std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?,
    };
    let canon = std::fs::canonicalize(&dir).map_err(|e| format!("invalid server root '{}': {e}", dir.display()))?;
    Ok(Sandbox { root: Some(canon), allow_import })
}

/// `serverInfo` and capabilities. `isolated` says whether tool calls run in a worker process
/// (stoppable by cancel or budget) or in this process.
fn initialize_result(isolated: bool) -> Value {
    json!({
        "protocolVersion": "2024-11-05",
        "capabilities": { "tools": {} },
        "serverInfo": {
            "name": "forma-mcp",
            "version": env!("CARGO_PKG_VERSION"),
            "solida": {
                "commit": forma_core::build_info::COMMIT,
                "kernel": forma_core::build_info::kernel(),
                "isolated_calls": isolated
            }
        }
    })
}

/// Value of `--name N` or `--name=N`, if given and a non-negative integer.
fn flag_u64(argv: &[String], name: &str) -> Result<Option<u64>, String> {
    let mut i = 0;
    while i < argv.len() {
        let v = if argv[i] == name {
            i += 1;
            argv.get(i).cloned()
        } else {
            argv[i].strip_prefix(&format!("{name}=")).map(str::to_string)
        };
        if let Some(v) = v {
            return v.trim().parse::<u64>().map(Some).map_err(|_| format!("{name} needs a whole number, got '{v}'"));
        }
        i += 1;
    }
    Ok(None)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let log_path = parse_log_path_from(argv.iter(), std::env::var("FORMA_MCP_LOG").ok());
    let sb = match sandbox_from(&argv, std::env::var("FORMA_MCP_ROOT").ok()) {
        Ok(sb) => sb,
        Err(e) => {
            eprintln!("forma-mcp: {e}");
            std::process::exit(2);
        }
    };
    let (timeout_ms, mem_mb) = match (flag_u64(&argv, "--call-timeout-ms"), flag_u64(&argv, "--mem-limit-mb")) {
        (Ok(t), Ok(m)) => (t.unwrap_or(120_000), m.unwrap_or(4096)),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("forma-mcp: {e}");
            std::process::exit(2);
        }
    };
    // Relative paths in scripts and exports are relative to the root.
    if let Some(root) = &sb.root {
        if let Err(e) = std::env::set_current_dir(root) {
            eprintln!("forma-mcp: cannot enter server root '{}': {e}", root.display());
            std::process::exit(2);
        }
    }
    if argv.iter().any(|a| a == "--worker") {
        budget::set_limit(usize::try_from(mem_mb).unwrap_or(usize::MAX).saturating_mul(1 << 20));
        serve(&sb, log_path.as_deref(), true);
    } else {
        let limits = supervisor::Limits {
            call_timeout: (timeout_ms > 0).then(|| std::time::Duration::from_millis(timeout_ms)),
            mem_limit_mb: usize::try_from(mem_mb).unwrap_or(usize::MAX),
        };
        supervisor::run(&argv, limits, &sb);
    }
}

/// The JSON-RPC loop that runs tool calls in this process (the worker).
fn serve(sb: &Sandbox, log_path: Option<&Path>, worker: bool) {
    let sb = sb.clone();
    let log_path = log_path.map(Path::to_path_buf);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut scene = sb.new_scene();
    let mut rec_seq: u64 = 0;

    loop {
        let line = match read_frame(&stdin) {
            Frame::Eof => break,
            Frame::Line(l) => l,
            Frame::TooLarge => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32600, "message": format!("request larger than {MAX_FRAME} bytes; skipped") }
                });
                if !write_line(&stdout, &err) {
                    break;
                }
                continue;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                if !write_line(&stdout, &err) {
                    break;
                }
                continue;
            }
        };

        // Notifications have no id -> no response
        let Some(id) = req.get("id").cloned() else {
            continue;
        };
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");

        let resp = match method {
            "initialize" => json!({ "jsonrpc": "2.0", "id": id, "result": initialize_result(false) }),
            // Worker only: rebuild the scene from the supervisor's journal, writing no files.
            "solida/replay" if worker => {
                let ops = req.get("params").and_then(|p| p.get("ops")).and_then(Value::as_array).cloned().unwrap_or_default();
                for op in &ops {
                    match op.get("tool").and_then(Value::as_str) {
                        Some("eval") => {
                            scene.strict_manifold = op.get("strict").and_then(Value::as_bool).unwrap_or(true);
                            let code = op.get("code").and_then(Value::as_str).unwrap_or("");
                            let _ = eval_script(&mut scene, Dialect::Pipe, code);
                        }
                        Some("tx") => {
                            let _ = handle_tool_call_in(&sb, &mut scene, "tx", op.get("args").unwrap_or(&Value::Null));
                        }
                        _ => {}
                    }
                }
                json!({ "jsonrpc": "2.0", "id": id, "result": { "replayed": ops.len(), "rev": scene.revision() } })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tools_schema() }
            }),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(json!({}));
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                rec_seq += 1;
                let t0 = Instant::now();
                // Neither stdin nor stdout lock is held across handle_tool_call (avoids lock-order
                // deadlock with scoped worker threads in boolean.rs), and panics are isolated.
                let call_res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handle_tool_call_in(&sb, &mut scene, name, &args)
                })) {
                    Ok(res) => res,
                    Err(payload) => {
                        let msg = payload
                            .downcast_ref::<&str>()
                            .copied()
                            .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                            .unwrap_or("internal panic");
                        ToolCallResult::err(format!("ERR: internal panic in tool '{name}': {msg}"))
                    }
                };
                if let Some(ref lp) = log_path {
                    append_journal_record(
                        lp,
                        rec_seq,
                        name,
                        &args,
                        &scene,
                        &call_res,
                        t0.elapsed().as_secs_f64() * 1000.0,
                    );
                }
                let replay = call_res.replay.clone();
                let (content, is_err) = tool_call_content(call_res);
                let mut resp = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": content,
                        "isError": is_err
                    }
                });
                if worker {
                    resp["_replay"] = replay.unwrap_or(Value::Null);
                }
                resp
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {method}") }
            }),
        };

        if !write_line(&stdout, &resp) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[0x89, 0x50, 0x4e, 0x47]), "iVBORw==");
    }

    #[test]
    fn schema_and_tool_parity() {
        let schema = tools_schema();
        let tools = schema.as_array().unwrap();
        let inspect = tools.iter().find(|t| t["name"] == "inspect").unwrap();
        let topic_prop = &inspect["inputSchema"]["properties"]["topic"];
        assert_eq!(
            topic_prop["enum"],
            json!(["deform", "curves", "uv", "remesh", "scene"])
        );
        assert!(topic_prop["description"].as_str().is_some());

        let export = tools.iter().find(|t| t["name"] == "export").unwrap();
        assert!(export["inputSchema"]["properties"]["scene"]["description"].as_str().is_some());
        assert!(export["inputSchema"]["properties"]["size"]["description"].as_str().is_some());

        let mut scene = Scene::new();
        let r = handle_tool_call(&mut scene, "eval", &json!({ "code": "a = box(2,2,2)" }));
        assert!(!r.is_error);

        // Whitespace-only topic behaves like absent topic (inspects scene).
        let insp = handle_tool_call(&mut scene, "inspect", &json!({ "topic": "   " }));
        assert!(!insp.is_error, "{}", insp.text);
        assert!(insp.text.contains("parts=1"), "{}", insp.text);

        // inspect(part="a") compiles and returns compact geometric facts.
        let feats = handle_tool_call(&mut scene, "inspect", &json!({ "part": "a" }));
        assert!(!feats.is_error, "{}", feats.text);
        assert!(feats.text.contains("features(a):"), "{}", feats.text);
        assert!(feats.text.contains("planes(6):"), "{}", feats.text);
        assert!(feats.text.contains("sym=XYZ"), "{}", feats.text);

        // Unknown tool lists valid tool names.
        let bad = handle_tool_call(&mut scene, "nope", &json!({}));
        assert!(bad.is_error);
        assert!(bad.text.contains("eval, inspect, tx, export"), "{}", bad.text);

        // PNG export (single & scene) includes inline image/png base64 block.
        let tmp_dir = std::env::temp_dir().join(format!("forma-mcp-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        for (fname, is_scene) in [("part.png", false), ("scene.png", true)] {
            let p = tmp_dir.join(fname);
            let res = handle_tool_call(
                &mut scene,
                "export",
                &json!({ "path": p.to_str().unwrap(), "size": 128, "scene": is_scene }),
            );
            let (content, is_err) = tool_call_content(res);
            assert!(!is_err, "{content:?}");
            assert_eq!(content.len(), 2, "expected text + image content blocks");
            assert_eq!(content[1]["type"], "image");
            assert_eq!(content[1]["mimeType"], "image/png");
            assert!(
                content[1]["data"].as_str().unwrap().starts_with("iVBORw"),
                "inline base64 must start with PNG magic"
            );
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn batch_export_view_inspect_part_and_staleness_lifecycle() {
        let schema = tools_schema();
        let tools = schema.as_array().unwrap();
        let export = tools.iter().find(|t| t["name"] == "export").unwrap();
        assert!(
            export["inputSchema"]["properties"]["view"]["description"]
                .as_str()
                .is_some_and(|d| d.contains("quad") && d.contains("iso"))
        );
        assert_eq!(export["inputSchema"]["properties"]["paths"]["type"], json!("array"));

        let tmp_dir = std::env::temp_dir().join(format!("forma-mcp-batch-{}", std::process::id()));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let mut scene = Scene::new();
        let r1 = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "base = box(2, 2, 1, z0=0)\ntop = cyl(0.5, 1, z0=1)" }),
        );
        assert!(!r1.is_error, "{}", r1.text);
        assert!(!r1.text.contains("sync:"), "fresh unrendered eval should stay silent: {}", r1.text);
        assert_eq!(scene.revision(), 1);

        // On-demand single-part inspect drill-down omits unrelated parts and reports sync status
        let insp_part = handle_tool_call(&mut scene, "inspect", &json!({ "part": "top" }));
        assert!(!insp_part.is_error, "{}", insp_part.text);
        assert!(insp_part.text.contains("- top:"), "{}", insp_part.text);
        assert!(!insp_part.text.contains("- base:"), "{}", insp_part.text);
        assert!(insp_part.text.contains("sync: rev=r1 render=none export=none"), "{}", insp_part.text);

        let bad_part = handle_tool_call(&mut scene, "inspect", &json!({ "part": "missing" }));
        assert!(bad_part.is_error);

        // Single batch export call: PNG (iso view) + GLB + SVG for the whole scene
        let p_png = tmp_dir.join("iso.png");
        let p_glb = tmp_dir.join("assembly.glb");
        let p_svg = tmp_dir.join("blueprint.svg");
        let batch = handle_tool_call(
            &mut scene,
            "export",
            &json!({
                "paths": [
                    p_png.to_str().unwrap(),
                    p_glb.to_str().unwrap(),
                    p_svg.to_str().unwrap()
                ],
                "scene": true,
                "size": 128,
                "view": "iso"
            }),
        );
        let (content, is_err) = tool_call_content(batch);
        assert!(!is_err, "{content:?}");
        let text = content[0]["text"].as_str().unwrap();
        assert!(text.contains("scene iso preview"), "{text}");
        assert!(text.contains("exported multi-node scene"), "{text}");
        assert!(text.contains("drew scene engineering blueprint"), "{text}");
        assert_eq!(content.len(), 2, "expected 1 text + 1 inline PNG image block");
        assert_eq!(content[1]["type"], "image");
        assert!(p_png.exists() && p_glb.exists() && p_svg.exists());
        assert!(!scene.is_stale_since_render());
        assert!(!scene.is_stale_since_export());

        // Read-only spatial query does NOT mark rendered/exported scene stale
        let q = handle_tool_call(&mut scene, "eval", &json!({ "code": "clearance(base, top)" }));
        assert!(!q.is_error, "{}", q.text);
        assert_eq!(scene.revision(), 1);
        assert!(!q.text.contains("stale"), "{}", q.text);

        // Failed strict eval rolls back and does NOT mark scene stale
        let bad_eval = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "base = base | cut(box(10, 10, 10))", "strict": true }),
        );
        assert!(bad_eval.is_error);
        assert_eq!(scene.revision(), 1);
        assert!(!scene.is_stale_since_render());
        assert!(!scene.is_stale_since_export());

        // Mutating eval advances revision and flags stale render/export
        let r2 = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "base = base | cut(cyl(0.3, 2, z0=-0.5))" }),
        );
        assert!(!r2.is_error, "{}", r2.text);
        assert_eq!(scene.revision(), 2);
        assert!(scene.is_stale_since_render());
        assert!(scene.is_stale_since_export());
        assert!(
            r2.text.contains("sync: rev=r2 render=r1(stale) export=r1(stale)"),
            "{}",
            r2.text
        );

        // Invalid view is rejected cleanly
        let bad_view = handle_tool_call(
            &mut scene,
            "export",
            &json!({ "path": tmp_dir.join("bad.png").to_str().unwrap(), "view": "bottom_diagonal" }),
        );
        assert!(bad_view.is_error, "{}", bad_view.text);

        // Missing path & paths is rejected cleanly
        let no_path = handle_tool_call(&mut scene, "export", &json!({}));
        assert!(no_path.is_error);

        // Journal logging writes structured JSONL records with rec IDs and staleness flags
        let log_file = tmp_dir.join("session.jsonl");
        assert_eq!(
            parse_log_path_from(["--log", log_file.to_str().unwrap()], None),
            Some(log_file.clone())
        );
        assert_eq!(
            parse_log_path_from(Vec::<String>::new(), Some(log_file.to_str().unwrap().into())),
            Some(log_file.clone())
        );
        append_journal_record(
            &log_file,
            7,
            "eval",
            &json!({ "code": "base = box(2,2,1)" }),
            &scene,
            &r2,
            3.25,
        );
        let logged: Value =
            serde_json::from_str(std::fs::read_to_string(&log_file).unwrap().trim()).unwrap();
        assert_eq!(logged["rec"], "r7");
        assert_eq!(logged["tool"], "eval");
        assert_eq!(logged["rev"], 2);
        assert_eq!(logged["ok"], true);
        assert_eq!(logged["stale_render"], true);
        assert_eq!(logged["stale_export"], true);
        assert_eq!(logged["images"], 0);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn delta_first_eval_and_fused_eval_out_one_turn_workflow() {
        let tmp_dir = std::env::temp_dir().join(format!("forma-mcp-fused-{}", std::process::id()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let p_png = tmp_dir.join("fused_iso.png");
        let p_glb = tmp_dir.join("fused.glb");
        let p_svg = tmp_dir.join("fused.svg");

        let mut scene = Scene::new();
        // 1-turn fused eval + scene render (iso) + GLB + SVG for a 5-part assembly
        let code = "\
p0 = box(1, 1, 1, at=(0, 0, 0))
p1 = box(1, 1, 1, at=(3, 0, 0))
p2 = box(1, 1, 1, at=(6, 0, 0))
p3 = box(1, 1, 1, at=(9, 0, 0))
p4 = cyl(0.5, 1, at=(12, 0, 0))";
        let res = handle_tool_call(
            &mut scene,
            "eval",
            &json!({
                "code": code,
                "strict": true,
                "out": [p_png.to_str().unwrap(), p_glb.to_str().unwrap(), p_svg.to_str().unwrap()],
                "scene": true,
                "size": 128,
                "view": "iso"
            }),
        );
        let (content, is_err) = tool_call_content(res);
        assert!(!is_err, "{content:?}");
        let txt = content[0]["text"].as_str().unwrap();
        // Initial creation prints all 5 newly added parts
        for i in 0..5 {
            assert!(txt.contains(&format!("- p{i}:")), "{txt}");
        }
        assert!(txt.contains("scene iso preview"), "{txt}");
        assert!(txt.contains("exported multi-node scene"), "{txt}");
        assert!(txt.contains("drew scene engineering blueprint"), "{txt}");
        assert_eq!(content.len(), 2, "expected inline PNG from fused eval");
        assert!(p_png.exists() && p_glb.exists() && p_svg.exists());
        assert!(!scene.is_stale_since_render());
        assert!(!scene.is_stale_since_export());

        // Incremental edit to p2 collapses the 4 unchanged parts into 1 compact line
        let inc = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "p2 = p2 | bevel(vertical, 0.1, segs=1)" }),
        );
        assert!(!inc.is_error, "{}", inc.text);
        assert!(inc.text.contains("- p2:"), "{}", inc.text);
        assert!(!inc.text.contains("- p0:"), "unchanged p0 should be collapsed:\n{}", inc.text);
        assert!(!inc.text.contains("- p4:"), "unchanged p4 should be collapsed:\n{}", inc.text);
        assert!(inc.text.contains("unchanged(4): p0, p1, p3, p4 (all WT=ok)"), "{}", inc.text);
        assert!(inc.text.contains("sync: rev=r2 render=r1(stale) export=r1(stale)"), "{}", inc.text);

        // Read-only query collapses all 5 unchanged parts
        let q = handle_tool_call(&mut scene, "eval", &json!({ "code": "clearance(p0, p1)" }));
        assert!(!q.is_error, "{}", q.text);
        assert!(q.text.contains("unchanged(5): p0, p1, p2, p3, p4 (all WT=ok)"), "{}", q.text);
        assert!(q.text.contains("query: clearance(p0, p1):"), "{}", q.text);

        // Bad 'out' argument fails BEFORE mutating scene
        let rev_before = scene.revision();
        let bad_out = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "p5 = box(1,1,1)", "out": [""] }),
        );
        assert!(bad_out.is_error);
        assert_eq!(scene.revision(), rev_before);
        assert!(scene.get_part("p5").is_err());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn fuzz_250_mcp_session_state_machine_invariants() {
        let tmp_dir = std::env::temp_dir().join(format!("forma-mcp-fuzz-{}", std::process::id()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let log_file = tmp_dir.join("fuzz_session.jsonl");
        let views = ["quad", "front", "back", "right", "left", "top", "iso"];
        let topics = ["deform", "curves", "uv", "remesh", "scene"];

        let mut rng: u64 = 0x5A6E_4721_CAFE_BEEF;
        let mut next_u64 = || -> u64 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };

        let mut scene = Scene::new();
        let mut checkpoints: Vec<String> = Vec::new();
        let mut rec_seq: u64 = 0;

        for step in 0..250u64 {
            let op = next_u64() % 11;
            let rev_before = scene.revision();
            let stale_r_before = scene.is_stale_since_render();
            let stale_e_before = scene.is_stale_since_export();
            let parts_before = scene.part_names();

            let (tool, args, kind) = match op {
                0 | 1 => {
                    // Add or mutate a valid part
                    let pid = next_u64() % 5;
                    let x = (pid as f64) * 3.0;
                    let sx = 1.0 + ((next_u64() % 10) as f64) * 0.1;
                    let code = if next_u64() % 2 == 0 {
                        format!("p{pid} = box({sx:.2}, 1.2, 1.0, at=({x:.1}, 0, 0)) | bevel(vertical, 0.08, segs=1)")
                    } else {
                        format!("p{pid} = cyl(0.55, 1.2, segs=16, at=({x:.1}, 0, 0)) | cut(cyl(0.2, 2.0, segs=12, at=({x:.1}, 0, 0)))")
                    };
                    ("eval", json!({ "code": code, "strict": true }), "mut_eval")
                }
                2 => {
                    // Fused eval + render + export in one call
                    let pid = next_u64() % 4;
                    let x = (pid as f64) * 3.0;
                    let view = views[(next_u64() as usize) % views.len()];
                    let p_png = tmp_dir.join(format!("s{step}.png"));
                    let p_glb = tmp_dir.join(format!("s{step}.glb"));
                    let code = format!("p{pid} = box(1.2, 1.2, 1.0, at=({x:.1}, 0, 0))");
                    (
                        "eval",
                        json!({
                            "code": code,
                            "strict": true,
                            "out": [p_png.to_str().unwrap(), p_glb.to_str().unwrap()],
                            "scene": true,
                            "size": 64,
                            "view": view
                        }),
                        "fused_eval",
                    )
                }
                3 => {
                    // Intentionally failing strict eval (empty cut) -> must auto-rollback with zero state drift
                    if let Some(p) = parts_before.first() {
                        (
                            "eval",
                            json!({ "code": format!("{p} = {p} | cut(box(100, 100, 100))"), "strict": true }),
                            "fail_eval",
                        )
                    } else {
                        ("eval", json!({ "code": "p0 = box(-1, 1, 1)", "strict": true }), "fail_eval")
                    }
                }
                4 => {
                    // Read-only spatial query (must NOT advance rev or mark stale)
                    if parts_before.len() >= 2 {
                        (
                            "eval",
                            json!({ "code": format!("clearance({}, {})", parts_before[0], parts_before[1]) }),
                            "readonly_eval",
                        )
                    } else if let Some(p) = parts_before.first() {
                        ("eval", json!({ "code": format!("section({p}, 0.0)") }), "readonly_eval")
                    } else {
                        ("inspect", json!({}), "inspect")
                    }
                }
                5 => {
                    // Single-part or full or topic inspect
                    let mode = next_u64() % 3;
                    if mode == 0 && !parts_before.is_empty() {
                        let p = &parts_before[(next_u64() as usize) % parts_before.len()];
                        ("inspect", json!({ "part": p }), "inspect")
                    } else if mode == 1 {
                        let t = topics[(next_u64() as usize) % topics.len()];
                        ("inspect", json!({ "topic": t }), "inspect")
                    } else {
                        ("inspect", json!({}), "inspect")
                    }
                }
                6 => {
                    // Checkpoint
                    let tag = format!("cp{}", step % 6);
                    if !checkpoints.contains(&tag) {
                        checkpoints.push(tag.clone());
                    }
                    ("tx", json!({ "action": "checkpoint", "tag": tag }), "checkpoint")
                }
                7 => {
                    // Rollback or undo
                    if !checkpoints.is_empty() && next_u64() % 2 == 0 {
                        let tag = checkpoints[(next_u64() as usize) % checkpoints.len()].clone();
                        ("tx", json!({ "action": "rollback", "tag": tag }), "rollback")
                    } else {
                        ("tx", json!({ "action": "undo" }), "undo")
                    }
                }
                8 | 9 => {
                    // Batch export (PNG view + GLB or SVG)
                    let view = views[(next_u64() as usize) % views.len()];
                    let p_png = tmp_dir.join(format!("e{step}.png"));
                    let p_out = if next_u64() % 2 == 0 {
                        tmp_dir.join(format!("e{step}.glb"))
                    } else {
                        tmp_dir.join(format!("e{step}.svg"))
                    };
                    (
                        "export",
                        json!({
                            "paths": [p_png.to_str().unwrap(), p_out.to_str().unwrap()],
                            "scene": !parts_before.is_empty(),
                            "size": 64,
                            "view": view
                        }),
                        "batch_export",
                    )
                }
                _ => {
                    // Reset occasionally
                    if step > 0 && step % 60 == 0 {
                        checkpoints.clear();
                        ("tx", json!({ "action": "reset" }), "reset")
                    } else {
                        ("export", json!({ "path": tmp_dir.join(format!("only{step}.stl")).to_str().unwrap() }), "stl_export")
                    }
                }
            };

            rec_seq += 1;
            let res = handle_tool_call(&mut scene, tool, &args);
            append_journal_record(&log_file, rec_seq, tool, &args, &scene, &res, 0.5);

            match kind {
                "mut_eval" => {
                    assert!(!res.is_error, "step {step} mut_eval failed: {}", res.text);
                    assert_eq!(scene.revision(), rev_before + 1);
                }
                "fused_eval" => {
                    assert!(!res.is_error, "step {step} fused_eval failed: {}", res.text);
                    assert_eq!(scene.revision(), rev_before + 1);
                    assert!(!scene.is_stale_since_render());
                    assert!(!scene.is_stale_since_export());
                    assert_eq!(res.png_blocks.len(), 1);
                }
                "fail_eval" => {
                    assert!(res.is_error, "step {step} fail_eval unexpectedly succeeded");
                    assert_eq!(scene.revision(), rev_before);
                    assert_eq!(scene.is_stale_since_render(), stale_r_before);
                    assert_eq!(scene.is_stale_since_export(), stale_e_before);
                    assert_eq!(scene.part_names(), parts_before);
                }
                "readonly_eval" | "inspect" | "checkpoint" => {
                    assert!(!res.is_error, "step {step} {kind} failed: {}", res.text);
                    assert_eq!(scene.revision(), rev_before);
                    assert_eq!(scene.is_stale_since_render(), stale_r_before);
                    assert_eq!(scene.is_stale_since_export(), stale_e_before);
                }
                "batch_export" => {
                    if parts_before.is_empty() {
                        assert!(res.is_error);
                    } else {
                        assert!(!res.is_error, "step {step} batch_export failed: {}", res.text);
                        assert!(!scene.is_stale_since_render());
                        assert!(!scene.is_stale_since_export());
                    }
                }
                "stl_export" => {
                    if parts_before.is_empty() {
                        assert!(res.is_error);
                    } else {
                        assert!(!res.is_error, "step {step} stl_export failed: {}", res.text);
                        assert!(!scene.is_stale_since_export());
                    }
                }
                "reset" => {
                    assert!(!res.is_error);
                    assert_eq!(scene.revision(), 0);
                    assert!(scene.part_names().is_empty());
                }
                _ => {
                    if !res.is_error {
                        assert!(scene.revision() > rev_before);
                    }
                }
            }

            // Every surviving part in strict mode must remain watertight & manifold
            for name in scene.part_names() {
                let inv = scene.get_invariants(&name).unwrap();
                assert!(inv.watertight && inv.non_manifold_edges == 0, "step {step} part {name} invalid");
            }
        }

        // Verify full 250-record JSONL journal integrity
        let log_text = std::fs::read_to_string(&log_file).unwrap();
        let records: Vec<Value> = log_text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(records.len(), 250);
        assert_eq!(records[0]["rec"], "r1");
        assert_eq!(records[249]["rec"], "r250");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn inspect_lint_reports_contacts_and_defects() {
        let schema = tools_schema();
        let tools = schema.as_array().unwrap();
        let inspect = tools.iter().find(|t| t["name"] == "inspect").unwrap();
        assert_eq!(inspect["inputSchema"]["properties"]["lint"]["type"], json!("boolean"));

        let mut scene = Scene::new();
        let r = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "base = box(3, 3, 1, z0=0) | bevel(vertical, 0.2)\ntop = cyl(0.6, 1.5, segs=24) | on(base)" }),
        );
        assert!(!r.is_error, "{}", r.text);
        let clean = handle_tool_call(&mut scene, "inspect", &json!({ "lint": true }));
        assert!(!clean.is_error, "{}", clean.text);
        assert!(clean.text.contains("OK lint: 0 findings"), "{}", clean.text);
        assert!(clean.text.contains("base<->top=CONTACT"), "{}", clean.text);

        // Introduce interpenetration + grazing gap
        let r2 = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "clash = box(2, 2, 2, at=(0.5, 0, 0.5))\nfloat = box(1, 1, 1, z0=2.5004)" }),
        );
        assert!(!r2.is_error, "{}", r2.text);
        let bad = handle_tool_call(&mut scene, "inspect", &json!({ "lint": true }));
        assert!(!bad.is_error, "{}", bad.text);
        assert!(bad.text.contains("PART_INTERSECTION"), "{}", bad.text);
        assert!(bad.text.contains("GRAZING_GAP"), "{}", bad.text);
    }

    #[test]
    fn mcp_ax_auto_lint_nested_dirs_partial_out_and_multipart_note() {
        let schema = tools_schema();
        let tools = schema.as_array().unwrap();
        let eval_tool = tools.iter().find(|t| t["name"] == "eval").unwrap();
        assert_eq!(eval_tool["inputSchema"]["properties"]["part"]["type"], json!("string"));
        assert!(eval_tool["inputSchema"]["properties"]["out"]["description"].as_str().is_some());
        assert_eq!(
            eval_tool["inputSchema"]["properties"]["view"]["enum"],
            json!(["quad", "front", "back", "right", "left", "top", "iso"])
        );

        let tmp_dir = std::env::temp_dir().join(format!("forma-mcp-ax-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let mut scene = Scene::new();
        // Clean build emits 0 lint lines
        let clean = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "base = box(3, 3, 1, z0=0) | bevel(vertical, 0.2)\ntop = cyl(0.6, 1.5, segs=24) | on(base)" }),
        );
        assert!(!clean.is_error, "{}", clean.text);
        assert!(!clean.text.contains("lint["), "clean eval must emit 0 lint tokens:\n{}", clean.text);

        // Multi-part single export without scene=true or part emits NOTE + auto-creates nested parent dirs
        let nested_png = tmp_dir.join("nested/dir/preview.png");
        let single_exp = handle_tool_call(
            &mut scene,
            "export",
            &json!({ "path": nested_png.to_str().unwrap(), "size": 64, "view": "iso" }),
        );
        assert!(!single_exp.is_error, "{}", single_exp.text);
        assert!(nested_png.exists(), "nested parent dirs should be auto-created");
        assert!(
            single_exp.text.contains("NOTE: exported last part 'top' only (parts=2); pass scene=true for all parts"),
            "{}",
            single_exp.text
        );

        // Explicit part suppresses the multi-part NOTE
        let explicit_png = tmp_dir.join("nested/dir/base.png");
        let explicit_exp = handle_tool_call(
            &mut scene,
            "export",
            &json!({ "path": explicit_png.to_str().unwrap(), "part": "base", "size": 64 }),
        );
        assert!(!explicit_exp.is_error, "{}", explicit_exp.text);
        assert!(!explicit_exp.text.contains("NOTE: exported last part"), "{}", explicit_exp.text);

        // Defective eval auto-appends compact critique lines directly on eval
        let dirty = handle_tool_call(
            &mut scene,
            "eval",
            &json!({ "code": "clash = box(2, 2, 2, at=(0.5, 0, 0.5))\nfloat = box(1, 1, 1, z0=2.5004)" }),
        );
        assert!(!dirty.is_error, "{}", dirty.text);
        assert!(dirty.text.contains("lint[WARN|PART_INTERSECTION]"), "{}", dirty.text);
        assert!(dirty.text.contains("lint[WARN|GRAZING_GAP]"), "{}", dirty.text);

        // Partial eval(out=[...]) failure preserves obs.text and reports committed revision
        let ok_png = tmp_dir.join("partial/ok.png");
        let bad_ext = tmp_dir.join("partial/bad.xyz");
        let partial = handle_tool_call(
            &mut scene,
            "eval",
            &json!({
                "code": "extra = box(1, 1, 1, at=(10, 0, 0))",
                "out": [ok_png.to_str().unwrap(), bad_ext.to_str().unwrap()],
                "scene": true,
                "size": 64
            }),
        );
        assert!(partial.is_error, "{}", partial.text);
        assert!(ok_png.exists());
        assert!(partial.text.contains("- extra:"), "obs.text should be preserved:\n{}", partial.text);
        assert!(
            partial.text.contains(&format!("failed after eval succeeded (scene at r{})", scene.revision())),
            "{}",
            partial.text
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
