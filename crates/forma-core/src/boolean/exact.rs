//! Exact boolean backend (solida): forma's meshes in, manifold-rust's exact kernel, forma's meshes out.
//!
//! manifold-rust (pure Rust port of Manifold, Apache-2.0) decides every orientation with exact,
//! symbolically perturbed predicates, so coplanar, touching and coincident operands need no
//! tolerance snapping or nudged retries inside the kernel. Its output coordinates are f64.
//!
//! Where coordinates can change, and by how much:
//! - Coordinate weld (`weld_coordinates`): a tool coordinate within max(1e-12 x size, 4 ulp) of a
//!   part coordinate on the same axis is moved onto it, never chained; the part's coordinates do
//!   not move. Refused with an error if a tool face would flatten or turn over. Every move is
//!   counted and surfaced as an eval warning.
//! - Origin shift: operands are moved near the origin for the kernel and back; every input
//!   coordinate that passes through comes back bit for bit, new vertices are rounded once.
//! - Checks on the output (flap scan, strict second opinions) use a length tolerance of
//!   1e-9 x part size; they decide, they do not move vertices.
//!
//! Per-face data rides through the kernel as Manifold's per-triangle `face_id`: each input triangle
//! gets the index of its (tag set, lineage, material) record, A's records first, then B's. Every
//! output triangle lies on exactly one input triangle, so its record is looked up afterwards.
use super::{intern_tags, BoolOp};
use crate::mesh::{Face, LineageId, Material, PolyMesh};
use manifold_rust::linalg::Vec3 as V3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error as MfError, MeshGL64};
use smallvec::{smallvec, SmallVec};

#[derive(Clone, Copy)]
struct FaceRec {
    tag_idx: u32,
    lineage: LineageId,
    mat_id: u16,
}

/// Which kernel `boolean_op` uses. `exact` unless `SOLIDA_BOOLEAN=legacy` is set (native only; WASM has
/// no environment and always uses `exact`). Kept so both kernels can be run on identical inputs.
pub(crate) fn use_exact() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        !matches!(std::env::var("SOLIDA_BOOLEAN").as_deref(), Ok("legacy"))
    }
    #[cfg(target_arch = "wasm32")]
    {
        true
    }
}

fn to_meshgl(
    m: &PolyMesh,
    extra_tag: Option<&str>,
    mat_remap: &[u16],
    tag_table: &mut Vec<SmallVec<[String; 2]>>,
    recs: &mut Vec<FaceRec>,
    run_id: u32,
) -> MeshGL64 {
    let mut plane_ids: std::collections::HashMap<(u32, LineageId, u16, [i64; 3], i64), u64> =
        std::collections::HashMap::new();
    let mut g = MeshGL64 {
        num_prop: 3,
        ..Default::default()
    };
    g.vert_properties.reserve(m.verts.len() * 3);
    for v in &m.verts {
        g.vert_properties.extend_from_slice(&[v.x, v.y, v.z]);
    }
    // Faces that carry the same record and lie in the same plane share one face_id, so the kernel
    // treats them as one face: it may then drop the vertices and edges between them, which keeps
    // chains of booleans from piling up triangles. The plane key is quantized at 1e-9 (normal) and
    // 1e-9 of the operand's size (offset); a face whose key lands in a neighbouring bucket just
    // keeps its own id.
    let size = {
        let b = m.aabb().size();
        b.x.max(b.y).max(b.z)
    };
    let q = |x: f64| (x * 1e9).round() as i64;
    for (fi, f) in m.faces.iter().enumerate() {
        let tag_idx = intern_tags(&f.tags, extra_tag, tag_table);
        let mat_id = if mat_remap.is_empty() {
            f.mat_id
        } else {
            mat_remap.get(f.mat_id as usize).copied().unwrap_or(0)
        };
        let n = m.face_normal(fi);
        let rid = if n.len_sq() > 0.5 && size > 0.0 && size.is_finite() {
            let d = n.dot(m.verts[f.verts[0]]) / size;
            let key = (tag_idx, f.lineage, mat_id, [q(n.x), q(n.y), q(n.z)], q(d));
            *plane_ids.entry(key).or_insert_with(|| {
                recs.push(FaceRec {
                    tag_idx,
                    lineage: f.lineage,
                    mat_id,
                });
                (recs.len() - 1) as u64
            })
        } else {
            recs.push(FaceRec {
                tag_idx,
                lineage: f.lineage,
                mat_id,
            });
            (recs.len() - 1) as u64
        };
        for [a, b, c] in m.triangulate_face(fi) {
            g.tri_verts
                .extend_from_slice(&[a as u64, b as u64, c as u64]);
            g.face_id.push(rid);
        }
    }
    g.run_original_id = vec![run_id];
    g
}

/// Weld distance for one boolean: `max(1e-12 x size, 4 ulp of the largest coordinate)`.
fn weld_distance(gs: &[&MeshGL64]) -> f64 {
    let (mut lo, mut hi, mut big) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0f64);
    for g in gs {
        let np = (g.num_prop as usize).max(3);
        for p in g.vert_properties.chunks_exact(np) {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
                big = big.max(p[k].abs());
            }
        }
    }
    let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0f64, f64::max);
    if !(size.is_finite() && size > 0.0) {
        return 0.0;
    }
    (1e-12 * size).max(4.0 * f64::EPSILON * big)
}

/// What the coordinate weld did over one evaluation: coordinates moved and the largest move.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeldReport {
    pub moved: usize,
    pub max_shift: f64,
}

thread_local! {
    static WELD_LOG: std::cell::Cell<WeldReport> = const { std::cell::Cell::new(WeldReport { moved: 0, max_shift: 0.0 }) };
}

/// Returns and clears what the coordinate weld did since the last call (this thread).
pub fn take_weld_report() -> WeldReport {
    WELD_LOG.with(|c| c.replace(WeldReport::default()))
}

