#!/bin/bash
# Fetch meshbool at the compared commit and let Cargo link it as a Rust library.
set -euo pipefail
cd "$(dirname "$0")"
[ -d meshbool ] || git clone -q https://github.com/BorgerLand/meshbool meshbool
git -C meshbool checkout -q 28d29259978beb73c703fcbd9ad26172962be1ec
sed -i.bak 's/^crate-type = \["staticlib"\]$/crate-type = ["rlib"]/' meshbool/Cargo.toml
grep -n '^crate-type' meshbool/Cargo.toml
