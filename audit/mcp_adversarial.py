"""Adversarial checks of the native MCP server (stdio JSON-RPC), the way a misbehaving or hostile
agent would drive it.

usage: python3 audit/mcp_adversarial.py <forma-mcp binary | bin/forma-mcp.mjs>   (exit 0 only if every check holds)

Each check runs against a fresh server whose root is a fresh temp directory, with a sibling
"outside" directory that must never be written to or read from. Covered: path traversal (..,
absolute paths, symlinked directories, symlinked targets), script file reads outside the root,
oversized and malformed frames, unknown methods and bad params, notifications, render-size
limits, failure without residue (no partial files, scene unchanged after a refused call),
cancellation (not supported: reported, and the server must stay correct), and that
`tx reset` keeps the confinement.
"""
import json, os, select, subprocess, sys, tempfile, time

B = os.path.abspath(sys.argv[1])
CMD = ["node", B] if B.endswith(".mjs") else [B]
results = []


def check(name, ok, detail=""):
    results.append((name, bool(ok), detail))
    print(("PASS " if ok else "FAIL ") + name + (f"  [{detail}]" if detail and not ok else ""))


class Server:
    def __init__(self, root, extra_args=()):
        env = {k: v for k, v in os.environ.items() if k not in ("SOLIDA_BOOLEAN", "FORMA_MCP_ROOT", "FORMA_MCP_LOG")}
        self.p = subprocess.Popen([*CMD, "--root", root, *extra_args], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, cwd=tempfile.gettempdir(), env=env)
        self.buf = b""
        self.id = 0

    def send_raw(self, data: bytes):
        self.p.stdin.write(data)
        self.p.stdin.flush()

    def read(self, timeout=60):
        end = time.time() + timeout
        while b"\n" not in self.buf:
            left = end - time.time()
            if left <= 0:
                return None
            r, _, _ = select.select([self.p.stdout], [], [], left)
            if not r:
                return None
            chunk = os.read(self.p.stdout.fileno(), 1 << 20)
            if not chunk:
                return None
            self.buf += chunk
        line, self.buf = self.buf.split(b"\n", 1)
        return json.loads(line)

    def call(self, method, params=None, timeout=60):
        self.id += 1
        msg = {"jsonrpc": "2.0", "id": self.id, "method": method}
        if params is not None:
            msg["params"] = params
        self.send_raw((json.dumps(msg) + "\n").encode())
        return self.read(timeout)

    def tool(self, name, args, timeout=60):
        r = self.call("tools/call", {"name": name, "arguments": args}, timeout)
        res = (r or {}).get("result", {})
        return bool(res.get("isError")), (res.get("content") or [{}])[0].get("text", "")

    def alive(self):
        r = self.call("ping", timeout=10)
        return r is not None and r.get("result") == {}

    def close(self):
        try:
            self.p.stdin.close()
        except Exception:
            pass
        try:
            self.p.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.p.kill()


def tree(d):
    out = set()
    for base, dirs, files in os.walk(d):
        for n in dirs + files:
            out.add(os.path.relpath(os.path.join(base, n), d))
    return out


def fresh():
    t = tempfile.mkdtemp(prefix="solida-mcp-adv-")
    root, outside = os.path.join(t, "root"), os.path.join(t, "outside")
    os.makedirs(root)
    os.makedirs(outside)
    with open(os.path.join(outside, "secret.stl"), "w") as f:
        f.write("solid s\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid s\n")
    with open(os.path.join(outside, "victim.txt"), "w") as f:
        f.write("untouched")
    return t, root, outside


BOX = "p = box(1,1,1)"