/// Coordinate weld, axis by axis. A coordinate of the tool `b` that lies within the weld distance
/// of a coordinate of an anchor (the part, and any tools already welded before it; same axis) is moved onto the nearest such value. Only
/// tool coordinates move, each by at most the weld distance, and never in a chain: the targets
/// are A's own values, which do not move.
///
/// Why: decimal inputs that touch on paper often miss by an ulp in f64 (`1.11 - 0.74` is
/// `0.3700000000000001`). The exact kernel would keep that 1e-16 gap and return two shells
/// separated by it. The weld distance is `max(1e-12 x size, 4 ulp of the largest coordinate)`.
///
/// Contract: if the weld would merge two different coordinates of the tool (a tool feature
/// thinner than the weld distance next to a part face), the boolean fails with an error instead
/// of changing the tool's shape. Every move is counted in [`take_weld_report`].
fn weld_coordinates(anchors: &[&MeshGL64], b: &mut MeshGL64) -> Result<(), String> {
    let mut gs: Vec<&MeshGL64> = anchors.to_vec();
    gs.push(&*b);
    let tol = weld_distance(&gs);
    if tol <= 0.0 {
        return Ok(());
    }
    let np_b = (b.num_prop as usize).max(3);
    let mut report = WeldReport::default();
    let before = b.vert_properties.clone();
    for k in 0..3 {
        let mut av: Vec<f64> = anchors
            .iter()
            .flat_map(|a| a.vert_properties.chunks_exact((a.num_prop as usize).max(3)).map(move |p| p[k]))
            .collect();
        av.sort_by(f64::total_cmp);
        av.dedup();
        let mut bv: Vec<f64> = b.vert_properties.chunks_exact(np_b).map(|p| p[k]).collect();
        bv.sort_by(f64::total_cmp);
        bv.dedup();
        let mut map: std::collections::HashMap<u64, f64> = std::collections::HashMap::new();
        for &v in &bv {
            let i = av.partition_point(|&x| x < v);
            let near = [i.checked_sub(1), Some(i)]
                .into_iter()
                .flatten()
                .filter_map(|j| av.get(j).copied())
                .filter(|&x| (x - v).abs() <= tol)
                .min_by(|x, y| (x - v).abs().total_cmp(&(y - v).abs()));
            if let Some(t) = near {
                if t != v {
                    map.insert(v.to_bits(), t);
                }
            }
        }
        if map.is_empty() {
            continue;
        }
        for p in b.vert_properties.chunks_exact_mut(np_b) {
            if let Some(&t) = map.get(&p[k].to_bits()) {
                report.moved += 1;
                report.max_shift = report.max_shift.max((t - p[k]).abs());
                p[k] = t;
            }
        }
    }
    if report.moved > 0 {
        // Contract: the weld closes gaps between tool and part; it must not change the tool's own
        // shape beyond moving vertices by the weld distance. A tool triangle that the moves make
        // degenerate or turn over means a tool feature thinner than the weld distance: refuse and
        // leave the tool as it was.
        let p = |v: &[f64], i: u64| {
            let o = i as usize * np_b;
            [v[o], v[o + 1], v[o + 2]]
        };
        let normal = |v: &[f64], t: &[u64]| {
            let (p0, p1, p2) = (p(v, t[0]), p(v, t[1]), p(v, t[2]));
            let (u, w) = (
                [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]],
                [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]],
            );
            [
                u[1] * w[2] - u[2] * w[1],
                u[2] * w[0] - u[0] * w[2],
                u[0] * w[1] - u[1] * w[0],
            ]
        };
        for t in b.tri_verts.chunks_exact(3) {
            if t.iter().all(|&i| {
                let o = i as usize * np_b;
                before[o..o + 3] == b.vert_properties[o..o + 3]
            }) {
                continue;
            }
            let (n0, n1) = (normal(&before, t), normal(&b.vert_properties, t));
            let l0 = (n0[0] * n0[0] + n0[1] * n0[1] + n0[2] * n0[2]).sqrt();
            if l0 == 0.0 {
                continue; // degenerate before the weld: not the weld's doing
            }
            let dot = n0[0] * n1[0] + n0[1] * n1[1] + n0[2] * n1[2];
            if dot <= 1e-6 * l0 * l0 {
                let c = p(&before, t[0]);
                b.vert_properties = before;
                return Err(format!(
                    "boolean: welding the tool onto the part (weld distance {tol:.1e}) would flatten or turn over a tool face near ({:.6}, {:.6}, {:.6}); the tool has a feature thinner than the weld distance there. Refusing to change its shape (make the feature thicker, or move the tool)",
                    c[0], c[1], c[2]
                ));
            }
        }
        WELD_LOG.with(|c| {
            let r = c.get();
            c.set(WeldReport {
                moved: r.moved + report.moved,
                max_shift: r.max_shift.max(report.max_shift),
            });
        });
    }
    Ok(())
}

/// Import strictly; if forma handed over a mesh whose vertices are duplicated at seams, weld exactly
/// equal positions and retry; if it is still not a closed manifold (self-overlapping shells, open
/// skins), fall back to manifold-rust's robust soup import, which is also exact.
fn import(g: &MeshGL64) -> Result<Manifold, String> {
    let m = Manifold::from_mesh_gl64(g);
    if m.status() == MfError::NoError {
        return Ok(m);
    }
    let welded = weld_exact(g);
    let m = Manifold::from_mesh_gl64(&welded);
    if m.status() == MfError::NoError {
        return Ok(m);
    }
    let m = Manifold::from_mesh_gl64_robust(&welded);
    if m.status() == MfError::NoError {
        return Ok(m);
    }
    Err(format!(
        "boolean input is not a closed solid ({:?})",
        m.status()
    ))
}

fn weld_exact(g: &MeshGL64) -> MeshGL64 {
    use std::collections::HashMap;
    let mut map: HashMap<[u64; 3], u64> = HashMap::new();
    let mut out = g.clone();
    out.vert_properties.clear();
    let n = g.vert_properties.len() / 3;
    let mut remap = vec![0u64; n];
    for (i, r) in remap.iter_mut().enumerate() {
        let p = &g.vert_properties[i * 3..i * 3 + 3];
        let key = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
        *r = *map.entry(key).or_insert_with(|| {
            let id = (out.vert_properties.len() / 3) as u64;
            out.vert_properties.extend_from_slice(p);
            id
        });
    }
    for t in &mut out.tri_verts {
        *t = remap[*t as usize];
    }
    out
}

pub(crate) fn boolean_exact(
    a: &PolyMesh,
    b: &PolyMesh,
    op: BoolOp,
    b_tag: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    boolean_exact_many(a, &[b], op, b_tag, op_id)
}

