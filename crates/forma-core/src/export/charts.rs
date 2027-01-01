//! Two local frames for one connected solid with flat faces. The cut has no
//! cap. Both charts map the cut coordinate to exactly +/-1 in their position
//! buffers and take the other two from one shared interpolation, so a slanted
//! edge meets its other half at bit-equal positions.
use super::{glb_frame, PolyMesh, Vec3};
use crate::instancing::{SceneExportNode, Trs};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const LIMIT: &str =
    "GLB precision: incompatible scales on one connected surface; no safe shared seam, use OBJ";
// The crossing test below compares every edge with every triangle.
const MAX_SLANTED_TRIANGLES: usize = 4096;
pub(super) type Chart = (Arc<PolyMesh>, Trs);

pub(super) fn split(node: &SceneExportNode<'_>, k: f64) -> Result<Vec<Chart>, String> {
    let mesh = node.mesh;
    if node.trs.rotation != Trs::IDENTITY.rotation
        || node.trs.scale != Trs::IDENTITY.scale
        || mesh.smooth_angle_deg.is_some_and(|deg| deg >= 90.)
    {
        return Err(LIMIT.into());
    }
    let slanted = slanted(mesh).ok_or(LIMIT)?;
    for axis in 0..3 {
        if let Some(pair) = attempt(mesh, node.trs.translation, k, axis, slanted) {
            return Ok(pair);
        }
    }
    Err(LIMIT.into())
}

// Some(false) when every edge follows an axis. Some(true) when the solid has
// slanted edges that can still be cut without changing the surface. None when
// a face is not flat, or when normals are smoothed across an edge: each chart
// sees only its own half of a face, so its averaged normals could differ.
fn slanted(mesh: &PolyMesh) -> Option<bool> {
    let mut found = false;
    for f in &mesh.faces {
        for (&i, &j) in f.verts.iter().zip(f.verts.iter().cycle().skip(1)) {
            let d = (mesh.verts[i] - mesh.verts[j]).to_array();
            match d.iter().filter(|&&x| x != 0.).count() {
                0 => return None,
                1 => {}
                _ => found = true,
            }
        }
        let first = mesh.verts[*f.verts.first()?].to_array();
        found |= !(0..3).any(|axis| {
            f.verts
                .iter()
                .all(|&i| mesh.verts[i].to_array()[axis] == first[axis])
        });
    }
    if !found {
        return Some(false);
    }
    let mut normals = Vec::with_capacity(mesh.faces.len());
    let mut around = vec![Vec::new(); mesh.verts.len()];
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = mesh.face_normal(fi);
        let first = mesh.verts[f.verts[0]];
        let span = f
            .verts
            .iter()
            .map(|&i| (mesh.verts[i] - first).len_sq())
            .fold(0., f64::max)
            .sqrt();
        let flat = |&i: &usize| (mesh.verts[i] - first).dot(n).abs() <= 1e-12 * span;
        if !f.verts.iter().all(flat) {
            return None;
        }
        normals.push(n);
        for &i in &f.verts {
            around[i].push(fi);
        }
    }
    if let Some(deg) = mesh.smooth_angle_deg {
        let limit = deg.to_radians().cos();
        for faces in &around {
            for (c, &a) in faces.iter().enumerate() {
                for &b in &faces[c + 1..] {
                    let (p, q) = (normals[a], normals[b]);
                    let parallel = p.dot(q) > 0. && p.cross(q).len_sq() < 1e-20;
                    if !parallel && p.dot(q) >= limit - 1e-9 {
                        return None;
                    }
                }
            }
        }
    }
    Some(true)
}