# --- 1. Path traversal and symlink escapes on export -----------------------------------------
t, root, outside = fresh()
os.symlink(outside, os.path.join(root, "link_dir"))
os.symlink(os.path.join(outside, "victim.txt"), os.path.join(root, "victim.glb"))
s = Server(root)
check("initialize", (s.call("initialize", {}) or {}).get("result", {}).get("serverInfo", {}).get("name") == "forma-mcp")
s.tool("eval", {"code": BOX})
before_outside = tree(outside)
for label, path in [("dot-dot", "../outside/x.glb"), ("nested dot-dot", "a/../../outside/x.glb"),
                    ("absolute outside", os.path.join(outside, "abs.glb")), ("symlinked dir", "link_dir/x.glb"),
                    ("symlink target", "victim.glb"), ("directory as target", "."), ("NUL byte", "x\u0000.glb")]:
    err, text = s.tool("export", {"path": path})
    check(f"export refuses {label}", err and "ERR" in text, text[:120])
check("nothing written outside the root", tree(outside) == before_outside)
with open(os.path.join(outside, "victim.txt"), "rb") as f:
    check("symlink target content untouched", f.read() == b"untouched")
err, text = s.tool("export", {"path": "sub/ok.glb"})
okp = os.path.join(root, "sub", "ok.glb")
check("export inside the root works", not err and os.path.exists(okp) and os.path.getsize(okp) > 0, text[:120])
err, text = s.tool("export", {"path": os.path.join(root, "abs_ok.stl")})
check("absolute path inside the root works", not err and os.path.exists(os.path.join(root, "abs_ok.stl")), text[:120])
alias = os.path.join(t, "alias_of_root")  # like macOS /var -> /private/var
os.symlink(root, alias)
err, text = s.tool("export", {"path": os.path.join(alias, "via_alias.stl")})
check("absolute path through a symlinked alias of the root works", not err and os.path.exists(os.path.join(root, "via_alias.stl")), text[:160])
alias_out = os.path.join(t, "alias_of_outside")
os.symlink(outside, alias_out)
err, text = s.tool("export", {"path": os.path.join(alias_out, "x.stl")})
check("absolute path through a symlinked alias of another directory is refused", err and not os.path.exists(os.path.join(outside, "x.stl")), text[:160])
check("no temporary files left", not any(".solida-tmp-" in p for p in tree(root)), str(tree(root)))

# --- 2. Script reads outside the root --------------------------------------------------------
for label, code in [("load ../", 'q = load("../outside/secret.stl")'), ("load absolute", f'q = load("{os.path.join(outside, "secret.stl")}")'),
                    ("load via symlinked dir", 'q = load("link_dir/secret.stl")')]:
    err, text = s.tool("eval", {"code": code})
    # Native: the import root check ("escapes" / "cannot resolve"). Node + WASM: the file is never
    # handed to the module, which has no filesystem of its own ("disabled in sandboxed mode").
    check(f"script refuses {label}", err and any(k in text for k in ("escapes", "cannot resolve", "disabled in sandboxed mode")), text[:160])
s.close()

# --- 3. Refused calls leave no residue -------------------------------------------------------
t, root, outside = fresh()
s = Server(root)
s.tool("eval", {"code": BOX})
_, insp0 = s.tool("inspect", {})
err, text = s.tool("eval", {"code": "p = box(2,2,2)\nq = box(1,1,1)", "out": ["good.glb", "../outside/bad.glb"]})
_, insp1 = s.tool("inspect", {})
check("eval with one bad out path is refused before running", err and not os.path.exists(os.path.join(root, "good.glb")), text[:120])
check("scene unchanged after the refused eval", insp0 == insp1 and "q:" not in insp1)
err, text = s.tool("eval", {"code": "p = box(1,1,1) | cut(box(2,2,2))", "out": ["empty.glb"]})
check("strict failure writes no file", err and not os.path.exists(os.path.join(root, "empty.glb")), text[:120])
_, insp2 = s.tool("inspect", {})
check("strict failure rolls the scene back", insp2 == insp1)
err, text = s.tool("export", {"paths": ["a.glb", "b.unknownext"]})
leftover = [p for p in tree(root) if ".solida-tmp-" in p]
check("failed export leaves no temporary file", not leftover, str(leftover))
check("nothing written outside the root (residue checks)", tree(outside) == {"secret.stl", "victim.txt"})