/// `A op (T1 ∪ T2 ∪ ..)` for union and difference (with one tool, `A op T`). Exact set algebra
/// makes this equal to applying the tools one at a time: A ∪ t1 ∪ t2 = A ∪ (t1 ∪ t2) and
/// A − t1 − t2 = A − (t1 ∪ t2). Intersection with several tools is a chain and is done by the
/// caller one tool at a time.
pub(crate) fn boolean_exact_many(
    a: &PolyMesh,
    tools: &[&PolyMesh],
    op: BoolOp,
    b_tag: Option<&str>,
    op_id: u32,
) -> Result<PolyMesh, String> {
    if tools.is_empty() || (tools.len() > 1 && op == BoolOp::Intersect) {
        return Err("exact boolean: one tool for intersect, at least one otherwise".into());
    }
    // Material palettes merge exactly as in the legacy kernel, tool by tool.
    let mut merged_mats: Vec<Material> = a.materials.clone();
    let mut remaps: Vec<Vec<u16>> = Vec::with_capacity(tools.len());
    for t in tools {
        let mut remap = Vec::new();
        if !t.materials.is_empty() {
            if merged_mats.is_empty() && !a.faces.is_empty() {
                merged_mats.push(Material::default());
            }
            for bm in &t.materials {
                if let Some(pos) = merged_mats.iter().position(|m| m == bm) {
                    remap.push(pos as u16);
                } else {
                    remap.push(merged_mats.len() as u16);
                    merged_mats.push(bm.clone());
                }
            }
        }
        remaps.push(remap);
    }
    let mut tag_table: Vec<SmallVec<[String; 2]>> = Vec::with_capacity(16);
    let mut recs: Vec<FaceRec> = Vec::with_capacity(a.faces.len() + tools.iter().map(|t| t.faces.len()).sum::<usize>());
    let ids = Manifold::reserve_ids(1 + tools.len() as u32);
    let mut ga = to_meshgl(a, None, &[], &mut tag_table, &mut recs, ids);
    let mut gts: Vec<MeshGL64> = Vec::with_capacity(tools.len());
    for (i, (t, remap)) in tools.iter().zip(&remaps).enumerate() {
        let mut g = to_meshgl(t, b_tag, remap, &mut tag_table, &mut recs, ids + 1 + i as u32);
        // Weld each tool onto everything before it (the part, then earlier tools), exactly as
        // applying the tools one at a time would.
        let anchors: Vec<&MeshGL64> = std::iter::once(&ga).chain(gts.iter()).collect();
        weld_coordinates(&anchors, &mut g)?;
        gts.push(g);
    }
    // Work near the origin. The kernel's own precision (its epsilon) scales with the largest
    // coordinate magnitude, not with the part's size, so a 1e-9 feature at x = 1000 would sit at
    // its precision limit. Shifting all operands by the same vector keeps every coincidence and
    // contact (equal inputs stay equal) and makes the result independent of where the part is.
    let all: Vec<&MeshGL64> = std::iter::once(&ga).chain(gts.iter()).collect();
    let shift = soup_centre(&all);
    // Shifted value -> input value, per axis, so that every input coordinate comes back bit for
    // bit (x - c + c is not always x in floating point). Only new vertices are rounded on the way
    // back.
    let restore = restore_maps(&all, shift);
    shift_soup(&mut ga, shift, -1.0);
    for g in &mut gts {
        shift_soup(g, shift, -1.0);
    }
    let plane_size = std::iter::once(&ga).chain(gts.iter()).map(soup_size).fold(0.0f64, f64::max);
    let shared = shared_planes(std::iter::once(&ga).chain(gts.iter()), plane_size);
    let ma = import(&ga)?;
    let mut mts: Vec<Manifold> = gts.iter().map(import).collect::<Result<_, _>>()?;
    // Balanced union of the tools (cheap: tools are small and mostly disjoint).
    while mts.len() > 1 {
        let mut next = Vec::with_capacity(mts.len().div_ceil(2));
        let mut it = mts.into_iter();
        while let Some(x) = it.next() {
            next.push(match it.next() {
                Some(y) => x.union(&y),
                None => x,
            });
        }
        if let Some(bad) = next.iter().find(|m| m.status() != MfError::NoError) {
            return Err(format!("exact boolean failed ({:?})", bad.status()));
        }
        mts = next;
    }
    let mb = mts.pop().ok_or("exact boolean: no tool")?;
    let r = match op {
        BoolOp::Union => ma.union(&mb),
        BoolOp::Difference => ma.difference(&mb),
        BoolOp::Intersect => ma.intersection(&mb),
    };
    if r.status() != MfError::NoError {
        return Err(format!("exact boolean failed ({:?})", r.status()));
    }
    // Manifold's own topology clean-up at its own (epsilon-level) tolerance: collapses the
    // degenerate edges that touching operands leave, without moving any vertex farther than the
    // kernel's rounding tolerance.
    let r = r.simplify(0.0);
    // Coplanar operands can still leave a zero-thickness flap: two sheets lying in one plane on top
    // of each other. A flap can only lie in a plane that two operands have a face in, so only the
    // output triangles in such planes are scanned (see `tris_cross`). When one is found, a rebuild
    // from exact winding numbers (keep w >= 1) removes it, because a flap has the same winding on
    // both sides. Solids that merely touch along an edge or at a point are left as they are. Face
    // provenance rides through the rebuild.
    let mut out = r.get_mesh_gl64(-1);
    if !shared.is_empty() && flap_in_planes(&out, &shared, plane_size) {
        let rb = r.rebuild_solid(manifold_rust::types::WindingRule::Positive);
        if rb.status() != MfError::NoError {
            return Err(format!("exact boolean clean-up failed ({:?})", rb.status()));
        }
        out = rb.get_mesh_gl64(-1);
    }
    unshift_exact(&mut out, shift, &restore);
    let np = out.num_prop as usize;
    let mut m = PolyMesh::new();
    let nv = out.vert_properties.len() / np.max(1);
    m.verts.reserve(nv);
    for i in 0..nv {
        let p = &out.vert_properties[i * np..i * np + 3];
        m.verts.push(crate::math::Vec3::new(p[0], p[1], p[2]));
    }
    for (t, tri) in out.tri_verts.chunks_exact(3).enumerate() {
        let rec = out
            .face_id
            .get(t)
            .and_then(|&fid| recs.get(fid as usize))
            .copied()
            .ok_or_else(|| "exact boolean lost face provenance".to_string())?;
        let mut f = Face::new(
            smallvec![tri[0] as usize, tri[1] as usize, tri[2] as usize] as SmallVec<[usize; 4]>,
            rec.lineage,
            op_id,
        );
        f.mat_id = rec.mat_id;
        if let Some(tags) = tag_table.get(rec.tag_idx as usize) {
            f.tags = tags.clone();
        }
        m.faces.push(f);
    }
    let _ = drop_zero_volume_shells(&mut m);
    m.materials = merged_mats;
    m.smooth_angle_deg = a.smooth_angle_deg;
    m.weighted_normals = a.weighted_normals;
    Ok(m)
}

