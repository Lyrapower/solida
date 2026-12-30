//! Two local frames for an orthogonal solid. The cut has no cap. Both
//! charts map the cut coordinate to exactly +/-1 in their position buffers.
use super::{glb_frame, PolyMesh, Vec3};
use crate::instancing::{SceneExportNode, Trs};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const LIMIT: &str =
    "GLB precision: incompatible scales on one connected surface; no safe shared seam, use OBJ";
pub(super) type Chart = (Arc<PolyMesh>, Trs);

pub(super) fn split(node: &SceneExportNode<'_>, k: f64) -> Result<Vec<Chart>, String> {
    let mesh = node.mesh;
    if node.trs.rotation != Trs::IDENTITY.rotation
        || node.trs.scale != Trs::IDENTITY.scale
        || mesh.smooth_angle_deg.is_some_and(|deg| deg >= 90.)
    {
        return Err(LIMIT.into());
    }
    // Only axis-aligned edges. This also makes every intersection
    // independent of traversal direction, including shared cap edges.
    for f in &mesh.faces {
        let first = mesh.verts[*f.verts.first().ok_or(LIMIT)?].to_array();
        if !(0..3).any(|axis| {
            f.verts
                .iter()
                .all(|&i| mesh.verts[i].to_array()[axis] == first[axis])
        }) {
            return Err(LIMIT.into());
        }
        for (&i, &j) in f.verts.iter().zip(f.verts.iter().cycle().skip(1)) {
            let d = mesh.verts[i] - mesh.verts[j];
            if d.to_array().iter().filter(|&&x| x != 0.).count() != 1 {
                return Err(LIMIT.into());
            }
        }
    }
    for axis in 0..3 {
        if let Some(pair) = attempt(mesh, node.trs.translation, k, axis) {
            return Ok(pair);
        }
    }
    Err(LIMIT.into())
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

fn attempt(mesh: &PolyMesh, shift: [f64; 3], k: f64, axis: usize) -> Option<Vec<Chart>> {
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

    let mut directed = HashSet::new();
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
                            p[axis] = mid;
                        }
                        originals.push(Vec3::from_array(p));
                        let mut q = p.map(|x| x / radius);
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
            }
        }
        charts.push((Arc::new(part), trs));
    }
    if !directed.iter().all(|&(p, q)| directed.contains(&(q, p))) {
        return None;
    }
    (seams[0].len() >= 3 && seams[0] == seams[1]).then_some(charts)
}
