# Solida for local workers

Solida is built for any agent that can either speak MCP over stdio or run a shell command and read
JSON. Nothing here needs network access, an API key or a GPU. Everything below uses the native
binaries from `cargo build --locked --release` (exact boolean kernel). The Node entry points in
`bin/` load `wasm/forma.wasm`; the copy in the repository is still upstream's old-kernel build
(it reports no build identity, and `audit/mcp_smoke.py` fails on it). CI rebuilds it from source.

## 1. Clients that speak MCP (Claude Code, including Claude Code pointed at a local Ollama model)

Project-scoped `.mcp.json` in the folder the agent works in (absolute path to your build):

```json
{
  "mcpServers": {
    "solida": { "command": "/ABS/PATH/solida/target/release/forma-mcp" }
  }
}
```

or, from that folder: `claude mcp add solida -- /ABS/PATH/solida/target/release/forma-mcp`.

The server exposes four tools (`eval`, `inspect`, `tx`, `export`).

File access is confined to the server root: `--root DIR`, or `FORMA_MCP_ROOT`, or the directory the
client starts the server in. Export paths and script `load()` files must resolve inside it: `..`,
absolute paths elsewhere and symlinks leading out are refused, an export never writes through a
symlink, and outputs are written to a temporary file and renamed into place. `--no-fs` turns off
script file reads altogether. Requests are limited to 16 MB per line and renders to 4096 px.

Tool calls run in a separate worker process that holds the scene, so a call can be stopped:

- `notifications/cancelled` for the running call kills the worker at once; no response is sent for
  that request (as the MCP spec asks), and a cancel for a queued request drops it;
- `--call-timeout-ms N` (default 120000, 0 = none) stops a call that runs longer and answers it
  with an error;
- `--mem-limit-mb N` (default 4096, 0 = none) stops a call whose memory goes over the budget.
  Native: the worker's heap is capped (allocations beyond it fail). Node: the worker's resident
  memory growth during the call is sampled every 100 ms.

A stopped call leaves nothing running and writes no file afterwards; its temporary export files
are removed. The scene is rebuilt in a fresh worker by replaying the earlier `eval` scripts and
`tx` actions (no file output), so it is the scene from before the stopped call. A replay re-reads
files that scripts `load()`; if one changed in between, the rebuilt part follows the new file.
After a restart, the `sync:` render/export markers may show as stale until the next export.
`serverInfo.solida.isolated_calls` is `true` when this applies.

Example with a fixed root and a session journal:

```json
{ "mcpServers": { "solida": { "command": "/ABS/PATH/solida/target/release/forma-mcp",
  "args": ["--root", "/ABS/PATH/work", "--log", "/ABS/PATH/work/solida.jsonl"] } } }
```

Which build answered: the MCP `initialize` reply carries `serverInfo.solida = {commit, kernel}`;
`forma version --json` prints the same for the CLI. Check a server without any client:
`python3 audit/mcp_smoke.py /ABS/PATH/solida/target/release/forma-mcp --expect-commit <commit>`
(every line PASS, exit 0); `python3 audit/mcp_adversarial.py <same path>` runs the path, frame,
limit, cancel and budget checks.

## 2. Workers without MCP (a plain local model behind your own harness)

Give the model the language once, then let it write scripts that your harness runs:

```sh
forma spec                      # about 1.5 KB: the whole Forma-Pipe language
forma spec --topic scene        # optional topics: deform, curves, uv, remesh, scene
```

Run a script and read one JSON object from stdout:

```sh
forma eval --json --strict part.forma            # or pipe the script in with "-"
forma eval --json --strict --out part.glb --render part.png part.forma
```

| Exit code | Meaning | stdout |
| --- | --- | --- |
| 0 | ok | `{"ok":true,"parts":{name:{volume, watertight, genus, bbox_min, bbox_max, tags, ...}},"warnings":[...],"text":"..."}` |
| 3 | strict mode refused the result (non-manifold, self-intersecting, empty, ...) | `{"ok":false,"error":"line N: invariant violation on 'name': ..."}` |
| 1 | the script did not parse or run, or an export failed | `{"ok":false,"error":"..."}` |
| 2 | bad command-line usage | message on stderr |

`text` is a compact human-readable summary (about 80 tokens) that can be fed straight back to the
model. `--no-strict` keeps whatever the script produced and reports problems as warnings; an empty
result is then `ok:true` with the warning `part 'x' is empty`.

For constrained decoding with llama.cpp, vLLM or XGrammar: `forma spec --gbnf > forma_pipe.gbnf`.
(Ollama takes a JSON schema, not a GBNF grammar, so this does not apply to it.)

## 3. Safety notes for unattended workers

- `--no-fs` disables script-level file imports; `--allow-import-dir DIR` allows only one folder.
- Outputs (`--out`, `--render`, MCP `export`) are ordinary file writes. Run the worker in its own
  folder or container; the MCP server is not a sandbox.
- `SOLIDA_BOOLEAN=legacy` switches back to the old kernel (native only). Leave it unset.
