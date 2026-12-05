# Solida for local workers

Solida is built for any agent that can either speak MCP over stdio or run a shell command and read
JSON. Nothing here needs network access, an API key or a GPU. Everything below uses the native
binaries from `cargo build --locked --release` (exact boolean kernel). The Node entry points in
`bin/` load `wasm/forma.wasm`, which is still the old tolerance kernel until it is rebuilt.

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

The server exposes four tools (`eval`, `inspect`, `tx`, `export`). Exports are written relative to
the server's working directory. Optional session journal: add `"args": ["--log", "/ABS/PATH/solida.jsonl"]`.

Check it without any client: `python3 audit/mcp_smoke.py /ABS/PATH/solida/target/release/forma-mcp`
must print six PASS lines and exit 0.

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