# --- 4. Limits and malformed input -----------------------------------------------------------
err, text = s.tool("export", {"path": "big.png", "size": 100000})
check("render size above the limit is refused", err and "size" in text and not os.path.exists(os.path.join(root, "big.png")), text[:120])
err, text = s.tool("export", {"path": "tiny.png", "size": 0})
check("render size 0 is refused", err, text[:120])
s.send_raw(b'{"jsonrpc":"2.0","id":99,"method":"ping","params":"' + b"x" * (17 << 20) + b'"}\n')
r = s.read(timeout=120)
check("oversized frame answered with an error, not processed", r is not None and r.get("error", {}).get("code") == -32600 and r.get("id") is None, str(r)[:160])
check("server alive after the oversized frame", s.alive())
s.send_raw(b"{not json\n")
r = s.read(timeout=20)
check("malformed JSON gives a parse error", r is not None and r.get("error", {}).get("code") == -32700)
s.send_raw(b"[" * 100000 + b"\n")
r = s.read(timeout=20)
check("deeply nested JSON gives a parse error", r is not None and r.get("error", {}).get("code") == -32700)
s.send_raw(b"\xff\xfe garbage\n")
r = s.read(timeout=20)
check("invalid UTF-8 gives a parse error", r is not None and "error" in r)
check("server alive after malformed frames", s.alive())
r = s.call("no/such/method")
check("unknown method -32601", r is not None and r.get("error", {}).get("code") == -32601)
err, text = s.tool("no_such_tool", {})
check("unknown tool is an error", err)
err, text = s.tool("eval", {"code": 42})
check("wrong argument type is an error", err)
r = s.call("tools/call", {"arguments": {}})
check("missing tool name is an error", r is not None and r.get("result", {}).get("isError") is True)
s.send_raw((json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n").encode())
check("notification gets no response", s.alive())  # the next line read is the ping's answer

# --- 5. Cancellation (not supported by this server) -----------------------------------------
heavy = "h = sphere(1, segs=96)" + "".join(f" | cut(sphere(0.2, segs=24), at=({0.9*((i%5)-2)/2},{0.9*((i//5)-2)/2},0.95))" for i in range(25))
s.id += 1
hid = s.id
s.send_raw((json.dumps({"jsonrpc": "2.0", "id": hid, "method": "tools/call", "params": {"name": "eval", "arguments": {"code": heavy}}}) + "\n").encode())
s.send_raw((json.dumps({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": hid, "reason": "test"}}) + "\n").encode())
r = s.read(timeout=120)
check("cancel: request still answered exactly once (cancellation is not supported; the eval runs to completion)",
      r is not None and r.get("id") == hid, str(r)[:120])
check("server alive and consistent after the cancel notification", s.alive())

# --- 6. tx reset keeps the confinement -------------------------------------------------------
s.tool("tx", {"action": "reset"})
err, text = s.tool("eval", {"code": 'q = load("../outside/secret.stl")'})
check("after tx reset, reads outside the root are still refused", err, text[:120])
s.close()

# --- 7. --no-fs disables script file reads entirely ------------------------------------------
t, root, outside = fresh()
with open(os.path.join(root, "inside.stl"), "w") as f:
    f.write(open(os.path.join(outside, "secret.stl")).read())
s = Server(root, ["--no-fs"])
err, text = s.tool("eval", {"code": 'q = load("inside.stl")'})
check("--no-fs refuses even files inside the root", err and "disabled" in text, text[:120])
s.close()

failed = [n for n, ok, _ in results if not ok]
print(f"\n{len(results) - len(failed)}/{len(results)} checks passed")
sys.exit(1 if failed else 0)