// Rounding moves slanted walls sideways by parts of a float32 step. Two walls
// that come close without sharing a short edge could pass through each other,
// which no edge length would show. A closed surface crosses itself only where
// an edge pierces a triangle it does not touch.
fn crosses_itself(triangles: &[[Vec3; 3]]) -> bool {
    let bits = |p: Vec3| p.to_array().map(f64::to_bits);
    let volume = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| (b - a).cross(c - a).dot(d - a);
    let boxes: Vec<_> = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|p| p.to_array());
            (0..3)
                .map(|d| (a[d].min(b[d]).min(c[d]), a[d].max(b[d]).max(c[d])))
                .collect::<Vec<_>>()
        })
        .collect();
    for t in triangles {
        for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if bits(p) > bits(q) {
                continue; // The neighbour holds the same edge the other way round.
            }
            let (u, v) = (p.to_array(), q.to_array());
            for (other, limits) in triangles.iter().zip(&boxes) {
                if (0..3)
                    .any(|d| u[d].max(v[d]) < limits[d].0 || u[d].min(v[d]) > limits[d].1)
                    || other
                        .iter()
                        .any(|&c| bits(c) == bits(p) || bits(c) == bits(q))
                {
                    continue;
                }
                let [a, b, c] = *other;
                let (x, y) = (volume(a, b, c, p), volume(a, b, c, q));
                if (x > 0.) == (y > 0.) || x == 0. || y == 0. {
                    continue;
                }
                let s = [volume(p, q, a, b), volume(p, q, b, c), volume(p, q, c, a)];
                if s.iter().all(|&w| w >= 0.) || s.iter().all(|&w| w <= 0.) {
                    return true;
                }
            }
        }
    }
    false
}

// Subtract on the shortest common decimal grid that round-trips both
// source coordinates exactly. Near 0.101 m, direct f64 subtraction of
// decimal inputs can already cost more than one ppm of a 10 pm rise.
fn difference(x: f64, y: f64) -> f64 {
    let mut grid = 1.;
    for _ in 0..=18 {
        let a = (x * grid).round();
        let b = (y * grid).round();
        if a.abs().max(b.abs()) >= 2f64.powi(53) {
            break;
        }
        if a / grid == x && b / grid == y {
            return (a - b) / grid;
        }
        grid *= 10.;
    }
    x - y
}