/// Does a pair of triangles genuinely cross or overlap, by more than `tol` (a length)?
///
/// The kernel's decisions are exact, but its output coordinates are f64: constructed intersection
/// vertices are rounded, so two triangles that should exactly touch can overlap by a rounding-size
/// sliver. The checks on the output therefore use a length tolerance, set by the caller far above
/// rounding (1e-9 of the part's size) and far below any modelled feature.
///
/// * Non-coplanar pair: a crossing when each triangle reaches more than `tol` to both sides of the
///   other's plane and the two cuts overlap along the common line by more than `tol`. A vertex or
///   an edge resting on a face, two edges meeting, or triangles sharing an edge are contacts.
/// * Coplanar pair (every vertex within `tol` of the other's plane): a crossing when they overlap
///   by more than `tol` across every separating axis, whatever their orientations (a
///   zero-thickness flap, a doubled wall, or a fold).
fn tris_cross(t1: &[V3; 3], t2: &[V3; 3], tol: f64) -> bool {
    let sub = |a: V3, b: V3| [a.x - b.x, a.y - b.y, a.z - b.z];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |u: [f64; 3], v: [f64; 3]| {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let unit_n = |t: &[V3; 3]| {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let l = dot(n, n).sqrt();
        (l > 0.0).then(|| [n[0] / l, n[1] / l, n[2] / l])
    };
    let (Some(n1), Some(n2)) = (unit_n(t1), unit_n(t2)) else {
        return false;
    };
    let d2 = [0, 1, 2].map(|k| dot(n1, sub(t2[k], t1[0])));
    let d1 = [0, 1, 2].map(|k| dot(n2, sub(t1[k], t2[0])));
    let flat = |d: &[f64; 3]| d.iter().all(|x| x.abs() <= tol);
    if flat(&d1) && flat(&d2) {
        return coplanar_overlap(t1, t2, n1, tol);
    }
    let straddles = |d: &[f64; 3]| d.iter().any(|&x| x > tol) && d.iter().any(|&x| x < -tol);
    if !straddles(&d1) || !straddles(&d2) {
        return false;
    }
    let l = cross(n1, n2);
    let ll = dot(l, l).sqrt();
    if ll.is_nan() || ll <= 1e-12 {
        return false;
    }
    let l = [l[0] / ll, l[1] / ll, l[2] / ll];
    let span = |t: &[V3; 3], d: &[f64; 3]| {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in 0..3 {
            let j = (i + 1) % 3;
            let p = [t[i].x, t[i].y, t[i].z];
            let mut put = |q: [f64; 3]| {
                let v = dot(l, q);
                lo = lo.min(v);
                hi = hi.max(v);
            };
            if d[i] == 0.0 {
                put(p);
            }
            if (d[i] < 0.0 && d[j] > 0.0) || (d[i] > 0.0 && d[j] < 0.0) {
                let w = d[i] / (d[i] - d[j]);
                let e = sub(t[j], t[i]);
                put([p[0] + e[0] * w, p[1] + e[1] * w, p[2] + e[2] * w]);
            }
        }
        (lo, hi)
    };
    let (a0, a1) = span(t1, &d1);
    let (b0, b1) = span(t2, &d2);
    a1.min(b1) - a0.max(b0) > tol
}

/// Coplanar triangles overlap when every separating axis (an edge normal of either one, in a
/// projection that keeps the plane's dominant normal axis out) shows an overlap above `tol`.
fn coplanar_overlap(t1: &[V3; 3], t2: &[V3; 3], n: [f64; 3], tol: f64) -> bool {
    let drop = (0..3)
        .max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))
        .unwrap_or(2);
    let pr = |p: V3| match drop {
        0 => [p.y, p.z],
        1 => [p.x, p.z],
        _ => [p.x, p.y],
    };
    let a = [pr(t1[0]), pr(t1[1]), pr(t1[2])];
    let b = [pr(t2[0]), pr(t2[1]), pr(t2[2])];
    for p in [&a, &b] {
        for e in 0..3 {
            let (p0, p1) = (p[e], p[(e + 1) % 3]);
            let ax = [p0[1] - p1[1], p1[0] - p0[0]];
            let l = (ax[0] * ax[0] + ax[1] * ax[1]).sqrt();
            if l.is_nan() || l <= 0.0 {
                continue;
            }
            let proj = |q: [f64; 2]| (q[0] * ax[0] + q[1] * ax[1]) / l;
            let (mut a0, mut a1, mut b0, mut b1) = (
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
            );
            for &q in &a {
                a0 = a0.min(proj(q));
                a1 = a1.max(proj(q));
            }
            for &q in &b {
                b0 = b0.min(proj(q));
                b1 = b1.max(proj(q));
            }
            if a1.min(b1) - a0.max(b0) <= tol {
                return false;
            }
        }
    }
    true
}

/// Crossing scan over a triangle soup (positions + index triples), tolerance 1e-9 of its size.
/// Broad phase: sort by the low x of each triangle's box and sweep, comparing boxes grown by the
/// tolerance (so coplanar flaps with zero thickness are never skipped).
fn soup_has_crossing(pos: &[V3], tris: &[[usize; 3]]) -> bool {
    let mut items: Vec<([f64; 3], [f64; 3], usize)> = Vec::with_capacity(tris.len());
    for (i, t) in tris.iter().enumerate() {
        let (a, b, c) = (pos[t[0]], pos[t[1]], pos[t[2]]);
        let lo = [
            a.x.min(b.x).min(c.x),
            a.y.min(b.y).min(c.y),
            a.z.min(b.z).min(c.z),
        ];
        let hi = [
            a.x.max(b.x).max(c.x),
            a.y.max(b.y).max(c.y),
            a.z.max(b.z).max(c.z),
        ];
        items.push((lo, hi, i));
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for it in &items {
        for k in 0..3 {
            lo[k] = lo[k].min(it.0[k]);
            hi[k] = hi[k].max(it.1[k]);
        }
    }
    let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0f64, f64::max);
    if !(size.is_finite() && size > 0.0) {
        return false;
    }
    let tol = 1e-9 * size;
    items.sort_by(|x, y| x.0[0].total_cmp(&y.0[0]));
    for i in 0..items.len() {
        let (lo_i, hi_i, ti) = items[i];
        let t1 = [pos[tris[ti][0]], pos[tris[ti][1]], pos[tris[ti][2]]];
        for &(lo_j, hi_j, tj) in &items[i + 1..] {
            if lo_j[0] > hi_i[0] + tol {
                break;
            }
            if lo_j[1] > hi_i[1] + tol
                || lo_i[1] > hi_j[1] + tol
                || lo_j[2] > hi_i[2] + tol
                || lo_i[2] > hi_j[2] + tol
            {
                continue;
            }
            let t2 = [pos[tris[tj][0]], pos[tris[tj][1]], pos[tris[tj][2]]];
            if tris_cross(&t1, &t2, tol) {
                return true;
            }
        }
    }
    false
}

