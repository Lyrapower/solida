//! Exact boolean backend (solida): forma's meshes in, manifold-rust's exact kernel, forma's meshes out.
//!
//! manifold-rust (pure Rust port of Manifold, Apache-2.0) decides every orientation with exact,
//! symbolically perturbed predicates, so coplanar, touching and coincident operands never need the
//! legacy kernel's tolerance snapping or nudged retries, and the result never moves an input vertex.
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

/// Coordinate weld across both operands, axis by axis: coordinate values closer than a weld
/// distance are made identical (each run of such values takes its smallest member).
///
/// Decimal inputs that touch on paper often miss by an ulp in f64: `1.11 - 0.74` is
/// `0.3700000000000001`, not `0.37`. The exact kernel would honour that 1e-16 gap and return two
/// shells separated by it, which is not what the model meant and exports as doubled faces. The weld
/// distance is `max(1e-12 x size, 4 ulp of the largest coordinate)`: far below any feature a model
/// can describe (the near-contact audit cases are 1e-6 of the part) and far above decimal rounding.
/// This is the only place where solida moves an input coordinate, and it moves it by at most that
/// distance times the length of the run (runs longer than one step are rare and are reported by
/// nothing, so keep the distance tiny).
fn weld_coordinates(a: &mut MeshGL64, b: &mut MeshGL64) {
    let np_a = (a.num_prop as usize).max(3);
    let np_b = (b.num_prop as usize).max(3);
    let (mut lo, mut hi, mut big) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0f64);
    for (g, np) in [(&*a, np_a), (&*b, np_b)] {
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
        return;
    }
    let tol = (1e-12 * size).max(4.0 * f64::EPSILON * big);
    for k in 0..3 {
        let mut vals: Vec<f64> = Vec::new();
        for (g, np) in [(&*a, np_a), (&*b, np_b)] {
            vals.extend(g.vert_properties.chunks_exact(np).map(|p| p[k]));
        }
        vals.sort_by(f64::total_cmp);
        vals.dedup();
        let mut map: std::collections::HashMap<u64, f64> = std::collections::HashMap::new();
        let mut rep = f64::NAN;
        let mut prev = f64::NAN;
        for &v in &vals {
            if prev.is_nan() || v - prev > tol {
                rep = v;
            } else if v != rep {
                map.insert(v.to_bits(), rep);
            }
            prev = v;
        }
        if map.is_empty() {
            continue;
        }
        for (g, np) in [(&mut *a, np_a), (&mut *b, np_b)] {
            for p in g.vert_properties.chunks_exact_mut(np) {
                if let Some(&r) = map.get(&p[k].to_bits()) {
                    p[k] = r;
                }
            }
        }
    }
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
    // Material palettes merge exactly as in the legacy kernel.
    let mut merged_mats: Vec<Material> = a.materials.clone();
    let mut b_mat_remap: Vec<u16> = Vec::new();
    if !b.materials.is_empty() {
        if merged_mats.is_empty() && !a.faces.is_empty() {
            merged_mats.push(Material::default());
        }
        for bm in &b.materials {
            if let Some(pos) = merged_mats.iter().position(|m| m == bm) {
                b_mat_remap.push(pos as u16);
            } else {
                b_mat_remap.push(merged_mats.len() as u16);
                merged_mats.push(bm.clone());
            }
        }
    }
    let mut tag_table: Vec<SmallVec<[String; 2]>> = Vec::with_capacity(16);
    let mut recs: Vec<FaceRec> = Vec::with_capacity(a.faces.len() + b.faces.len());
    let ids = Manifold::reserve_ids(2);
    let mut ga = to_meshgl(a, None, &[], &mut tag_table, &mut recs, ids);
    let mut gb = to_meshgl(b, b_tag, &b_mat_remap, &mut tag_table, &mut recs, ids + 1);
    weld_coordinates(&mut ga, &mut gb);
    let plane_size = soup_size(&ga).max(soup_size(&gb));
    let shared = shared_planes(&ga, &gb, plane_size);
    let ma = import(&ga)?;
    let mb = import(&gb)?;
    let r = match op {
        BoolOp::Union => ma.union(&mb),
        BoolOp::Difference => ma.difference(&mb),
        BoolOp::Intersect => ma.intersection(&mb),
    };
    if r.status() != MfError::NoError {
        return Err(format!("exact boolean failed ({:?})", r.status()));
    }
    // Manifold's own topology clean-up at its own (epsilon-level) tolerance: collapses the
    // degenerate edges and zero-thickness flaps that touching operands leave, without moving any
    // vertex farther than the kernel's rounding tolerance.
    let r = r.simplify(0.0);
    // Coplanar operands can still leave a zero-thickness flap: two sheets lying in one plane on top
    // of each other. A flap can only lie in a plane that both operands have a face in, so only the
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
    drop_zero_volume_shells(&mut m);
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

/// Planes (up to orientation) that both operands have a face in. A key of B also matches A's
/// neighbouring offset buckets, so a plane that rounds to the next bucket is not missed.
fn shared_planes(a: &MeshGL64, b: &MeshGL64, size: f64) -> std::collections::HashSet<PlaneKey> {
    let pa: std::collections::HashSet<PlaneKey> =
        soup_planes(a, size).into_iter().flatten().collect();
    let mut out = std::collections::HashSet::new();
    for (n, d) in soup_planes(b, size).into_iter().flatten() {
        for dd in [d - 1, d, d + 1] {
            if pa.contains(&(n, dd)) {
                out.insert((n, d));
                out.insert((n, dd));
            }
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
/// volume, so it is not part of the solid: drop every shell whose enclosed volume is zero.
/// Inside-out cavity shells have negative volume and are kept.
fn drop_zero_volume_shells(m: &mut PolyMesh) {
    if m.faces.is_empty() {
        return;
    }
    let sh = shells(m);
    let bb = m.aabb().size();
    let scale = bb.x.max(bb.y).max(bb.z).max(1e-300);
    let tiny = 1e-12 * scale * scale * scale;
    let centre = m.aabb().center();
    let mut keep = vec![true; m.faces.len()];
    let mut dropped = false;
    for faces in &sh {
        let mut vol = 0.0;
        for &fi in faces {
            let f = &m.faces[fi];
            let p0 = m.verts[f.verts[0]] - centre;
            for k in 1..f.verts.len() - 1 {
                let (p1, p2) = (
                    m.verts[f.verts[k]] - centre,
                    m.verts[f.verts[k + 1]] - centre,
                );
                vol += p0.dot(p1.cross(p2)) / 6.0;
            }
        }
        if vol.abs() <= tiny {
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
    let scale = {
        let bb = m.aabb().size();
        bb.x.max(bb.y).max(bb.z).max(1e-300)
    };
    let tiny = 1e-12 * scale * scale * scale;
    for i in 0..solids.len() {
        for j in i + 1..solids.len() {
            let v = solids[i].intersection(&solids[j]);
            if v.status() != MfError::NoError {
                return None;
            }
            if v.volume() > tiny {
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
            if lost > 1e-9 * scale * scale {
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