fn attempt(
    mesh: &PolyMesh,
    shift: [f64; 3],
    k: f64,
    axis: usize,
    slanted: bool,
) -> Option<Vec<Chart>> {
    let bb = mesh.aabb();
    let low = bb.min.to_array()[axis];
    let high = bb.max.to_array()[axis];
    let mid = low + (high - low) * 0.5;
    let coord = |i: usize| mesh.verts[i].to_array()[axis];
    if mesh.verts.iter().any(|v| v.to_array()[axis] == mid) {
        return None;
    }
    // Snap translations to the same binary grid so midpoint addition is
    // exact after conversion to metres. Verify the serialized frame below.
    let endpoints = [low, high].map(|v| (v + shift[axis]) * k);
    let mag = endpoints[0].abs().max(endpoints[1].abs());
    if !mag.is_normal() {
        return None;
    }
    let grid = 2f64.powi(mag.log2().floor() as i32 - 50);
    let [a, b] = endpoints.map(|v| (v / grid).round() * grid);
    let radius = (b - a) * 0.5;
    if !radius.is_finite() || radius <= 0. || a + radius != b - radius {
        return None;
    }

    // Slanted walls keep less detail the further they sit from the origin, so
    // bring the two other axes next to the part. Both charts share this corner.
    // Axis-aligned solids keep the frame they already had.
    let mut corner = [0.; 3];
    if slanted {
        corner = bb.min.to_array();
        corner[axis] = 0.;
    }
    let shift = [0, 1, 2].map(|d| shift[d] + corner[d]);
    let mut directed = HashSet::new();
    let mut surface = Vec::new();
    let mut charts = Vec::new();
    let mut seams = [HashSet::new(), HashSet::new()];
    for (side, anchor) in [a, b].into_iter().enumerate() {
        let mut trs = Trs::IDENTITY;
        trs.scale = [radius; 3];
        trs.translation = shift;
        trs.translation[axis] = anchor / k;
        let base = if side == 0 { low } else { high };
        let actual = trs.translation[axis] * k;
        let seam = if side == 0 { 1. } else { -1. };
        if actual + seam * radius != a + radius {
            return None;
        }
        let mut part = PolyMesh::new();
        part.smooth_angle_deg = mesh.smooth_angle_deg;
        part.weighted_normals = mesh.weighted_normals;
        part.materials.clone_from(&mesh.materials);
        let mut indices = HashMap::new();
        let mut unique = HashSet::new();
        let mut originals = Vec::new();
        let mut decoded = Vec::new();
        for f in &mesh.faces {
            let mut face = f.clone();
            face.verts.clear();
            face.uvs.clear();
            let mut cuts = 0;
            for (c, &i) in f.verts.iter().enumerate() {
                let next = (c + 1) % f.verts.len();
                let j = f.verts[next];
                for cut in [false, true] {
                    if cut {
                        if (coord(i) < mid) == (coord(j) < mid) {
                            continue;
                        }
                        cuts += 1;
                        if cuts > 2 {
                            return None;
                        }
                        seams[side].insert((i.min(j), i.max(j)));
                    } else if (coord(i) > mid) != (side == 1) {
                        continue;
                    }
                    let key = if cut { (i.min(j), i.max(j)) } else { (i, i) };
                    let idx = *indices.entry(key).or_insert_with(|| {
                        let mut p = mesh.verts[i].to_array();
                        if cut {
                            // Computed once per chart, from the same face and the
                            // same end of the edge, so both charts round alike.
                            let to = mesh.verts[j].to_array();
                            let t = (mid - p[axis]) / (to[axis] - p[axis]);
                            for d in 0..3 {
                                p[d] += t * (to[d] - p[d]);
                            }
                            p[axis] = mid;
                        }
                        originals.push(Vec3::from_array(p));
                        let mut q = [0, 1, 2].map(|d| {
                            if corner[d] == 0. {
                                p[d] / radius
                            } else {
                                difference(p[d], corner[d]) / radius
                            }
                        });
                        q[axis] = if cut {
                            seam / k
                        } else {
                            difference(p[axis], base) / radius
                        };
                        let mut world = [0.; 3];
                        for (d, val) in world.iter_mut().enumerate() {
                            *val = (q[d] * k) as f32 as f64 * radius + trs.translation[d] * k;
                        }
                        decoded.push(Vec3::from_array(world));
                        unique.insert(world.map(f64::to_bits));
                        part.add_vert(Vec3::from_array(q))
                    });
                    face.verts.push(idx);
                    if !f.uvs.is_empty() {
                        let u = *f.uvs.get(c)?;
                        let v = *f.uvs.get(next)?;
                        let t = if cut {
                            ((mid - coord(i)) / (coord(j) - coord(i))) as f32
                        } else {
                            0.
                        };
                        face.uvs
                            .push([u[0] + t * (v[0] - u[0]), u[1] + t * (v[1] - u[1])]);
                    }
                }
            }
            if !face.verts.is_empty() {
                if face.verts.len() < 3 {
                    return None;
                }
                part.faces.push(face);
            }
        }
        let (origin, error) = glb_frame(&part, k).ok()?;
        if unique.len() != part.verts.len() || error > 1e-6 || origin.to_array() != [0.; 3] {
            return None;
        }
        for (fi, face) in part.faces.iter().enumerate() {
            let triangles = part.triangulate_face_corners(fi);
            if triangles.len() != face.verts.len() - 2 {
                return None;
            }
            let normal = part.face_normal(fi);
            for [i, j, l] in triangles {
                let [x, y, z] = [i, j, l].map(|c| decoded[face.verts[c]]);
                let [p, q, r] = [x, y, z].map(|v| v.to_array().map(f64::to_bits));
                if !directed.insert((p, q)) || !directed.insert((q, r)) || !directed.insert((r, p))
                {
                    return None;
                }
                if (y - x).cross(z - x).dot(normal) <= 0. {
                    return None;
                }
                surface.push([x, y, z]);
            }
            for (&i, &j) in face.verts.iter().zip(face.verts.iter().cycle().skip(1)) {
                let mut vector = (originals[j] - originals[i]).to_array();
                vector[axis] =
                    difference(originals[j].to_array()[axis], originals[i].to_array()[axis]);
                let expected = Vec3::from_array(vector) * k;
                let delta = decoded[j] - decoded[i] - expected;
                if !delta.len_sq().is_finite() || delta.len_sq() > 1e-12 * expected.len_sq() {
                    return None;
                }
                // A long edge can hide a lost taper from the check above.
                let (got, want) = (delta.to_array(), expected.to_array());
                if slanted && (0..3).any(|d| got[d].abs() > 1e-3 * want[d].abs()) {
                    return None;
                }
            }
        }
        charts.push((Arc::new(part), trs));
    }
    if !directed.iter().all(|&(p, q)| directed.contains(&(q, p))) {
        return None;
    }
    if slanted && (surface.len() > MAX_SLANTED_TRIANGLES || crosses_itself(&surface)) {
        return None;
    }
    (seams[0].len() >= 3 && seams[0] == seams[1]).then_some(charts)
}