/// Centre of the bounding box of several soups (zero for an empty or non-finite one).
fn soup_centre(gs: &[&MeshGL64]) -> [f64; 3] {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for g in gs {
        let np = (g.num_prop as usize).max(3);
        for p in g.vert_properties.chunks_exact(np) {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    let mut c = [0.0; 3];
    for k in 0..3 {
        let v = 0.5 * (lo[k] + hi[k]);
        c[k] = if v.is_finite() { v } else { 0.0 };
    }
    c
}

type RestoreMaps = [std::collections::HashMap<u64, f64>; 3];

fn restore_maps(gs: &[&MeshGL64], c: [f64; 3]) -> RestoreMaps {
    let mut maps: RestoreMaps = Default::default();
    if c == [0.0; 3] {
        return maps;
    }
    for g in gs {
        let np = (g.num_prop as usize).max(3);
        for p in g.vert_properties.chunks_exact(np) {
            for k in 0..3 {
                maps[k].insert((p[k] - c[k]).to_bits(), p[k]);
            }
        }
    }
    maps
}

/// Move the kernel's output back by `+c`. A coordinate equal (bit for bit) to a shifted input
/// coordinate gets that input value back exactly; only new vertices are rounded.
fn unshift_exact(g: &mut MeshGL64, c: [f64; 3], maps: &RestoreMaps) {
    if c == [0.0; 3] {
        return;
    }
    let np = (g.num_prop as usize).max(3);
    for p in g.vert_properties.chunks_exact_mut(np) {
        for k in 0..3 {
            p[k] = maps[k].get(&p[k].to_bits()).copied().unwrap_or(p[k] + c[k]);
        }
    }
}

fn shift_soup(g: &mut MeshGL64, c: [f64; 3], sign: f64) {
    if c == [0.0; 3] {
        return;
    }
    let np = (g.num_prop as usize).max(3);
    for p in g.vert_properties.chunks_exact_mut(np) {
        for k in 0..3 {
            p[k] += sign * c[k];
        }
    }
}

fn soup_size(g: &MeshGL64) -> f64 {
    let np = (g.num_prop as usize).max(3);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in g.vert_properties.chunks_exact(np) {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let s = (0..3).map(|k| hi[k] - lo[k]).fold(0.0f64, f64::max);
    if s.is_finite() {
        s
    } else {
        0.0
    }
}

type PlaneKey = ([i64; 3], i64);

/// Plane of a triangle, up to orientation: unit normal with its largest component made positive,
/// quantized at 1e-9, and offset along it in units of 1e-9 x `size`. `None` for a degenerate one.
fn plane_key(a: V3, b: V3, c: V3, size: f64) -> Option<PlaneKey> {
    let (u, v) = (
        [b.x - a.x, b.y - a.y, b.z - a.z],
        [c.x - a.x, c.y - a.y, c.z - a.z],
    );
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if !(l > 0.0 && size > 0.0) {
        return None;
    }
    let k = (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))?;
    let sg = if n[k] < 0.0 { -1.0 } else { 1.0 };
    let m = [n[0] * sg / l, n[1] * sg / l, n[2] * sg / l];
    let q = |x: f64| (x * 1e9).round() as i64;
    Some((
        [q(m[0]), q(m[1]), q(m[2])],
        q((m[0] * a.x + m[1] * a.y + m[2] * a.z) / size),
    ))
}

fn soup_planes(g: &MeshGL64, size: f64) -> Vec<Option<PlaneKey>> {
    let np = (g.num_prop as usize).max(3);
    let p = |i: u64| {
        let o = i as usize * np;
        V3::new(
            g.vert_properties[o],
            g.vert_properties[o + 1],
            g.vert_properties[o + 2],
        )
    };
    g.tri_verts
        .chunks_exact(3)
        .map(|t| plane_key(p(t[0]), p(t[1]), p(t[2]), size))
        .collect()
}

/// Planes (up to orientation) that faces of two different operands lie in. A plane key also
/// matches its neighbouring offset buckets, so a plane that rounds to the next bucket is not missed.
fn shared_planes<'g>(ops: impl Iterator<Item = &'g MeshGL64>, size: f64) -> std::collections::HashSet<PlaneKey> {
    let mut owner: std::collections::HashMap<PlaneKey, usize> = std::collections::HashMap::new();
    let mut out = std::collections::HashSet::new();
    for (i, g) in ops.enumerate() {
        let keys: std::collections::HashSet<PlaneKey> = soup_planes(g, size).into_iter().flatten().collect();
        for &(n, d) in &keys {
            for dd in [d - 1, d, d + 1] {
                if owner.get(&(n, dd)).is_some_and(|&o| o != i) {
                    out.insert((n, d));
                    out.insert((n, dd));
                }
            }
        }
        for k in keys {
            owner.entry(k).or_insert(i);
        }
    }
    out
}

/// Is there a flap (or any crossing) among the output triangles that lie in one of `planes`?
fn flap_in_planes(g: &MeshGL64, planes: &std::collections::HashSet<PlaneKey>, size: f64) -> bool {
    let np = (g.num_prop as usize).max(3);
    let pos: Vec<V3> = g
        .vert_properties
        .chunks_exact(np)
        .map(|p| V3::new(p[0], p[1], p[2]))
        .collect();
    let keys = soup_planes(g, size);
    let tris: Vec<[usize; 3]> = g
        .tri_verts
        .chunks_exact(3)
        .zip(&keys)
        .filter(|(_, k)| {
            k.is_some_and(|(n, d)| (d - 1..=d + 1).any(|dd| planes.contains(&(n, dd))))
        })
        .map(|(t, _)| [t[0] as usize, t[1] as usize, t[2] as usize])
        .collect();
    tris.len() >= 2 && soup_has_crossing(&pos, &tris)
}

/// Operands that only touch can leave a zero-thickness skin (two coincident, opposite faces) in
/// the kernel's output, e.g. the intersection of two boxes that share one face. It encloses no
/// volume, so it is not part of the solid and is dropped.
///
/// The test is per shell and needs no scale of the model: the shell's signed volume is the sum of
/// the tetrahedra from its own centre to its triangles; for a skin the terms cancel to rounding
/// (|sum| <= 1e-12 x sum of |terms|), for any real solid or cavity, however small or thin, they
/// do not. So a tiny separate solid or a tiny cavity is kept. Returns whether anything was dropped.
fn drop_zero_volume_shells(m: &mut PolyMesh) -> bool {
    if m.faces.is_empty() {
        return false;
    }
    let sh = shells(m);
    let mut keep = vec![true; m.faces.len()];
    let mut dropped = false;
    for faces in &sh {
        let mut bb = crate::math::Aabb::empty();
        for &fi in faces {
            for &v in &m.faces[fi].verts {
                bb.include(m.verts[v]);
            }
        }
        let centre = bb.center();
        let (mut vol, mut abs_sum) = (0.0f64, 0.0f64);
        for &fi in faces {
            let f = &m.faces[fi];
            let p0 = m.verts[f.verts[0]] - centre;
            for k in 1..f.verts.len() - 1 {
                let (p1, p2) = (
                    m.verts[f.verts[k]] - centre,
                    m.verts[f.verts[k + 1]] - centre,
                );
                let t = p0.dot(p1.cross(p2)) / 6.0;
                vol += t;
                abs_sum += t.abs();
            }
        }
        if vol.abs() <= 1e-12 * abs_sum {
            dropped = true;
            for &fi in faces {
                keep[fi] = false;
            }
        }
    }
    if dropped {
        let mut k = keep.iter();
        m.faces.retain(|_| *k.next().unwrap_or(&true));
        m.compact_unused_verts();
    }
    dropped
}

/// Connected shells of `m` by shared vertex index (faces that share a vertex are in one shell).
fn shells(m: &PolyMesh) -> Vec<Vec<usize>> {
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
            if a != b {
                parent[a] = b;
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (fi, f) in m.faces.iter().enumerate() {
        if let Some(&v) = f.verts.first() {
            let r = find(&mut parent, v);
            groups.entry(r).or_default().push(fi);
        }
    }
    groups.into_values().collect()
}

fn shell_manifold(m: &PolyMesh, faces: &[usize]) -> Option<Manifold> {
    let mut g = MeshGL64 {
        num_prop: 3,
        ..Default::default()
    };
    let mut remap = std::collections::HashMap::new();
    for &fi in faces {
        for [a, b, c] in m.triangulate_face(fi) {
            for v in [a, b, c] {
                let id = *remap.entry(v).or_insert_with(|| {
                    let p = m.verts[v];
                    g.vert_properties.extend_from_slice(&[p.x, p.y, p.z]);
                    (g.vert_properties.len() / 3 - 1) as u64
                });
                g.tri_verts.push(id);
            }
        }
    }
    let s = Manifold::from_mesh_gl64(&g);
    (s.status() == MfError::NoError).then_some(s)
}

/// Exact second opinion for the strict multi-shell check. `Some(false)` when every pair of solid
/// shells meets at most along edges or at points, as the exact kernel legitimately leaves them;
/// `Some(true)` on a positive-volume overlap (including one shell fully inside another) or on two
/// shells pressed together over a patch of face; `None` when it cannot decide (keep the legacy
/// verdict).
/// Inside-out shells (cavities) are skipped, as the legacy check also permits them.
pub(crate) fn components_overlap_exact(m: &PolyMesh) -> Option<bool> {
    let sh = shells(m);
    if sh.len() < 2 || sh.len() > 64 {
        return None;
    }
    let mut solids = Vec::with_capacity(sh.len());
    for faces in &sh {
        let s = shell_manifold(m, faces)?;
        if s.volume() > 0.0 {
            solids.push(s);
        }
    }
    // Thresholds are relative to the smaller of the two shells, never to the whole model, so an
    // overlap between two small shells next to a large one is still seen.
    for i in 0..solids.len() {
        for j in i + 1..solids.len() {
            let v = solids[i].intersection(&solids[j]);
            if v.status() != MfError::NoError {
                return None;
            }
            if v.volume() > 1e-9 * solids[i].volume().min(solids[j].volume()) {
                return Some(true);
            }
            // Zero volume but a shared patch of face (two solids pressed face to face): the
            // kernel would have fused them, so this is not a contact it leaves behind. Their union
            // then has less surface than the two apart.
            let u = solids[i].union(&solids[j]);
            if u.status() != MfError::NoError {
                return None;
            }
            let lost = solids[i].surface_area() + solids[j].surface_area() - u.surface_area();
            if lost > 1e-9 * solids[i].surface_area().min(solids[j].surface_area()) {
                return Some(true);
            }
        }
    }
    Some(false)
}

/// Second opinion for the strict self-intersection check, over the whole mesh: `Some(true)`
/// when two triangles genuinely cross or overlap (see [`tris_cross`]), `Some(false)` when they at
/// most touch along edges or at points, as the exact kernel legitimately leaves them.
pub(crate) fn self_intersects_exact(m: &PolyMesh) -> Option<bool> {
    let pos: Vec<V3> = m.verts.iter().map(|v| V3::new(v.x, v.y, v.z)).collect();
    if pos
        .iter()
        .any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()))
    {
        return None;
    }
    let mut tris = Vec::with_capacity(m.faces.len() * 2);
    for fi in 0..m.faces.len() {
        for [a, b, c] in m.triangulate_face(fi) {
            if a != b && b != c && a != c {
                tris.push([a, b, c]);
            }
        }
    }
    Some(soup_has_crossing(&pos, &tris))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;
    use crate::primitives::make_box;

    fn gl(vals: &[[f64; 3]]) -> MeshGL64 {
        MeshGL64 {
            num_prop: 3,
            vert_properties: vals.iter().flatten().copied().collect(),
            ..Default::default()
        }
    }

    fn xs(g: &MeshGL64) -> Vec<f64> {
        g.vert_properties.chunks_exact(3).map(|p| p[0]).collect()
    }

    /// Size 10 (so the weld distance is 1e-11). Tool values 0.6, 1.2 and 1.8 weld distances from
    /// the part's 0: only the first is within reach. A chained weld would have moved all three.
    #[test]
    fn weld_does_not_chain() {
        let t = 1e-11;
        let a = gl(&[[0.0, 0.0, 0.0], [10.0, 10.0, 10.0]]);
        let mut b = gl(&[
            [0.6 * t, 1.0, 1.0],
            [5.0 + 1.2 * t, 2.0, 2.0],
            [7.0 + 1.8 * t, 3.0, 3.0],
        ]);
        let _ = take_weld_report();
        weld_coordinates(&[&a], &mut b).unwrap();
        assert_eq!(xs(&b), vec![0.0, 5.0 + 1.2 * t, 7.0 + 1.8 * t]);
        let r = take_weld_report();
        assert_eq!(r.moved, 1);
        assert!((r.max_shift - 0.6 * t).abs() < 1e-24);
    }

    /// A tool sliver thinner than the weld distance lying across a part plane: welding both of
    /// its edges onto the plane would flatten it, so the weld refuses and leaves the tool alone.
    #[test]
    fn weld_refuses_to_collapse_a_tool_feature() {
        let t = 1e-11;
        let a = gl(&[[0.0, 0.0, 0.0], [10.0, 10.0, 10.0]]);
        let mut b = gl(&[
            [-0.3 * t, 1.0, 1.0],
            [0.4 * t, 1.0, 1.0],
            [0.4 * t, 2.0, 1.0],
        ]);
        b.tri_verts = vec![0, 1, 2];
        let before = b.vert_properties.clone();
        assert!(weld_coordinates(&[&a], &mut b).is_err());
        assert_eq!(
            b.vert_properties, before,
            "a refused weld must not change the tool"
        );
        // Two different tool coordinates landing on one plane is fine when no tool face flattens.
        let mut ok = gl(&[[0.2 * t, 1.0, 1.0], [0.7 * t, 1.0, 2.0], [3.0, 3.0, 3.0]]);
        ok.tri_verts = vec![0, 2, 1];
        assert!(weld_coordinates(&[&a], &mut ok).is_ok());
    }

    /// Far from the origin the ulp term sets the distance (4 ulp of the largest coordinate).
    /// Tool coordinates 10 and 20 ulp below a part face stay where they are (beyond reach); a
    /// tool sliver 2 to 3 ulp under it would be flattened onto it, so the weld refuses.
    #[test]
    fn weld_far_from_origin_keeps_or_refuses_never_silently_closes() {
        let down = |x: f64, n: u64| f64::from_bits(x.to_bits() - n);
        for x0 in [1e6f64, 1e7, 1e9] {
            let face = x0 + 0.004;
            let a = gl(&[[x0, 0.0, 0.0], [face, 0.004, 0.004]]);
            let mut far = gl(&[
                [down(face, 10), 0.0, 0.0],
                [down(face, 20), 1e-3, 1e-3],
                [x0 + 0.01, 0.004, 0.004],
            ]);
            let before = far.vert_properties.clone();
            assert!(weld_coordinates(&[&a], &mut far).is_ok());
            assert_eq!(
                far.vert_properties, before,
                "x0={x0}: tool coordinates out of reach must not move"
            );
            // A sliver 2..3 ulp thick under the face: welding would flatten it, so the weld refuses.
            let mut close = gl(&[
                [down(face, 3), 0.0, 0.0],
                [down(face, 2), 0.0, 0.0],
                [down(face, 2), 1e-3, 0.0],
            ]);
            close.tri_verts = vec![0, 1, 2];
            assert!(
                weld_coordinates(&[&a], &mut close).is_err(),
                "x0={x0}: must refuse to flatten a tool face"
            );
        }
    }

    /// Mixed scale: a part of size 1000 (weld distance 1e-9) and a millimetre-sized tool 4e-10 off
    /// a part face. The four tool vertices on that side move onto the face (the report says 4, and
    /// the shift is the offset); the tool's own 1e-3 extent is untouched.
    #[test]
    fn weld_mixed_scale_moves_only_the_near_side() {
        let a = gl(&[[0.0, 0.0, 0.0], [1000.0, 1000.0, 1000.0]]);
        let (x0, x1) = (1000.0 + 4e-10, 1000.001);
        let mut b = gl(&[
            [x0, 1.0, 1.0],
            [x0, 1.001, 1.0],
            [x0, 1.0, 1.001],
            [x0, 1.001, 1.001],
            [x1, 1.0, 1.0],
            [x1, 1.001, 1.001],
        ]);
        let _ = take_weld_report();
        weld_coordinates(&[&a], &mut b).unwrap();
        assert_eq!(xs(&b), vec![1000.0, 1000.0, 1000.0, 1000.0, x1, x1]);
        let r = take_weld_report();
        assert_eq!(r.moved, 4);
        // The shift is exactly the stored offset (1000 + 4e-10 rounds to 1000 + 3.9995e-10 in f64).
        assert_eq!(r.max_shift, x0 - 1000.0);
    }

    /// Several tools: each is welded onto the part and the tools already welded, never onto an
    /// earlier tool's pre-weld value. Tool 1 sits 0.6 t off the part's 0 and moves to 0. Tool 2
    /// sits 1.2 t off 0 and 0.6 t off tool 1's old value: it stays (no chain through tool 1).
    /// Tool 3 sits 0.5 t off tool 2's value and moves onto it.
    #[test]
    fn weld_across_tools_uses_welded_anchors_only() {
        let t = 1e-11;
        let a = gl(&[[0.0, 0.0, 0.0], [10.0, 10.0, 10.0]]);
        let mut t1 = gl(&[[0.6 * t, 1.0, 1.0]]);
        let mut t2 = gl(&[[1.2 * t, 2.0, 2.0]]);
        let mut t3 = gl(&[[1.7 * t, 3.0, 3.0]]);
        weld_coordinates(&[&a], &mut t1).unwrap();
        weld_coordinates(&[&a, &t1], &mut t2).unwrap();
        weld_coordinates(&[&a, &t1, &t2], &mut t3).unwrap();
        assert_eq!((xs(&t1), xs(&t2), xs(&t3)), (vec![0.0], vec![1.2 * t], vec![1.2 * t]));
    }

    fn shells_of(m: &PolyMesh) -> usize {
        shells(m).len()
    }

    /// A tiny separate solid next to a large one, and a tiny cavity inside it, are real geometry.
    #[test]
    fn tiny_solid_and_tiny_cavity_are_not_dropped() {
        let mut m = make_box(10.0, 10.0, 10.0, 1);
        let mut tiny = make_box(1e-4, 1e-4, 1e-4, 2);
        tiny.translate(Vec3::new(20.0, 0.0, 0.0));
        m.append_mesh(&tiny);
        let mut cavity = make_box(1e-4, 1e-4, 1e-4, 3);
        cavity.flip_winding();
        m.append_mesh(&cavity);
        assert_eq!(shells_of(&m), 3);
        assert!(!drop_zero_volume_shells(&mut m));
        assert_eq!(shells_of(&m), 3);
    }

    /// A thin sheet is a real solid however thin: plates 5 x 5 x h next to a box of size 10 are
    /// kept for h down to 1e-12 at the origin, and down to 4 ulp (4.7e-10) at 1e6. The per-shell
    /// test compares a shell's signed volume with its own unsigned sum, which for a sheet is about
    /// 1, not h. A sheet whose thickness rounds to zero in f64 (1e-12 at 1e6, below one ulp) has
    /// no volume as input and is dropped as a skin.
    #[test]
    fn thin_sheets_are_not_dropped() {
        let ulp6 = f64::from_bits(1e6f64.to_bits() + 1) - 1e6;
        for (h, off) in [(1e-3, 0.0), (1e-6, 0.0), (1e-9, 0.0), (1e-12, 0.0), (1e-3, 1e6), (1e-6, 1e6), (4.0 * ulp6, 1e6), (1e-12, 1e6)] {
            let mut m = make_box(10.0, 10.0, 10.0, 1);
            // make_box refuses sizes <= 1e-9, so place the two z levels by hand.
            let mut sheet = make_box(5.0, 5.0, 1.0, 2);
            sheet.translate(Vec3::new(20.0 + off, off, 0.0));
            for v in &mut sheet.verts {
                v.z = if v.z > 0.0 { off + h } else { off };
            }
            let thick = sheet.verts.iter().map(|v| v.z).fold(f64::MIN, f64::max) - off;
            m.append_mesh(&sheet);
            assert_eq!(shells_of(&m), 2);
            if thick > 0.0 {
                assert!(!drop_zero_volume_shells(&mut m), "h={h} off={off}: sheet dropped");
                assert_eq!(shells_of(&m), 2);
            } else {
                assert_eq!((h, off), (1e-12, 1e6), "only the sub-ulp sheet may round to zero");
                assert!(drop_zero_volume_shells(&mut m), "a zero-thickness skin must be dropped");
                assert_eq!(shells_of(&m), 1);
            }
        }
    }

    /// A zero-thickness skin (two coincident, opposite squares) is dropped; the solid next to it stays.
    #[test]
    fn coincident_skin_is_dropped_solid_kept() {
        let mut m = make_box(1.0, 1.0, 1.0, 1);
        let base = m.verts.len();
        for p in [
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
            [3.0, 1.0, 0.0],
            [2.0, 1.0, 0.0],
        ] {
            m.verts.push(Vec3::new(p[0], p[1], p[2]));
        }
        m.faces.push(Face::new(
            smallvec![base, base + 1, base + 2, base + 3],
            9,
            0,
        ));
        m.faces.push(Face::new(
            smallvec![base + 3, base + 2, base + 1, base],
            9,
            0,
        ));
        assert!(drop_zero_volume_shells(&mut m));
        assert_eq!(m.faces.len(), make_box(1.0, 1.0, 1.0, 1).faces.len());
    }

    /// Two small overlapping cubes far from a large one: the overlap is found (the old threshold,
    /// relative to the whole model, missed it). Sizes are powers of two so that "pressed face to
    /// face" is exact in f64.
    #[test]
    fn small_overlap_next_to_a_large_shell_is_found() {
        let e = 1.0 / 1024.0;
        let cube = |id: u32, x: f64| {
            let mut c = make_box(e, e, e, id);
            c.translate(Vec3::new(x, 0.0, 0.0));
            c
        };
        let scene = |x2: f64| {
            let mut m = make_box(100.0, 100.0, 100.0, 1);
            m.append_mesh(&cube(2, 200.0));
            m.append_mesh(&cube(3, x2));
            m
        };
        assert_eq!(
            components_overlap_exact(&scene(200.0 + e / 2.0)),
            Some(true),
            "overlapping"
        );
        assert_eq!(
            components_overlap_exact(&scene(200.0 + e)),
            Some(true),
            "pressed face to face"
        );
        assert_eq!(
            components_overlap_exact(&scene(200.0 + 2.0 * e)),
            Some(false),
            "apart"
        );
    }
}

