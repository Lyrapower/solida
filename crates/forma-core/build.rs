//! Records which source commit this build came from, so a binary, the WASM module and the MCP
//! server can say what they are (`forma version --json`, MCP `serverInfo.solida`). CI passes the
//! commit in SOLIDA_COMMIT; otherwise it is read from git; "unknown" when neither is available.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SOLIDA_COMMIT");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs/heads");
    println!("cargo:rerun-if-changed=../../.git/index");
    // Any source edit re-runs this script, so the dirty mark below is current.
    println!("cargo:rerun-if-changed=../../crates");
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    let commit = std::env::var("SOLIDA_COMMIT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
        })
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or_else(|| "unknown".to_string());
    // Built from a tree with uncommitted changes to tracked files: say so.
    let dirty = std::env::var("SOLIDA_COMMIT").is_err()
        && Command::new("git")
            .args(["status", "--porcelain", "--untracked-files=no"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .is_some_and(|o| !o.stdout.is_empty());
    let suffix = if dirty { "-dirty" } else { "" };
    println!("cargo:rustc-env=SOLIDA_BUILD_COMMIT={commit}{suffix}");
}
