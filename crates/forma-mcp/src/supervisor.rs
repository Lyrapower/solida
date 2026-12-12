//! Isolated execution for tool calls.
//!
//! The process the client starts is a supervisor. It owns the JSON-RPC connection and runs every
//! tool call in a worker process (`forma-mcp --worker`, same binary and arguments) that holds the
//! scene. That lets a call be stopped for real:
//!
//! - **Cancel** (`notifications/cancelled` for the running call): the worker is killed at once.
//!   No response is sent for the cancelled request, as the MCP spec asks. A cancel for a request
//!   that is still queued drops it.
//! - **Time budget** (`--call-timeout-ms`, default 120000; 0 = none): the worker is killed when a
//!   call runs longer, and the call is answered with an error.
//! - **Memory budget** (`--mem-limit-mb`, default 4096; 0 = none): the worker's heap is capped by
//!   its allocator (see `budget.rs`). A call that would exceed it kills the worker, and the call
//!   is answered with an error.
//!
//! The kill is synchronous (kill + wait) before anything else is answered. A stopped call
//! therefore leaves no background computation and cannot write a file later. Temporary export
//! files the killed worker left next to the call's targets are removed. The scene is then
//! rebuilt in a fresh worker by replaying every earlier scene-changing call (`eval` scripts and
//! `tx` actions, in order, with no file output). The engine is deterministic, so the scene is
//! the one before the stopped call. A replay re-reads files that scripts `load()`.

use crate::{
    collect_eval_out_paths, collect_export_paths, initialize_result, read_frame, tools_schema,
    write_line, Frame, Sandbox, MAX_FRAME,
};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Requests that may wait while a call runs; more are refused with "server busy".
const MAX_PENDING: usize = 64;
/// What the standard library prints when an allocation fails (here: the heap budget refused it).
const OOM_MARK: &str = "memory allocation of";

pub struct Limits {
    pub call_timeout: Option<Duration>,
    pub mem_limit_mb: usize,
}

enum Ev {
    Client(Frame),
    Out(u64, Option<String>),
    Err(u64, String),
}

struct Worker {
    gen: u64,
    child: Child,
    stdin: ChildStdin,
    pid: u32,
    mem_hit: bool,
}

struct Sup<'a> {
    exe: PathBuf,
    worker_args: Vec<String>,
    limits: Limits,
    sb: &'a Sandbox,
    tx: Sender<Ev>,
    rx: Receiver<Ev>,
    w: Worker,
    gen: u64,
    journal: Vec<Value>,
    pending: VecDeque<Value>,
    client_closed: bool,
    out: io::Stdout,
}

fn spawn_worker(exe: &PathBuf, args: &[String], gen: u64, tx: &Sender<Ev>) -> io::Result<Worker> {
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("worker stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("worker stdout"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| io::Error::other("worker stderr"))?;
    let t_out = tx.clone();
    std::thread::spawn(move || {
        let mut r = BufReader::new(stdout);
        loop {
            let mut buf = Vec::new();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => {
                    let _ = t_out.send(Ev::Out(gen, None));
                    return;
                }
                Ok(_) => {
                    if t_out
                        .send(Ev::Out(
                            gen,
                            Some(String::from_utf8_lossy(&buf).into_owned()),
                        ))
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    });
    let t_err = tx.clone();
    std::thread::spawn(move || {
        let r = BufReader::new(stderr);
        for line in r.lines().map_while(Result::ok) {
            eprintln!("{line}");
            if t_err.send(Ev::Err(gen, line)).is_err() {
                return;
            }
        }
    });
    let pid = child.id();
    Ok(Worker {
        gen,
        child,
        stdin,
        pid,
        mem_hit: false,
    })
}

fn err_response(id: &Value, code: i64, msg: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg.into() } })
}

fn tool_error(id: &Value, text: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": text.into() }], "isError": true } })
}

fn cancelled_id(req: &Value) -> Option<Value> {
    (req.get("method").and_then(Value::as_str) == Some("notifications/cancelled"))
        .then(|| req.get("params").and_then(|p| p.get("requestId")).cloned())
        .flatten()
}