#[cfg(test)]
mod shift_tests {
    use crate::boolean::{boolean_op, BoolOp};
    use crate::math::Vec3;
    use crate::primitives::make_box;

    /// Far from the origin, a cut through a box keeps every untouched input vertex bit for bit.
    #[test]
    fn origin_shift_returns_input_coordinates_exactly() {
        if !super::use_exact() {
            return; // the legacy kernel snaps vertices; this pins the exact kernel
        }
        let mut a = make_box(1.0, 1.0, 1.0, 1);
        a.translate(Vec3::new(1234.567, -98.7654321, 0.1));
        let mut b = make_box(0.3, 2.0, 2.0, 2);
        b.translate(Vec3::new(1234.567 + 0.5, -98.7654321, 0.1));
        let r = boolean_op(&a, &b, BoolOp::Difference, None, 3).unwrap();
        let bits = |v: &Vec3| (v.x.to_bits(), v.y.to_bits(), v.z.to_bits());
        let inputs: std::collections::HashSet<_> =
            a.verts.iter().chain(&b.verts).map(bits).collect();
        // The four corners of a's far face (x = min) survive the cut untouched.
        let xmin = a.verts.iter().map(|v| v.x).fold(f64::INFINITY, f64::min);
        let kept: Vec<_> = r.verts.iter().filter(|v| v.x == xmin).collect();
        assert_eq!(kept.len(), 4);
        assert!(kept.iter().all(|v| inputs.contains(&bits(v))));
    }
}
