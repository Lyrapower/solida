//! Table-driven geometric edge cases for the exact kernel.
//!
//! Every `tests/cases/*.tsv` file is a table of cases: id, kind, expected shells, expected genus
//! (`-` = not pinned), expected volume, relative volume tolerance, script. The expected values are
//! computed without the engine (`audit/tangency/cases.py` writes `tangency.tsv` from polygon areas
//! and exact binary fractions; CI checks the table is up to date). Adding a case is one row.
//!
//! Each case is evaluated at kernel level (no strict rollback) and judged like
//! `audit/tangency/run_cases.py`: a valid, watertight solid with the expected volume, shell count
//! and (where pinned) genus. Cases of kind `intent` are right for the input but probably not what a
//! modeller meant (docs/solida-known-issues.md); for those the pinned shells/genus record what the
//! kernel does today, so a change in that behaviour shows up here and has to be made on purpose.
//! All failures are collected and reported together. With `SOLIDA_BOOLEAN=legacy` the table is
//! skipped: the tolerance kernel is known to fail several rows (see the README results table).

use forma_core::invariants::MeshInvariants;
use forma_core::Scene;
use forma_lang::{eval_script, Dialect};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
struct Case {
    file: String,
    id: String,
    kind: String,
    shells: usize,
    genus: Option<i64>,
    volume: f64,
    rel_tol: f64,
    script: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Got {
    ok: bool,
    watertight: bool,
    shells: usize,
    genus: i64,
    volume: f64,
}

fn parse_table(file: &str, text: &str) -> Result<Vec<Case>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.splitn(7, '\t').collect();
        let at = |what: &str| format!("{file}:{}: bad {what}: {line:?}", n + 1);
        if f.len() != 7 {
            return Err(at("row (want 7 tab-separated fields)"));
        }
        let volume: f64 = f[4].parse().map_err(|_| at("volume"))?;
        let rel_tol: f64 = f[5].parse().map_err(|_| at("rel_tol"))?;
        if !(volume.is_finite() && volume > 0.0 && rel_tol > 0.0 && rel_tol < 1e-3) {
            return Err(at("volume or rel_tol (volume > 0, 0 < rel_tol < 1e-3)"));
        }
        if f[1] != "exact" && f[1] != "intent" {
            return Err(at("kind (exact | intent)"));
        }
        out.push(Case {
            file: file.to_string(),
            id: f[0].to_string(),
            kind: f[1].to_string(),
            shells: f[2].parse().map_err(|_| at("shells"))?,
            genus: if f[3] == "-" {
                None
            } else {
                Some(f[3].parse().map_err(|_| at("genus"))?)
            },
            volume,
            rel_tol,
            script: f[6].to_string(),
        });
    }
    Ok(out)
}

/// None when the result is right; otherwise what is wrong, in one line.
fn judge(c: &Case, g: &Got) -> Option<String> {
    let mut wrong = Vec::new();
    if !g.ok {
        return Some("refused or failed".into());
    }
    if !g.watertight {
        wrong.push("not watertight".to_string());
    }
    let rel = (g.volume - c.volume).abs() / c.volume;
    if !(g.volume.is_finite() && rel <= c.rel_tol) {
        wrong.push(format!(
            "volume {:.17} (expected {:.17}, rel err {rel:.2e} > {:.0e})",
            g.volume, c.volume, c.rel_tol
        ));
    }
    if g.shells != c.shells {
        wrong.push(format!("{} shells (expected {})", g.shells, c.shells));
    }
    if let Some(e) = c.genus {
        if g.genus != e {
            wrong.push(format!("genus {} (expected {e})", g.genus));
        }
    }
    (!wrong.is_empty()).then(|| wrong.join("; "))
}

fn run(c: &Case) -> Result<Got, String> {
    let mut s = Scene::new();
    s.strict_manifold = false;
    let obs = eval_script(&mut s, Dialect::Pipe, &c.script)?;
    let part = s
        .get_part("p")
        .map_err(|e| format!("no part named p: {e:?}"))?;
    let m = MeshInvariants::compute(part);
    Ok(Got {
        ok: obs.ok,
        watertight: m.watertight,
        shells: m.components,
        genus: m.genus,
        volume: m.volume,
    })
}

