//! solida v0.1 regressions for the exact boolean backend (`crates/forma-core/src/boolean/exact.rs`).
//!
//! Each test names the defect it guards. They run on the default kernel (exact); with
//! `SOLIDA_BOOLEAN=legacy` the tolerance kernel is used and the tests that pin exact behaviour are
//! skipped, so the upstream suite can still be run against the old kernel for comparison.

use forma_core::invariants::MeshInvariants;
use forma_core::Scene;
use forma_lang::{eval_script, Dialect};

fn legacy() -> bool {
    matches!(std::env::var("SOLIDA_BOOLEAN").as_deref(), Ok("legacy"))
}

fn eval(strict: bool, src: &str) -> Result<(forma_core::Observation, Scene), String> {
    let mut s = Scene::new();
    s.strict_manifold = strict;
    let obs = eval_script(&mut s, Dialect::Pipe, src)?;
    Ok((obs, s))
}

fn vol(s: &Scene, part: &str) -> f64 {
    MeshInvariants::compute(s.get_part(part).expect("part")).volume
}

/// Astra's analytic matrix (audit/boolean-oracle.mjs, truth table v3): two equal cubes of
/// half-width `s`, the second moved by `d x s` along x, combined by add / cut / intersect.
/// Tolerance is the truth table's: max(1e-13 s^3, 1e-6 x smallest positive feature volume).
/// Guards: near-contact false successes (d = 1.999999 / 2.000001) of the tolerance kernel.
#[test]
fn analytic_cube_matrix_matches_exact_volumes_and_set_identities() {
    if legacy() {
        return;
    }
    for s in [0.001f64, 1.0, 1000.0] {
        for d in [0.0f64, 0.5, 1.0, 1.999999, 2.0, 2.000001, 3.0] {
            let cube = 8.0 * s.powi(3);
            let ov = (2.0 - d).max(0.0) * 4.0 * s.powi(3);
            let feature = [cube, ov, cube - ov]
                .into_iter()
                .filter(|v| *v > 0.0)
                .fold(f64::INFINITY, f64::min);
            let tol = (1e-13 * s.powi(3)).max(1e-6 * feature);
            let mut got = [0.0f64; 3];
            for (k, (op, exp)) in [
                ("add", 2.0 * cube - ov),
                ("cut", cube - ov),
                ("intersect", ov),
            ]
            .into_iter()
            .enumerate()
            {
                let src = format!(
                    "a = box({w},{w},{w}) | {op}(box({w},{w},{w}) | move({m},0,0))",
                    w = 2.0 * s,
                    m = d * s
                );
                // Kernel-level result: no strict rollback, so an exactly empty result is observable.
                let (obs, sc) =
                    eval(false, &src).unwrap_or_else(|e| panic!("s={s} d={d} {op}: {e}"));
                assert!(obs.ok, "s={s} d={d} {op}: not ok: {:?}", obs.warnings);
                let v = vol(&sc, "a");
                got[k] = v;
                if exp == 0.0 {
                    assert_eq!(
                        v, 0.0,
                        "s={s} d={d} {op}: exact result is empty, got volume {v}"
                    );
                    assert!(
                        obs.warnings.iter().any(|w| w.contains("is empty")),
                        "{:?}",
                        obs.warnings
                    );
                } else {
                    assert!(
                        (v - exp).abs() <= tol,
                        "s={s} d={d} {op}: expected {exp}, got {v} (tol {tol})"
                    );
                }
            }
            assert!(
                (got[0] + got[2] - 2.0 * cube).abs() <= 2.0 * tol,
                "s={s} d={d}: union + intersection"
            );
            assert!(
                (got[1] + got[2] - cube).abs() <= 2.0 * tol,
                "s={s} d={d}: difference + intersection"
            );
        }
    }
}

/// Strict mode keeps refusing an empty result (agent-facing contract), and says why.
#[test]
fn strict_mode_still_rejects_an_empty_result() {
    let Err(e) = eval(true, "a = box(2,2,2) | cut(box(2,2,2))") else {
        panic!("strict must reject an empty result");
    };
    assert!(e.contains("empty result"), "{e}");
}

/// Without strict mode an empty result is a result, not an invalid solid.
#[test]
fn empty_result_is_reported_as_empty_not_invalid() {
    if legacy() {
        return;
    }
    let (obs, _) = eval(
        false,
        "a = box(2,2,2) | intersect(box(2,2,2) | move(3,0,0))",
    )
    .unwrap();
    assert!(obs.ok, "{:?}", obs.warnings);
    assert!(
        obs.warnings.iter().any(|w| w.contains("'a' is empty")),
        "{:?}",
        obs.warnings
    );
    assert!(
        !obs.warnings.iter().any(|w| w.contains("invalid solid")),
        "{:?}",
        obs.warnings
    );
    assert!(obs.text.contains("WT=empty"), "{}", obs.text);
}