impl Sup<'_> {
    fn send(&self, v: &Value) {
        if !write_line(&self.out, v) {
            self.shutdown(0);
        }
    }

    fn shutdown(&self, code: i32) -> ! {
        std::process::exit(code);
    }

    /// Turn a client frame into a request, answering malformed frames directly.
    fn parse(&self, f: Frame) -> Option<Value> {
        match f {
            Frame::Eof => None,
            Frame::TooLarge => {
                self.send(&err_response(
                    &Value::Null,
                    -32600,
                    format!("request larger than {MAX_FRAME} bytes; skipped"),
                ));
                None
            }
            Frame::Line(l) => {
                let t = l.trim();
                if t.is_empty() {
                    return None;
                }
                match serde_json::from_str::<Value>(t) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        self.send(&err_response(
                            &Value::Null,
                            -32700,
                            format!("parse error: {e}"),
                        ));
                        None
                    }
                }
            }
        }
    }

    /// A client message arriving while a call runs: cancels and pings are handled at once,
    /// everything else waits. Returns true if it cancels `running`.
    fn on_client_during_call(&mut self, f: Frame, running: Option<&Value>) -> bool {
        if matches!(f, Frame::Eof) {
            self.client_closed = true;
            return false;
        }
        let Some(req) = self.parse(f) else {
            return false;
        };
        if let Some(cid) = cancelled_id(&req) {
            if running == Some(&cid) {
                return true;
            }
            self.pending.retain(|p| p.get("id") != Some(&cid));
            return false;
        }
        let Some(id) = req.get("id") else {
            return false;
        };
        if req.get("method").and_then(Value::as_str) == Some("ping") {
            self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
        } else if self.pending.len() >= MAX_PENDING {
            self.send(&err_response(
                id,
                -32000,
                format!("server busy: more than {MAX_PENDING} requests waiting"),
            ));
        } else {
            self.pending.push_back(req);
        }
        false
    }

    /// Kill the worker and wait for it, so nothing it was doing can continue.
    fn kill_worker(&mut self) {
        let _ = self.w.child.kill();
        let _ = self.w.child.wait();
    }

    /// Remove temporary export files the killed worker left next to this call's targets.
    fn remove_worker_temps(&self, req: &Value) {
        let params = req.get("params").cloned().unwrap_or(Value::Null);
        let args = params.get("arguments").cloned().unwrap_or(Value::Null);
        let paths = match params.get("name").and_then(Value::as_str) {
            Some("eval") => collect_eval_out_paths(&args).unwrap_or_default(),
            Some("export") => collect_export_paths(&args).unwrap_or_default(),
            _ => Vec::new(),
        };
        let mark = format!(".solida-tmp-{}-", self.w.pid);
        for p in paths {
            let Ok(target) = self.sb.resolve(&p) else {
                continue;
            };
            let Some(dir) = target.parent() else { continue };
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy().contains(&mark) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
    }

    /// Start a fresh worker and replay the journal into it. Returns a note for the caller when
    /// the scene could not be restored (it is then empty).
    fn restart(&mut self) -> Option<String> {
        self.kill_worker();
        for attempt in 0..2 {
            self.gen += 1;
            match spawn_worker(&self.exe, &self.worker_args, self.gen, &self.tx) {
                Ok(w) => self.w = w,
                Err(e) => {
                    eprintln!("forma-mcp: cannot start a worker: {e}");
                    self.shutdown(1);
                }
            }
            if self.journal.is_empty() {
                return None;
            }
            match self.replay() {
                Ok(()) => return None,
                Err(e) if attempt == 0 => {
                    eprintln!("forma-mcp: scene replay failed ({e}); starting with an empty scene");
                    self.kill_worker();
                    self.journal.clear();
                }
                Err(e) => return Some(e),
            }
        }
        Some("the scene could not be restored and was reset".into())
    }

    fn replay(&mut self) -> Result<(), String> {
        let id = json!("solida-replay");
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": "solida/replay", "params": { "ops": self.journal } });
        writeln!(self.w.stdin, "{req}")
            .and_then(|()| self.w.stdin.flush())
            .map_err(|e| e.to_string())?;
        let budget = self
            .limits
            .call_timeout
            .map(|d| d * (self.journal.len() as u32 + 1));
        let deadline = budget.map(|d| Instant::now() + d);
        loop {
            match self.next_event(deadline) {
                None => return Err("replay took longer than its time budget".into()),
                Some(Ev::Out(g, Some(line))) if g == self.w.gen => {
                    let v: Value = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
                    if v.get("id") == Some(&id) {
                        return if v.get("error").is_some() {
                            Err(v["error"]["message"].to_string())
                        } else {
                            Ok(())
                        };
                    }
                }
                Some(Ev::Out(g, None)) if g == self.w.gen => {
                    return Err("worker stopped during replay".into())
                }
                Some(Ev::Client(f)) => {
                    self.on_client_during_call(f, None);
                }
                Some(_) => {}
            }
        }
    }

    fn next_event(&self, deadline: Option<Instant>) -> Option<Ev> {
        match deadline {
            Some(d) => match self
                .rx
                .recv_timeout(d.saturating_duration_since(Instant::now()))
            {
                Ok(ev) => Some(ev),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => self.shutdown(1),
            },
            None => match self.rx.recv() {
                Ok(ev) => Some(ev),
                Err(_) => self.shutdown(1),
            },
        }
    }

    fn stop_call(&mut self, req: &Value) -> Option<String> {
        self.kill_worker();
        self.remove_worker_temps(req);
        self.restart()
    }

    fn run_call(&mut self, req: Value) {
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        if writeln!(self.w.stdin, "{req}")
            .and_then(|()| self.w.stdin.flush())
            .is_err()
        {
            let note = self.restart();
            self.send(&tool_error(
                &id,
                format!(
                    "ERR: the worker was not available; call not run{}",
                    suffix(note)
                ),
            ));
            return;
        }
        let deadline = self.limits.call_timeout.map(|d| Instant::now() + d);
        loop {
            let Some(ev) = self.next_event(deadline) else {
                let note = self.stop_call(&req);
                let secs = self
                    .limits
                    .call_timeout
                    .map(|d| d.as_secs_f64())
                    .unwrap_or_default();
                self.send(&tool_error(
                    &id,
                    format!("ERR: tool call exceeded its time budget ({secs} s, --call-timeout-ms) and was stopped; no output was written and the scene is as before the call{}", suffix(note)),
                ));
                return;
            };
            match ev {
                Ev::Out(g, Some(line)) if g == self.w.gen => {
                    let Ok(mut v) = serde_json::from_str::<Value>(line.trim()) else {
                        continue;
                    };
                    if v.get("id") != Some(&id) {
                        continue;
                    }
                    if let Some(op) = v.as_object_mut().and_then(|o| o.remove("_replay")) {
                        if !op.is_null() {
                            self.journal.push(op);
                        }
                    }
                    self.send(&v);
                    return;
                }
                Ev::Out(g, None) if g == self.w.gen => {
                    let mem = self.w.mem_hit;
                    let status = self
                        .w
                        .child
                        .wait()
                        .map(|s| s.to_string())
                        .unwrap_or_default();
                    let note = self.stop_call(&req);
                    let msg = if mem {
                        format!(
                            "ERR: tool call exceeded the memory budget ({} MiB, --mem-limit-mb) and was stopped; no output was written and the scene is as before the call",
                            self.limits.mem_limit_mb
                        )
                    } else {
                        format!("ERR: the engine process stopped unexpectedly ({status}); the scene is as before the call")
                    };
                    self.send(&tool_error(&id, format!("{msg}{}", suffix(note))));
                    return;
                }
                Ev::Err(g, line) if g == self.w.gen => {
                    if line.contains(OOM_MARK) {
                        self.w.mem_hit = true;
                    }
                }
                Ev::Client(f) => {
                    if self.on_client_during_call(f, Some(&id)) {
                        let _ = self.stop_call(&req);
                        return; // cancelled: no response, as the MCP spec asks
                    }
                }
                _ => {}
            }
        }
    }

    fn handle(&mut self, req: Value) {
        let Some(id) = req.get("id").cloned() else {
            return;
        };
        match req.get("method").and_then(Value::as_str).unwrap_or("") {
            "initialize" => {
                self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": initialize_result(true) }))
            }
            "ping" => self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            "tools/list" => self.send(
                &json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools_schema() } }),
            ),
            "tools/call" => self.run_call(req),
            m => self.send(&err_response(&id, -32601, format!("method not found: {m}"))),
        }
    }
}