fn tables() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .collect();
    v.sort();
    v
}

#[test]
fn every_edge_case_table_passes_on_the_exact_kernel() {
    if matches!(std::env::var("SOLIDA_BOOLEAN").as_deref(), Ok("legacy")) {
        return;
    }
    let mut cases = Vec::new();
    for p in tables() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&p).unwrap();
        cases.extend(parse_table(&name, &text).unwrap_or_else(|e| panic!("{e}")));
    }
    assert!(
        cases.len() >= 14,
        "expected the tangency table and more, found {} cases",
        cases.len()
    );
    let mut ids = std::collections::BTreeSet::new();
    let mut failures = Vec::new();
    for c in &cases {
        assert!(ids.insert(c.id.clone()), "duplicate case id {}", c.id);
        match run(c) {
            Err(e) => failures.push(format!("{} [{}] {}: error: {e}", c.file, c.kind, c.id)),
            Ok(g) => {
                if let Some(w) = judge(c, &g) {
                    failures.push(format!("{} [{}] {}: {w}", c.file, c.kind, c.id));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n  {}",
        failures.len(),
        cases.len(),
        failures.join("\n  ")
    );
}

// The harness has to be able to fail: these check the parser and the judge on wrong answers.

fn case(volume: f64, rel_tol: f64, shells: usize, genus: Option<i64>) -> Case {
    Case {
        file: "t".into(),
        id: "t".into(),
        kind: "exact".into(),
        shells,
        genus,
        volume,
        rel_tol,
        script: String::new(),
    }
}

#[test]
fn judge_rejects_each_kind_of_wrong_answer() {
    let c = case(8.0 - 4.0 * 2f64.powi(-30), 1e-13, 1, Some(0));
    let right = Got {
        ok: true,
        watertight: true,
        shells: 1,
        genus: 0,
        volume: c.volume,
    };
    assert_eq!(judge(&c, &right), None);
    // A kernel that skipped the 2^-30 cut: within 1e-9, outside the case's own 1e-13.
    assert!(judge(
        &c,
        &Got {
            volume: 8.0,
            ..right
        }
    )
    .unwrap()
    .contains("volume"));
    assert!(judge(
        &case(c.volume, 1e-9, 1, Some(0)),
        &Got {
            volume: 8.0,
            ..right
        }
    )
    .is_none());
    assert!(judge(&c, &Got { shells: 2, ..right })
        .unwrap()
        .contains("shells"));
    assert!(judge(&c, &Got { genus: 64, ..right })
        .unwrap()
        .contains("genus"));
    assert!(judge(
        &c,
        &Got {
            watertight: false,
            ..right
        }
    )
    .unwrap()
    .contains("watertight"));
    assert!(judge(
        &c,
        &Got {
            volume: f64::NAN,
            ..right
        }
    )
    .unwrap()
    .contains("volume"));
    assert!(judge(&c, &Got { ok: false, ..right }).is_some());
    // Genus not pinned: any genus passes.
    assert_eq!(
        judge(&case(c.volume, 1e-13, 1, None), &Got { genus: 32, ..right }),
        None
    );
}

#[test]
fn parser_rejects_malformed_rows() {
    let ok = "# comment\nid\texact\t2\t-\t16.0\t1e-09\tp = box(2,2,2)\n";
    let v = parse_table("t", ok).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!((v[0].shells, v[0].genus, v[0].volume), (2, None, 16.0));
    for bad in [
        "id\texact\t2\t-\t16.0\tp = box(2,2,2)", // missing tolerance
        "id\tmaybe\t2\t-\t16.0\t1e-09\tp = box(2,2,2)", // unknown kind
        "id\texact\ttwo\t-\t16.0\t1e-09\tp = box(2,2,2)", // shells not a number
        "id\texact\t2\t-\tNaN\t1e-09\tp = box(2,2,2)", // volume not finite
        "id\texact\t2\t-\t16.0\t0.5\tp = box(2,2,2)", // tolerance too loose to mean anything
    ] {
        assert!(parse_table("t", bad).is_err(), "{bad}");
    }
}
