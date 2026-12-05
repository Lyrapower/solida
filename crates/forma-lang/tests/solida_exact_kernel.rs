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

/// Connected shells of a part (faces sharing a vertex), each with its signed volume (relative to
/// its own centre) and bounding box. Independent of the kernel's own shell code.
fn components(m: &forma_core::PolyMesh) -> Vec<(f64, forma_core::math::Aabb)> {
    let mut parent: Vec<usize> = (0..m.verts.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for f in &m.faces {
        for w in f.verts.windows(2) {
            let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
            parent[a] = b;
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for (fi, f) in m.faces.iter().enumerate() {
        let r = find(&mut parent, f.verts[0]);
        groups.entry(r).or_default().push(fi);
    }
    let mut out: Vec<(f64, forma_core::math::Aabb)> = groups
        .values()
        .map(|faces| {
            let mut bb = forma_core::math::Aabb::empty();
            for &fi in faces {
                for &v in &m.faces[fi].verts {
                    bb.include(m.verts[v]);
                }
            }
            let c = bb.center();
            let mut vol = 0.0;
            for &fi in faces {
                for [a, b, d] in m.triangulate_face(fi) {
                    let (p0, p1, p2) = (m.verts[a] - c, m.verts[b] - c, m.verts[d] - c);
                    vol += p0.dot(p1.cross(p2)) / 6.0;
                }
            }
            (vol, bb)
        })
        .collect();
    out.sort_by(|x, y| x.0.abs().total_cmp(&y.0.abs()));
    out
}

/// A small separate solid next to a large part, and a small cavity inside it, are real geometry.
/// Before the per-shell skin test both were deleted as "zero volume" (threshold 1e-12 x the whole
/// model's size cubed). Checked per component: count, volume and bounding box.
#[test]
fn small_separate_solid_and_small_cavity_survive_booleans() {
    if legacy() {
        return;
    }
    let (_, s) = eval(
        true,
        "p = box(10,10,10) | add(box(0.0001,0.0001,0.0001), at=(20,0,0))",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let c = components(s.get_part("p").unwrap());
    assert_eq!(c.len(), 2);
    assert!(
        (c[0].0 - 1e-12).abs() < 1e-20,
        "small solid volume {}",
        c[0].0
    );
    assert!(
        (c[0].1.min.x - 19.99995).abs() < 1e-12 && (c[0].1.max.x - 20.00005).abs() < 1e-12,
        "{:?}",
        c[0].1
    );
    assert!((c[1].0 - 1000.0).abs() < 1e-9);

    let (_, s) = eval(true, "p = box(10,10,10) | cut(box(0.0001,0.0001,0.0001))")
        .unwrap_or_else(|e| panic!("{e}"));
    let c = components(s.get_part("p").unwrap());
    assert_eq!(c.len(), 2, "outer shell + cavity");
    assert!(
        (c[0].0 + 1e-12).abs() < 1e-20,
        "cavity volume {} (negative: inside-out shell)",
        c[0].0
    );
    assert!((c[0].1.max.x - 0.00005).abs() < 1e-15, "{:?}", c[0].1);
}

/// The analytic cube matrix far from the origin: moved by 1000 the answers are unchanged; at
/// 1e7, where the weld distance (4 ulp) exceeds the 1e-9 slab of the half-width 0.001 case, the
/// boolean must refuse or keep the slab, never silently weld it shut.
#[test]
fn cube_matrix_away_from_the_origin() {
    if legacy() {
        return;
    }
    for x0 in [1000.0f64, 1e7] {
        for s in [0.001f64, 1.0] {
            let d = 1.999999f64;
            let ov = (2.0 - d) * 4.0 * s.powi(3);
            let src = format!(
                "a = box({w},{w},{w}) | move({x0},0,0) | intersect(box({w},{w},{w}) | move({m},0,0))",
                w = 2.0 * s,
                m = x0 + d * s
            );
            match eval(false, &src) {
                Ok((obs, sc)) => {
                    let v = vol(&sc, "a");
                    // Either the slab is there with its volume (within float resolution at x0) or
                    // the run failed loudly; an ok run with the slab gone is the forbidden case.
                    let res = 4.0 * f64::EPSILON * (x0 + 2.0 * s) * 4.0 * s * s;
                    assert!(
                        obs.ok && (v - ov).abs() <= res.max(1e-6 * ov),
                        "x0={x0} s={s}: slab {ov}, got {v}"
                    );
                }
                Err(e) => assert!(
                    x0 >= 1e7 && e.contains("weld distance"),
                    "x0={x0} s={s}: {e}"
                ),
            }
        }
    }
}

fn eval_part(src: &str) -> (Scene, MeshInvariants) {
    let mut s = Scene::new();
    s.strict_manifold = true;
    eval_script(&mut s, Dialect::Pipe, src).unwrap_or_else(|e| panic!("{e}"));
    let inv = MeshInvariants::compute(s.get_part("p").expect("part p"));
    (s, inv)
}

/// A run of consecutive adds then cuts is evaluated as one boolean per run (exact kernel). The
/// result must equal the analytic answer piece by piece, and every face must carry the last
/// op's id.
#[test]
fn batched_add_and_cut_runs_match_the_analytic_result() {
    if legacy() {
        return;
    }
    let (mut s, inv) = eval_part(
        "p = box(1,1,1) | add(box(1,1,1), at=(0.5,0,0)) | add(box(1,1,1), at=(1,0,0))
  | cut(box(0.2,2,2), at=(0.25,0,0)) | cut(box(0.2,2,2), at=(1.0,0,0))",
    );
    // x from -0.5 to 1.5, minus the slabs [0.15,0.35] and [0.9,1.1]: three pieces.
    assert!(inv.is_valid_solid(), "{inv:?}");
    let c = components(s.get_part("p").expect("part p"));
    assert_eq!(c.len(), 3, "{c:?}");
    let mut pieces: Vec<(f64, f64, f64)> = c.iter().map(|(v, bb)| (bb.min.x, bb.max.x, *v)).collect();
    pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
    for ((x0, x1, v), (e0, e1)) in pieces.iter().zip([(-0.5, 0.15), (0.35, 0.9), (1.1, 1.5)]) {
        assert!((x0 - e0).abs() < 1e-12 && (x1 - e1).abs() < 1e-12, "piece x [{x0}, {x1}], want [{e0}, {e1}]");
        assert!((v - (e1 - e0)).abs() < 1e-12, "piece [{e0}, {e1}]: volume {v}, want {}", e1 - e0);
        assert!(*v > 0.0, "a piece is inside out");
    }
    // Every face of the result carries the id of the last op.
    let next = s.next_op();
    let ids: std::collections::BTreeSet<u32> = s.get_part("p").expect("part p").faces.iter().map(|f| f.op_id).collect();
    assert_eq!(ids.into_iter().collect::<Vec<_>>(), vec![next - 1]);
}

/// Batched cuts that leave cavities, and batched adds that leave separate small solids, far from
/// the origin and at mixed scale: an 8-unit cube at x = 1024 with two unit cavities, a 1/4 and a
/// 1/64 cavity, plus two separate 1/64 cubes. Every coordinate is a power-of-two multiple, so
/// each shell's volume and box is exact in f64; each shell is checked on its own, cavities by
/// sign (inside-out shells have negative volume).
#[test]
fn batched_cavities_and_small_solids_far_from_origin_per_shell() {
    if legacy() {
        return;
    }
    let (s, inv) = eval_part(
        "p = box(8,8,8) | move(1024,0,0)
  | cut(box(1,1,1), at=(1022,0,0)) | cut(box(1,1,1), at=(1026,0,0))
  | cut(box(0.25,0.25,0.25), at=(1024,0,0)) | cut(box(0.015625,0.015625,0.015625), at=(1024,2,2))
  | add(box(0.015625,0.015625,0.015625), at=(1040,0,0)) | add(box(0.015625,0.015625,0.015625), at=(1040,2,0))",
    );
    assert!(inv.is_valid_solid(), "{inv:?}");
    let c = components(s.get_part("p").expect("part p"));
    let tiny = 0.015625f64.powi(3);
    // (volume, bbox min x, bbox max x), sorted by |volume| like `components`.
    let mut want = vec![
        (-tiny, 1024.0 - 0.0078125, 1024.0 + 0.0078125),
        (tiny, 1040.0 - 0.0078125, 1040.0 + 0.0078125),
        (tiny, 1040.0 - 0.0078125, 1040.0 + 0.0078125),
        (-0.015625, 1023.875, 1024.125),
        (-1.0, 1021.5, 1022.5),
        (-1.0, 1025.5, 1026.5),
        (512.0, 1020.0, 1028.0),
    ];
    let mut got: Vec<(f64, f64, f64)> = c.iter().map(|(v, bb)| (*v, bb.min.x, bb.max.x)).collect();
    let key = |t: &(f64, f64, f64)| (t.0.abs(), t.0.signum(), t.1);
    got.sort_by(|a, b| key(a).partial_cmp(&key(b)).expect("finite"));
    want.sort_by(|a, b| key(a).partial_cmp(&key(b)).expect("finite"));
    assert_eq!(got.len(), want.len(), "shells: {got:?}");
    for (g, w) in got.iter().zip(&want) {
        assert!((g.0 - w.0).abs() <= 1e-15 * w.0.abs().max(1.0) && g.1 == w.1 && g.2 == w.2, "shell {g:?}, want {w:?}");
    }
    let total: f64 = want.iter().map(|w| w.0).sum();
    assert!((inv.volume - total).abs() < 1e-9, "total {} want {total}", inv.volume);
}

/// Overlapping and coplanar tools in one run: the batched result equals the analytic one.
#[test]
fn batched_run_with_overlapping_coplanar_tools_is_exact() {
    if legacy() {
        return;
    }
    // Cutters: x in [-0.3,-0.1], [-0.2,0.0] (overlaps the first), [0.0,0.2] (shares the face x=0
    // with the second), all for z in [0, 0.5] (top face coplanar with the cube's top) and through
    // in y. Removed: x in [-0.3, 0.2] = 0.5 wide, z in [0, 0.5], y 1 deep: 0.25.
    let (_, inv) = eval_part(
        "p = box(1,1,1) | cut(box(0.2,2,0.5), at=(-0.2,0,0.25)) | cut(box(0.2,2,0.5), at=(-0.1,0,0.25))
  | cut(box(0.2,2,0.5), at=(0.1,0,0.25))",
    );
    assert!(inv.is_valid_solid() && inv.components == 1, "{inv:?}");
    assert!((inv.volume - 0.75).abs() < 1e-12, "{}", inv.volume);
    let (_, s2) = eval(
        true,
        "p = box(1,1,1) | cut(box(0.2,2,0.5), at=(-0.2,0,0.25)) | cut(box(0.2,2,0.5), at=(-0.1,0,0.25))
  | cut(box(0.2,2,0.5), at=(0.1,0,0.25))",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let c = components(s2.get_part("p").expect("part p"));
    assert_eq!(c.len(), 1, "one shell, no cavity or stray skin: {c:?}");
    assert!((c[0].0 - 0.75).abs() < 1e-12 && c[0].1.min.x == -0.5 && c[0].1.max.x == 0.5, "{c:?}");
}

/// A run in which no tool touches the part leaves it unchanged without error, and a run that
/// removes everything is refused in strict mode exactly as without batching.
#[test]
fn batched_runs_keep_the_no_op_and_empty_rules() {
    if legacy() {
        return;
    }
    let (_, inv) = eval_part("p = box(1,1,1) | cut(box(0.1,0.1,0.1), at=(5,0,0)) | cut(box(0.1,0.1,0.1), at=(-5,0,0))");
    assert!(inv.is_valid_solid() && (inv.volume - 1.0).abs() < 1e-12, "{inv:?}");
    let mut s = Scene::new();
    s.strict_manifold = true;
    let r = eval_script(&mut s, Dialect::Pipe, "p = box(1,1,1) | cut(box(2,2,1), at=(0,0,0.5)) | cut(box(2,2,1), at=(0,0,-0.5))");
    assert!(r.is_err(), "removing everything in a batched run must fail in strict mode");
}

// --- Tangency classes behind "silent failure" reports on other CAD kernels -------------------
// (ModelRift's CadQuery/OCCT case: a union at exact tangency silently dropped a solid.) Each
// expected value below is computed independently of the engine.

/// Regular `n`-gon of radius `r` (forma's `cyl` cross-section), counter-clockwise.
fn ngon(r: f64, n: usize) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            let a = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
            (r * a.cos(), r * a.sin())
        })
        .collect()
}

fn area(p: &[(f64, f64)]) -> f64 {
    0.5 * (0..p.len()).map(|i| p[i].0 * p[(i + 1) % p.len()].1 - p[(i + 1) % p.len()].0 * p[i].1).sum::<f64>()
}

/// Convex clip (Sutherland-Hodgman) of `s` by `c`, both counter-clockwise.
fn clip(s: &[(f64, f64)], c: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = s.to_vec();
    for i in 0..c.len() {
        let (a, b) = (c[i], c[(i + 1) % c.len()]);
        let side = |p: (f64, f64)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        let inp = std::mem::take(&mut out);
        for j in 0..inp.len() {
            let (p, q) = (inp[j], inp[(j + 1) % inp.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                out.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                let t = sp / (sp - sq);
                out.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
            }
        }
    }
    out
}

/// A 48-segment core added into the exact bore (radius 1) of a 64-segment tube. The two
/// polygons cross at many points; the union is the tube plus the part of the core outside the
/// bore. The legacy kernel reports this as a valid solid with the volume off by 1.6e-5
/// (relative) - a silent failure. Exact: to 1e-12.
#[test]
fn core_into_bore_with_different_tessellation_is_exact() {
    if legacy() {
        return;
    }
    let (outer, bore, core) = (ngon(2.0, 64), ngon(1.0, 64), ngon(1.0, 48));
    let want = 2.0 * (area(&outer) - area(&bore) + area(&clip(&core, &bore)));
    let (_, s) = eval(true, "p = cyl(2, 2, segs=64) | cut(cyl(1, 3, segs=64)) | add(cyl(1, 2, segs=48))")
        .unwrap_or_else(|e| panic!("{e}"));
    let inv = MeshInvariants::compute(s.get_part("p").expect("part p"));
    assert!(inv.is_valid_solid(), "{inv:?}");
    assert!((inv.volume - want).abs() <= 1e-12 * want, "volume {} want {want}", inv.volume);
}

/// Solids that touch only along a line (a box side on a cylinder's silhouette edge) or at a
/// point (a cube touching another at a corner) are a valid result: two shells, each watertight, total volume
/// the sum. The legacy kernel refuses both as non-manifold.
#[test]
fn line_and_point_contact_give_two_valid_shells() {
    if legacy() {
        return;
    }
    let cyl = 0.5 * 64.0 * (2.0 * std::f64::consts::PI / 64.0).sin() * 2.0;
    for (src, want) in [
        ("p = cyl(1, 2, segs=64) | add(box(2,2,2), at=(2,0,0))", cyl + 8.0),
        ("p = box(2,2,2) | add(box(1,1,1), at=(1.5,1.5,1.5))", 9.0),
    ] {
        let (_, s) = eval(true, src).unwrap_or_else(|e| panic!("{src}: {e}"));
        let m = s.get_part("p").expect("part p");
        let inv = MeshInvariants::compute(m);
        assert!(inv.is_valid_solid(), "{src}: {inv:?}");
        let c = components(m);
        assert_eq!(c.len(), 2, "{src}: {c:?}");
        assert!(c.iter().all(|(v, _)| *v > 0.0), "{src}: {c:?}");
        assert!((inv.volume - want).abs() <= 1e-12 * want, "{src}: volume {} want {want}", inv.volume);
    }
}