fn suffix(note: Option<String>) -> String {
    note.map(|n| format!(" (NOTE: {n})")).unwrap_or_default()
}

pub fn run(argv: &[String], limits: Limits, sb: &Sandbox) {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("forma-mcp: cannot locate its own binary to start a worker: {e}");
            std::process::exit(2);
        }
    };
    let mut worker_args: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--call-timeout-ms" | "--mem-limit-mb" => i += 1,
            s if s.starts_with("--call-timeout-ms=") || s.starts_with("--mem-limit-mb=") => {}
            s => worker_args.push(s.to_string()),
        }
        i += 1;
    }
    // The worker starts in the root already; give it the canonical root so a relative --root
    // is not resolved a second time.
    if let Some(root) = &sb.root {
        worker_args.push("--root".into());
        worker_args.push(root.to_string_lossy().into_owned());
    }
    worker_args.push("--worker".into());
    worker_args.push("--mem-limit-mb".into());
    worker_args.push(limits.mem_limit_mb.to_string());

    let (tx, rx) = channel();
    let t_in = tx.clone();
    std::thread::spawn(move || {
        let stdin = io::stdin();
        loop {
            let f = read_frame(&stdin);
            let eof = matches!(f, Frame::Eof);
            if t_in.send(Ev::Client(f)).is_err() || eof {
                return;
            }
        }
    });
    let w = match spawn_worker(&exe, &worker_args, 0, &tx) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("forma-mcp: cannot start a worker: {e}");
            std::process::exit(2);
        }
    };
    let mut sup = Sup {
        exe,
        worker_args,
        limits,
        sb,
        tx,
        rx,
        w,
        gen: 0,
        journal: Vec::new(),
        pending: VecDeque::new(),
        client_closed: false,
        out: io::stdout(),
    };
    loop {
        if let Some(req) = sup.pending.pop_front() {
            sup.handle(req);
            continue;
        }
        if sup.client_closed {
            break;
        }
        match sup.next_event(None) {
            Some(Ev::Client(Frame::Eof)) => break,
            Some(Ev::Client(f)) => {
                if let Some(req) = sup.parse(f) {
                    if cancelled_id(&req).is_none() {
                        sup.handle(req);
                    }
                }
            }
            Some(Ev::Out(g, None)) if g == sup.w.gen => {
                // The worker died while idle: start a new one with the same scene.
                let _ = sup.w.child.wait();
                let _ = sup.restart();
            }
            _ => {}
        }
    }
    sup.kill_worker();
}
