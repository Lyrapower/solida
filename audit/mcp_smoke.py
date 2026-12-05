"""Stdio smoke test of the native MCP server, as a local worker would drive it.

usage: python3 audit/mcp_smoke.py <forma-mcp binary | bin/forma-mcp.mjs> [--expect-commit SHA] [--allow-dirty]

Checks: initialize, tools/list (eval, inspect, tx, export), a strict eval of the issue #190
three-box union with a GLB written in the same call, a strict eval that must be refused (empty
result), and a non-strict eval whose empty result is reported as empty. Exit 0 only if all hold.
"""
import json, os, subprocess, sys, tempfile

args = sys.argv[1:]
B = os.path.abspath(args[0])
CMD = ["node", B] if B.endswith(".mjs") else [B]
expect = args[args.index("--expect-commit") + 1] if "--expect-commit" in args else None
allow_dirty = "--allow-dirty" in args
env = {k: v for k, v in os.environ.items() if k not in ("SOLIDA_BOOLEAN", "SOLIDA_CHAIN_CACHE")}  # the server runs in a temp dir, so a relative path would not resolve
work = tempfile.mkdtemp(prefix='solida-mcp-')
fail3 = "p = box(1.5,2,2) | move(3.75,1.5,3)\n  | add(box(1,2,1.5), at=(2.5,3.5,1.25))\n  | add(box(2,1,2), at=(2.5,1,2))"
msgs = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "0"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "eval", "arguments": {"code": fail3, "strict": True, "out": ["p.glb"]}}},
    {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "eval", "arguments": {"code": "q = box(2,2,2) | cut(box(2,2,2))", "strict": True}}},
    {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "eval", "arguments": {"code": "e = box(2,2,2) | intersect(box(2,2,2) | move(3,0,0))", "strict": False}}},
]
r = subprocess.run(CMD, input="\n".join(json.dumps(m) for m in msgs) + "\n", capture_output=True, text=True, cwd=work, timeout=60, env=env)
res = {j["id"]: j for j in map(json.loads, r.stdout.splitlines()) if "id" in j}
text = lambda i: res[i]["result"]["content"][0]["text"]
info = res[1]["result"]["serverInfo"]
sol = info.get("solida") or {}
commit = str(sol.get("commit", ""))
bare = commit[:-6] if commit.endswith("-dirty") else commit
print(f"server: {info.get('name')} {info.get('version')} commit={commit} kernel={sol.get('kernel')} binary={B}")
checks = {
    "initialize": info["name"] == "forma-mcp",
    "build identity: exact kernel": sol.get("kernel") == "exact",
    "build identity: commit": len(bare) == 40 and all(c in "0123456789abcdef" for c in bare)
    and (allow_dirty or not commit.endswith("-dirty")) and (expect is None or bare == expect),
    "tools": [t["name"] for t in res[2]["result"]["tools"]] == ["eval", "inspect", "tx", "export"],
    "fail3 strict ok, vol 12.5": not res[3]["result"].get("isError") and "vol=12.500" in text(3) and "WT=ok" in text(3),
    "glb written": os.path.exists(os.path.join(work, "p.glb")) and os.path.getsize(os.path.join(work, "p.glb")) > 0,
    "strict refuses empty": res[4]["result"].get("isError") is True and "empty result" in text(4),
    "non-strict reports empty": not res[5]["result"].get("isError") and "is empty" in text(5),
}
for k, v in checks.items():
    print(("PASS " if v else "FAIL ") + k)
sys.exit(0 if all(checks.values()) else 1)
