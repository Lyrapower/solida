//! Upstream boolean bug reports, as regressions for the exact kernel.
//!
//! Each test reproduces the script of a wrong-nebula/forma issue (#5, #8, #104, #116, #127, #193)
//! and checks what the issue says the right answer is. Volumes are checked against quantities
//! that do not come from a boolean (a primitive's own mesh volume times a depth, or a set
//! identity across separate runs), so a kernel cannot pass by being consistently wrong.
//! Skipped under `SOLIDA_BOOLEAN=legacy`, which still fails several of them.

use forma_core::invariants::MeshInvariants;
use forma_core::Scene;
use forma_lang::{eval_script, Dialect};

fn legacy() -> bool {
    matches!(std::env::var("SOLIDA_BOOLEAN").as_deref(), Ok("legacy"))
}

fn run(src: &str) -> Scene {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src)
        .unwrap_or_else(|e| panic!("{e}\n--- script ---\n{src}"));
    s
}

fn inv(s: &Scene, part: &str) -> MeshInvariants {
    MeshInvariants::compute(s.get_part(part).expect("part"))
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / a.abs().max(b.abs()).max(1e-300)
}

/// #5: six shallow cuts breaking through a curved rim; batched and as six pipe ops.
#[test]
fn issue_5_six_rim_breaking_cuts_batched_and_sequential() {
    if legacy() {
        return;
    }
    let pts = [
        (0.58, 0.0),
        (0.29, 0.502),
        (-0.29, 0.502),
        (-0.58, 0.0),
        (-0.29, -0.502),
        (0.29, -0.502),
    ];
    let at = pts
        .iter()
        .map(|(x, y)| format!("({x}, {y}, 0)"))
        .collect::<Vec<_>>()
        .join(", ");
    let batched = run(&format!(
        "p = cyl(0.6, 0.5, segs=48) | cut(cyl(0.25, 1)) | cut(cyl(0.05, 0.7), at=[{at}])"
    ));
    let seq_ops: String = pts
        .iter()
        .map(|(x, y)| format!(" | cut(cyl(0.05, 0.7), at=({x}, {y}, 0))"))
        .collect();
    let sequential = run(&format!(
        "p = cyl(0.6, 0.5, segs=48) | cut(cyl(0.25, 1)){seq_ops}"
    ));
    let (a, b) = (inv(&batched, "p"), inv(&sequential, "p"));
    for i in [&a, &b] {
        assert!(
            i.is_valid_solid() && i.components == 1 && i.genus == 1,
            "{i:?}"
        );
    }
    assert!(
        rel(a.volume, b.volume) < 1e-12,
        "{} vs {}",
        a.volume,
        b.volume
    );
    // Disjoint notches: together they remove the sum of what each removes alone. (Each alone,
    // not one times six: the positions sit on slightly different radii and facets.)
    let body = inv(&run("p = cyl(0.6, 0.5, segs=48) | cut(cyl(0.25, 1))"), "p").volume;
    let removed: f64 = pts
        .iter()
        .map(|(x, y)| body - inv(&run(&format!("p = cyl(0.6, 0.5, segs=48) | cut(cyl(0.25, 1)) | cut(cyl(0.05, 0.7), at=({x}, {y}, 0))")), "p").volume)
        .sum();
    assert!(
        rel(body - a.volume, removed) < 1e-9,
        "{} vs {removed}",
        body - a.volume
    );
}

/// #8: a row of 8 (and 20) through-holes in one batched cut.
#[test]
fn issue_8_row_of_holes_in_one_batch() {
    if legacy() {
        return;
    }
    let hole_area = inv(&run("h = cyl(0.2, 1)"), "h").volume; // height 1: volume = cross-section area
    for n in [8usize, 20] {
        let at = (0..n)
            .map(|i| format!("({}, -4, 0)", -4.5 + 0.45 * i as f64))
            .collect::<Vec<_>>()
            .join(",");
        let p = inv(
            &run(&format!("p = box(10,10,0.5) | cut(cyl(0.2,1), at=[{at}])")),
            "p",
        );
        assert!(p.is_valid_solid() && p.genus == n as i64, "n={n}: {p:?}");
        let expected = 50.0 - n as f64 * hole_area * 0.5;
        assert!(
            rel(p.volume, expected) < 1e-12,
            "n={n}: {} vs {expected}",
            p.volume
        );
    }
}

