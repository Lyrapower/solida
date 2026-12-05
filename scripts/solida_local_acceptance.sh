#!/bin/bash
# solida local acceptance (route B): build the exact source named in MANIFEST.json from the git
# bundle next to it, then test, smoke the MCP server and enforce the truth-table gate.
#
#   bash solida_local_acceptance.sh [target-dir]        (default target-dir: ~/solida-acceptance)
#
# Needs an existing Rust toolchain (cargo), git and python3. It installs nothing; cargo fetches
# crates from crates.io. Expect a few minutes of full CPU for the build and the test suite.
# Every stage writes a full log under <target-dir>/logs-<UTC time>/. The final "ACCEPTANCE PASSED"
# line and the usable binary paths are printed only when every stage passed; any failure exits
# non-zero with the stage name.
#
# Write scope: everything goes under <target-dir>. The checkout, the build (CARGO_TARGET_DIR is
# ignored), cargo's download cache (CARGO_HOME=<target-dir>/cargo-home, so ~/.cargo is not
# touched), temporary files of the tests and MCP checks (TMPDIR=<target-dir>/tmp) and the logs.
# Python writes no bytecode caches. The Rust toolchain itself (rustup's ~/.rustup, or Homebrew's)
# is only read. Deleting <target-dir> removes everything this script made.
set -Eeuo pipefail
umask 022

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
D=${1:-$HOME/solida-acceptance}
MANIFEST="$HERE/MANIFEST.json"
STAGE="start"
fail() { echo "ACCEPTANCE FAILED at stage: $STAGE${1:+ ($1)}" >&2; echo "logs: ${LOGS:-none}" >&2; exit 1; }
trap 'fail "exit $? at line $LINENO"' ERR

# The engine is always measured on the exact kernel; nothing in the caller's environment may
# switch it back.
unset SOLIDA_BOOLEAN SOLIDA_CHAIN_CACHE SOLIDA_COMMIT
# The build goes into the checkout, whatever the caller's cargo settings say.
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
export PYTHONDONTWRITEBYTECODE=1

STAGE="preflight"
command -v cargo >/dev/null 2>&1 || { echo "NO_RUST: cargo not found. Install nothing; report back." >&2; exit 10; }
command -v git >/dev/null 2>&1 || fail "git not found"
command -v python3 >/dev/null 2>&1 || fail "python3 not found"
[ -f "$MANIFEST" ] || fail "MANIFEST.json not next to this script"
read_manifest() { python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$MANIFEST" "$1"; }
COMMIT=$(read_manifest commit)
BUNDLE="$HERE/$(read_manifest bundle)"
BUNDLE_SHA=$(read_manifest bundle_sha256)
[ -f "$BUNDLE" ] || fail "bundle $BUNDLE missing"
sha256() { if command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1; else sha256sum "$1" | cut -d' ' -f1; fi; }
[ "$(sha256 "$BUNDLE")" = "$BUNDLE_SHA" ] || fail "bundle sha256 does not match MANIFEST.json"
if [ -e "$D/solida" ]; then echo "EXISTS: $D/solida already exists; nothing was changed." >&2; exit 11; fi
mkdir -p "$D"
LOGS="$D/logs-$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -p "$LOGS" "$D/cargo-home" "$D/tmp"
# Keep cargo's downloads and every temporary file inside the target directory. rustup's proxies
# find their toolchains through RUSTUP_HOME (default ~/.rustup), which is only read; pin it so
# moving CARGO_HOME does not change which toolchain is used.
if [ -z "${RUSTUP_HOME:-}" ] && [ -d "$HOME/.rustup" ]; then export RUSTUP_HOME="$HOME/.rustup"; fi
export CARGO_HOME="$D/cargo-home" TMPDIR="$D/tmp"
{ echo "manifest commit: $COMMIT"; echo "bundle: $BUNDLE"; echo "bundle sha256: $BUNDLE_SHA"; cargo -V; rustc -V; uname -a
  echo "CARGO_HOME=$CARGO_HOME TMPDIR=$TMPDIR RUSTUP_HOME=${RUSTUP_HOME:-unset}"; } > "$LOGS/00-preflight.log" 2>&1

STAGE="clone"
git clone -q -b "$(read_manifest branch)" "$BUNDLE" "$D/solida" > "$LOGS/01-clone.log" 2>&1
cd "$D/solida"
HEAD=$(git rev-parse HEAD)
[ "$HEAD" = "$COMMIT" ] || fail "bundle HEAD $HEAD is not the manifest commit $COMMIT"
[ -z "$(git status --porcelain)" ] || fail "checkout is not clean"
echo "HEAD $HEAD (clean)" >> "$LOGS/01-clone.log"

STAGE="build"
cargo build --locked --release > "$LOGS/02-build.log" 2>&1
VERSION_JSON=$(target/release/forma version --json)
echo "$VERSION_JSON" > "$LOGS/03-version.json"
python3 -I - "$VERSION_JSON" "$COMMIT" <<'PY' || fail "binary does not report the manifest commit on the exact kernel"
import json, sys
v = json.loads(sys.argv[1])
sys.exit(0 if v.get("kernel") == "exact" and v.get("commit") == sys.argv[2] else 1)
PY

STAGE="tests"
cargo test --locked --release --workspace > "$LOGS/04-tests.log" 2>&1
grep -E '^test result' "$LOGS/04-tests.log" | awk '{p+=$4; f+=$6} END {print "passed", p, "failed", f}' >> "$LOGS/04-tests.log"

STAGE="mcp-smoke"
python3 -I -B audit/mcp_smoke.py target/release/forma-mcp --expect-commit "$COMMIT" > "$LOGS/05-mcp-smoke.log" 2>&1

# The MCP adversarial checks run here, on this machine's build: path confinement, frames and
# limits, cancel, time and memory budgets. A CI result is not a substitute.
STAGE="mcp-adversarial"
python3 -I -B audit/mcp_adversarial.py target/release/forma-mcp > "$LOGS/06-mcp-adversarial.log" 2>&1

STAGE="truth-table"
python3 -I -B audit/export_observations.py target/release/forma kernel "$LOGS/obs-kernel.json" > "$LOGS/07-export.log" 2>&1
python3 -I -B audit/truth-table-v3/box_gate.py "$LOGS/obs-kernel.json" --report "$LOGS/ev-kernel.json" --html "$LOGS/truth-table-kernel.html" --enforce > "$LOGS/08-gate.log" 2>&1

STAGE="hashes"
{ sha256 target/release/forma | sed 's/$/  forma/'; sha256 target/release/forma-mcp | sed 's/$/  forma-mcp/'; } > "$LOGS/09-SHA256SUMS"

trap - ERR
echo "ACCEPTANCE PASSED: commit $COMMIT, kernel exact"
echo "  tests:   $(tail -1 "$LOGS/04-tests.log")"
echo "  MCP adversarial: $(grep -E 'checks passed' "$LOGS/06-mcp-adversarial.log" | tail -1)"
echo "  binary:  $D/solida/target/release/forma"
echo "  MCP:     $D/solida/target/release/forma-mcp"
echo "  sha256:  $LOGS/09-SHA256SUMS"
echo "  logs:    $LOGS"
