# How to connect AI agents (MCP, CLI, GBNF, and Sandboxes)

Use this guide to connect an AI coding agent, cloud VM, or local LLM to Forma over MCP, shell CLI, grammar-constrained decoding, or an air-gapped sandbox zip.

## Option A: Connect via MCP (recommended for interactive agents)

Forma exposes a stdio JSON-RPC 2.0 MCP server (`protocolVersion: "2024-11-05"`) with four tools (`eval`, `inspect`, `tx`, `export`) totaling `721` `o200k` tokens.

### Checkout-local setup (recommended for Solida)

Clone the fork and enter its root:

```bash
git clone https://github.com/Lyrapower/solida.git
cd solida
```

For clients using a JSON `mcpServers` object, such as Claude Code or Cursor, replace the example path with the absolute path to this checkout:

```json
{
  "mcpServers": {
    "solida": {
      "command": "node",
      "args": ["/absolute/path/to/solida/bin/forma-mcp.mjs"]
    }
  }
}
```

If the client cannot locate Node, use its absolute executable path. Codex uses its own CLI/TOML configuration. To register the same local server:

```bash
codex mcp add solida -- node /absolute/path/to/solida/bin/forma-mcp.mjs
```

See the [Codex MCP documentation](https://learn.chatgpt.com/docs/extend/mcp?surface=cli) for client-specific configuration. No npm install is required for the checked-in WASM entry point; use Node.js 18+.

**Upstream distribution:** `npx -y -p forma-3d forma-3d-mcp` starts the separately published upstream package. It does not verify this checkout.

### Native Rust binary setup (`forma-mcp`)

If you built the native workspace (`cargo build --release`), point the client at this checkout’s `target/release/forma-mcp` for lower startup latency (both `forma-mcp` and `forma-3d-mcp` support `.blend` export whenever Blender is installed locally):

```json
{
  "mcpServers": {
    "forma": {
      "command": "/absolute/path/to/solida/target/release/forma-mcp"
    }
  }
}
```

### Verify the MCP server over stdio

This is a quick **server-only probe**, not a complete MCP client handshake. Send two requests to see whether the server answers:

```bash
printf '%s\n%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' \
  | node bin/forma-mcp.mjs
```

Run from the Solida checkout root. A real client must send `initialize` with `protocolVersion`, `capabilities`, and `clientInfo`, wait for a compatible response, then send `notifications/initialized` before `tools/list` ([MCP lifecycle](https://modelcontextprotocol.org/specification/2024-11-05/basic/lifecycle)). Expected probe result: two JSON-RPC response lines where `id: 2` lists `eval`, `inspect`, `tx`, and `export`. For the existing full subprocess smoke, including the three-part scene and single-part control from actual exported geometry, run `npm test` in the checkout. This is not an interoperability test of every GUI client.

## Token-efficient agent sessions (batching, checkpoints, and progressive topic specs)

1. **Batch complete parts or assemblies into 1–2 `eval` calls** with `{"code": "...", "strict": true}`. Scalar variables persist across MCP `eval` calls (and roll back with `tx`), `def name(p1, p2=default) = expr` and `[expr for i in range(n)]` avoid repetitive code, `_`-prefixed mesh variables (`_tmp = ...`) stay local without polluting `scene.parts`, and `del("name")` removes obsolete parts. If any statement fails or violates watertightness (`WT!=ok`, `NM>0`, `NaN`, or degenerate volume), Forma automatically rolls back both geometry and scalars.
2. **Use checkpoints selectively.** Because `eval` already auto-rolls back on error, only call `tx` with `{"action": "checkpoint", "tag": "base"}` before genuinely exploratory edits you may want to discard even if they succeed. Revert with `{"action": "rollback", "tag": "base"}` or step back one evaluation with `{"action": "undo"}`.
3. **Load specialized operators on demand** without bloating the base system prompt by calling `inspect` with a `topic` argument:
   - `{"topic": "deform"}`: `solidify`, `deform("bend"|"twist"|"taper"|"curve"|"lattice")`.
   - `{"topic": "curves"}`: `bezier`, `nurbs`, `extrude2d(..., holes=...)`, `sweep`.
   - `{"topic": "uv"}` (alias `"normals"`): `smooth`, `flat`, `unwrap`, `decimate`.
   - `{"topic": "remesh"}`: `remesh`, `bisect`, `load`.
   - `{"topic": "scene"}`: multi-part scene export & rendering (`export(..., scene: true)` for `.glb`, `.blend`, `.png`, and `.svg`), `_tmp` locals, and `del("name")`.
4. **Preview once and export:** Call `export` with `{"path": "preview.png", "scene": true, "size": 512}` (or `{"path": "blueprint.svg", "scene": true}`) to visually verify all named scene parts together with their materials — no dummy boolean-merged assembly needed — then export the final asset (`{"path": "model.glb"}`, `{"path": "model.blend"}`, or `{"path": "scene.glb", "scene": true}`).

## Option B: Drive Forma from a shell-capable agent or VM (`boat.dev`, E2B, Modal)

Agents with terminal access (Claude Code, Codex, `boat.dev`, E2B, Modal, Daytona) can use the drop-in [`SKILL.md`](../../SKILL.md) file directly with no MCP configuration:

1. Copy [`SKILL.md`](../../SKILL.md) into your agent's skill directory (or keep it at the repository root).
2. Instruct the agent to fetch the compiled language reference once with `node bin/forma.mjs spec` from the checkout (or the locally built native `forma spec`) and run every script through `eval --strict`.
3. Inspect the exit code in automation: `0` means valid geometry, `3` means strict invariant failure (`WT!=ok` or `NM>0`).

## Option C: Air-gapped / no-network sandboxes (ChatGPT VM & Custom GPTs)

In offline containers without outbound internet (such as ChatGPT Code Interpreter), upload `forma-sandbox-linux-x86_64.zip` from GitHub Releases (contains static `musl` `forma`, zero-dep [`sandbox/forma.py`](../../sandbox/forma.py), and `SKILL.md`):

```python
import sys, zipfile
zipfile.ZipFile("/mnt/data/forma-sandbox-linux-x86_64.zip").extractall("/tmp/forma_kit")
sys.path.insert(0, "/tmp/forma_kit")
import forma

print(forma.eval_pipe(
    "flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))",
    out="/mnt/data/flange.glb",
    render="/mnt/data/flange.png",
))
```

`sandbox/forma.py` automatically copies the binary out of `noexec` mounts (such as `/mnt/data`) to `/tmp/forma` with `chmod 0755`.

## Option D: Constrain local LLMs with the GBNF grammar

For `llama.cpp`, `vLLM`, or `XGrammar`, export the embedded `Forma-Pipe` grammar directly from the CLI:

```bash
node bin/forma.mjs spec --gbnf > forma_pipe.gbnf
```

Pass `forma_pipe.gbnf` to your local sampler (for example `--grammar-file forma_pipe.gbnf` in `llama-cli` / `llama-server`) so the model emits syntactically valid `Forma-Pipe` statements on every generation.

## Related references

- [Reference: MCP, JS/TS, and HTTP APIs](../reference/apis.md)
- [Reference: Language, units, and formats](../reference/language-and-formats.md)