/// #104 (1): chains of 24 blind holes drilled one after another into one face of a board,
/// seeded positions (the issue's failing seeds were 14 and 18 of its own generator).
#[test]
fn issue_104_blind_hole_chains_in_a_board() {
    if legacy() {
        return;
    }
    // 25-sided rod of radius 4, turned a quarter about z as in the issue; depth 9 from z = 100.
    let rod_area = inv(&run("h = cyl(4, 1, segs=25) | rot(0, 0, 90)"), "h").volume;
    for seed in [14u64, 18, 116, 131] {
        let mut state = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut pts: Vec<(f64, f64)> = Vec::new();
        while pts.len() < 24 {
            let (x, y) = (28.0 + 544.0 * next(), 10.0 + 540.0 * next());
            if pts.iter().all(|&(px, py)| (px - x).hypot(py - y) > 9.0) {
                pts.push((x, y));
            }
        }
        let ops: String = pts
            .iter()
            .map(|(x, y)| {
                format!("\n  | cut(cyl(4, 18, segs=25) | rot(0, 0, 90), at=({x:.6}, {y:.6}, 100))")
            })
            .collect();
        let src = format!("board = box(564, 560, 18) | move(300, 280, 109){ops}");
        let b = inv(&run(&src), "board");
        assert!(
            b.is_valid_solid() && b.genus == 0 && b.components == 1,
            "seed {seed}: {b:?}"
        );
        let expected = 564.0 * 560.0 * 18.0 - 24.0 * rod_area * 9.0;
        assert!(
            rel(b.volume, expected) < 1e-12,
            "seed {seed}: {} vs {expected}",
            b.volume
        );
    }
}

/// #104 (2): two faceted rounds of the same radius, the second turned by a fraction of a degree,
/// intersected. Checked with |A∩B| + |A∪B| = |A| + |B| across four separate runs.
#[test]
fn issue_104_faceted_rounds_intersected() {
    if legacy() {
        return;
    }
    for (na, nb, turn) in [(120, 120, 0.1), (123, 127, 0.3), (128, 121, 0.0)] {
        let a = format!("cone(450, 450, 100, segs={na})");
        let b = format!("cone(450, 450, 300, segs={nb}) | rot(0, 0, {turn})");
        let s = run(&format!(
            "a = {a}\nb = {b}\ni = {a} | intersect({b})\nu = {a} | add({b})"
        ));
        let (va, vb, vi, vu) = (
            inv(&s, "a").volume,
            inv(&s, "b").volume,
            inv(&s, "i"),
            inv(&s, "u"),
        );
        assert!(
            vi.is_valid_solid() && vu.is_valid_solid(),
            "{na}/{nb}: {vi:?} {vu:?}"
        );
        assert!(
            rel(vi.volume + vu.volume, va + vb) < 1e-12,
            "{na}/{nb}/{turn}"
        );
    }
}

/// #116: the lattice mast with tube braces (the box-brace mast is in audit_regressions.rs).
#[test]
fn issue_116_tube_brace_mast_six_tiers() {
    if legacy() {
        return;
    }
    let (t, a, h) = (0.6f64, 5.0f64, 8.0f64);
    let tiers = 6usize;
    let mut parts = Vec::new();
    for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)] {
        parts.push(format!(
            "box({t}, {t}, {}, at=({}, {}, 0), z0=0)",
            tiers as f64 * h,
            sx * a,
            sy * a
        ));
    }
    for k in 0..tiers {
        let zc = k as f64 * h + h / 2.0;
        for face in 0..4 {
            for s in [1.0, -1.0] {
                parts.push(format!(
                    "tube([({}, {a}, {}), ({a}, {a}, {})], r={}) | rot(0, 0, {})",
                    -a,
                    zc - s * h / 2.0,
                    zc + s * h / 2.0,
                    t / 2.0,
                    90 * face
                ));
            }
            parts.push(format!(
                "box({}, {t}, {t}, at=(0, {a}, {})) | rot(0, 0, {})",
                2.0 * a,
                (k + 1) as f64 * h,
                90 * face
            ));
        }
    }
    let mut src: Vec<String> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| format!("_b{i} = {p}"))
        .collect();
    src.push(format!(
        "mast = _b0{}",
        (1..parts.len())
            .map(|i| format!(" | add(_b{i})"))
            .collect::<String>()
    ));
    let m = inv(&run(&src.join("\n")), "mast");
    assert!(m.is_valid_solid() && m.components == 1, "{m:?}");
}