/// Decimal inputs that touch on paper miss by an ulp in f64 (1.11 - 0.74 = 0.3700000000000001).
/// Before the coordinate weld the exact kernel kept the 1e-16 gap and strict mode rejected the
/// part as self-intersecting (fuzz seed 3, case 124).
#[test]
fn decimal_face_contact_fuses_into_one_solid() {
    if legacy() {
        return;
    }
    let src = "p = box(0.74,0.74,0.37) | move(1.11,2.59,2.405)
  | add(box(1.48,1.11,1.48), at=(1.85,2.035,1.11))
  | add(box(1.11,1.11,0.74), at=(0.555,0.555,2.59))
  | add(box(1.48,1.48,0.37), at=(1.48,2.96,0.185))";
    let (obs, s) = eval(true, src).unwrap_or_else(|e| panic!("{e}"));
    assert!(obs.ok);
    let inv = MeshInvariants::compute(s.get_part("p").unwrap());
    assert!(inv.is_valid_solid(), "{inv:?}");
    // Exact volume by cell decomposition (box_fuzz.py): 4.356158.
    assert!((inv.volume - 4.356158).abs() < 1e-9, "{}", inv.volume);
    // The slab and the block above it share a face: they are one shell, not two pressed together.
    assert!(inv.components < 4, "{inv:?}");
}

/// The smallest failing input of upstream issue #190: rejected as non-manifold by the tolerance
/// kernel. Coplanar faces leave a flap in the exact result; the flap scan + rebuild removes it.
#[test]
fn coplanar_three_box_union_is_a_valid_solid() {
    if legacy() {
        return;
    }
    let src = "p = box(1.5,2,2) | move(3.75,1.5,3)
  | add(box(1,2,1.5), at=(2.5,3.5,1.25))
  | add(box(2,1,2), at=(2.5,1,2))";
    let (obs, s) = eval(true, src).unwrap_or_else(|e| panic!("{e}"));
    assert!(obs.ok);
    let inv = MeshInvariants::compute(s.get_part("p").unwrap());
    assert!(inv.is_valid_solid(), "{inv:?}");
    assert!((inv.volume - 12.5).abs() < 1e-12, "{}", inv.volume);
}

/// Two unit boxes touching along one edge: the exact answer is two solids meeting at that edge,
/// volume exactly 2, nothing moved (the tolerance kernel merged them and shifted the bbox ~2e-5).
#[test]
fn edge_contact_keeps_volume_and_bbox_exact() {
    if legacy() {
        return;
    }
    let (_, s) = eval(true, "p = box(1,1,1) | add(box(1,1,1), at=(1,1,0))")
        .unwrap_or_else(|e| panic!("{e}"));
    let m = s.get_part("p").unwrap();
    let inv = MeshInvariants::compute(m);
    assert_eq!(inv.volume, 2.0);
    let bb = m.aabb();
    assert_eq!((bb.max.x, bb.max.y, bb.max.z), (1.5, 1.5, 0.5));
    assert_eq!((bb.min.x, bb.min.y, bb.min.z), (-0.5, -0.5, -0.5));
}

/// Boxes that share a whole face: their intersection is empty (a zero-thickness skin is not a
/// solid), their union is one box.
#[test]
fn shared_face_intersection_is_empty_and_union_is_one_box() {
    if legacy() {
        return;
    }
    let (obs, s) = eval(
        false,
        "a = box(1,1,1) | intersect(box(1,1,1) | move(1,0,0))",
    )
    .unwrap();
    assert!(obs.ok);
    assert_eq!(vol(&s, "a"), 0.0);
    let (_, s) = eval(true, "a = box(1,1,1) | add(box(1,1,1), at=(1,0,0))")
        .unwrap_or_else(|e| panic!("{e}"));
    let inv = MeshInvariants::compute(s.get_part("a").unwrap());
    assert!(
        inv.is_valid_solid() && inv.components == 1 && inv.genus == 0,
        "{inv:?}"
    );
    assert_eq!(inv.volume, 2.0);
}

/// Per-face tags ride through the exact kernel: the cut faces carry the tool's tag.
#[test]
fn tags_survive_the_exact_kernel() {
    let (obs, _) =
        eval(true, "flange = box(4, 2, 0.4) | cut(cyl(0.5, 1))").unwrap_or_else(|e| panic!("{e}"));
    assert!(obs.ok);
    for t in ["top", "bottom", "front", "back", "left", "right"] {
        assert!(
            obs.text.contains(&format!("{t}(")),
            "missing tag {t}: {}",
            obs.text
        );
    }
}

/// An intersection whose result is a solid with a zero-thickness skin attached along an edge: the
/// tool overlaps the upright arm of an L and only touches the top face of the lying arm. Without
/// the flap scan + rebuild the skin stayed attached, the part still passed strict mode
/// (WT=ok, NM=0) and its bounding box reached x = 2 instead of x = 1.
#[test]
fn attached_zero_thickness_skin_is_removed() {
    if legacy() {
        return;
    }
    let src = "p = box(2,1,1) | move(1,0.5,0.5)
  | add(box(1,1,1), at=(0.5,0.5,1.5))
  | intersect(box(1.5,1,1) | move(1.25,0.5,1.5))";
    let (obs, s) = eval(true, src).unwrap_or_else(|e| panic!("{e}"));
    assert!(obs.ok);
    let m = s.get_part("p").unwrap();
    let inv = MeshInvariants::compute(m);
    assert!(inv.is_valid_solid() && inv.components == 1, "{inv:?}");
    assert!((inv.volume - 0.5).abs() < 1e-12, "{}", inv.volume);
    let bb = m.aabb();
    assert_eq!(
        (bb.min.x, bb.max.x, bb.min.z, bb.max.z),
        (0.5, 1.0, 1.0, 2.0),
        "skin left attached: {bb:?}"
    );
    assert!(
        (inv.surface_area - 4.0).abs() < 1e-12,
        "area {}",
        inv.surface_area
    );
}