/// #127 (open upstream): two far-apart sphere cuts on a hollow sphere; then the lamp shade it
/// came from, 282 holes on a Fibonacci sphere.
#[test]
fn issue_127_hollow_sphere_with_holes() {
    if legacy() {
        return;
    }
    let shell = "sphere(150, segs=96) | cut(sphere(146, segs=96))";
    let h1 = "(27.019099381420435, -140.73012566119922, 37.0)";
    let h2 = "(128.77727803391915, -64.51117005739926, 34.04)";
    let s = run(&format!(
        "units(\"mm\")\nv = {shell} | cut(sphere(10.5, segs=16), at=[{h1}, {h2}])\nv0 = {shell}\nv1 = {shell} | cut(sphere(10.5, segs=16), at={h1})\nv2 = {shell} | cut(sphere(10.5, segs=16), at={h2})"
    ));
    let v = inv(&s, "v");
    assert!(
        v.is_valid_solid() && v.components == 1 && v.genus == 1,
        "{v:?}"
    );
    let (v0, v1, v2) = (
        inv(&s, "v0").volume,
        inv(&s, "v1").volume,
        inv(&s, "v2").volume,
    );
    // Disjoint holes: each removes the same volume alone as together.
    assert!(
        rel(v0 - v.volume, (v0 - v1) + (v0 - v2)) < 1e-9,
        "{} {} {} {}",
        v0,
        v1,
        v2,
        v.volume
    );

    let n = 282usize;
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    let at = (0..n)
        .map(|i| {
            let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let r = (1.0 - z * z).sqrt();
            let th = golden * i as f64;
            format!(
                "({:.9}, {:.9}, {:.9})",
                148.0 * r * th.cos(),
                148.0 * r * th.sin(),
                148.0 * z
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let lamp = inv(
        &run(&format!(
            "units(\"mm\")\nv = {shell} | cut(sphere(10.5, segs=16), at=[{at}])"
        )),
        "v",
    );
    assert!(
        lamp.is_valid_solid() && lamp.components == 1 && lamp.genus == n as i64 - 1,
        "{lamp:?}"
    );
}

/// #193: 20 x 20 holes as one nested-array cutter (failed --strict) and as 20 chained row cuts.
#[test]
fn issue_193_four_hundred_holes_both_forms() {
    if legacy() {
        return;
    }
    let nested = inv(
        &run("_h = cyl(0.03, 0.2, segs=16) | move(-0.95,-0.95,0) | array(20,(0.1,0,0)) | array(20,(0,0.1,0))\npanel = box(2, 2, 0.05) | cut(_h)"),
        "panel",
    );
    let rows: String = (0..20)
        .map(|r| format!("\n  | cut(cyl(0.03, 0.2, segs=16), at=[(-0.950+0.100*i, {:.3}, 0) for i in range(20)])", -0.95 + 0.1 * r as f64))
        .collect();
    let chained = inv(&run(&format!("panel = box(2, 2, 0.05){rows}")), "panel");
    let hole_area = inv(&run("h = cyl(0.03, 1, segs=16)"), "h").volume;
    for p in [&nested, &chained] {
        assert!(p.is_valid_solid() && p.genus == 400, "{p:?}");
        assert!(
            rel(p.volume, 0.2 - 400.0 * hole_area * 0.05) < 1e-12,
            "{}",
            p.volume
        );
    }
}
