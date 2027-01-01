//! One connected solid with slanted walls and 10 pm steps at both ends.
use forma_core::export::{write_glb_bytes_with_unit, write_scene_glb_bytes_with_options};
use forma_core::import::read_glb_bytes;
use forma_core::instancing::{GlbSceneOptions, SceneExportNode, Trs};
use forma_core::invariants::MeshInvariants;
use forma_core::math::Vec3;
use forma_core::{PolyMesh, Unit};
use std::sync::Arc;

const STEP: f64 = 1e-8; // mm, so 10 pm

fn solid(points: &[(f64, f64)]) -> PolyMesh {
    forma_core::primitives::make_extrude_2d(points, 0., 5., 1).expect("valid profile")
}

fn leaning(x: f64, lean: f64) -> PolyMesh {
    solid(&[
        (x, 1.), (x + 10., 1.), (x + 10., 1. + STEP), (x + 20., 1. + STEP),
        (x + 20. + lean, 101. + STEP), (x + 10., 101. + STEP), (x + 10., 101.), (x, 101.),
    ])
}

fn refused(mesh: &PolyMesh) -> bool {
    match write_glb_bytes_with_unit(mesh, true, Unit::Millimeter) {
        Ok(_) => false,
        Err(e) => {
            assert!(e.contains("GLB precision"), "{e}");
            true
        }
    }
}

fn rises(mesh: &PolyMesh, x: f64) -> Vec<f64> {
    let mut ys: Vec<_> = mesh.verts.iter()
        .filter(|p| (p.x - x).abs() < 1e-7 && p.z.abs() < 1e-7).map(|p| p.y).collect();
    ys.sort_by(f64::total_cmp);
    assert_eq!(ys.len(), 4);
    vec![ys[1] - ys[0], ys[3] - ys[2]]
}

#[test]
fn slanted_wall_keeps_both_steps_and_one_closed_surface() {
    // The far copies need the other two axes moved next to the part as well.
    for (x, lean) in [(0., 1.), (0., -3.), (0., 25.), (500., 1.), (-3000., 1.)] {
        let mesh = Arc::new(leaning(x, lean));
        for yup in [false, true] {
            let node = SceneExportNode { name: "p", group: None, mesh: &mesh, trs: Trs::IDENTITY };
            let opts = GlbSceneOptions { yup, ..Default::default() };
            for bytes in [
                write_glb_bytes_with_unit(&mesh, yup, Unit::Millimeter).unwrap(),
                write_scene_glb_bytes_with_options(&[node], Unit::Millimeter, opts).unwrap(),
            ] {
                let out = read_glb_bytes(&bytes).unwrap();
                // 16 corners and 4 shared seam points. A torn seam would leave 24.
                assert_eq!(out.verts.len(), 20, "{x} {lean}");
                let check = MeshInvariants::compute(&out);
                assert_eq!((check.boundary_edges, check.non_manifold_edges), (0, 0));
                for rise in rises(&out, (x + 10.) * 1e-3) {
                    assert!((rise / 1e-11 - 1.).abs() < 1e-6, "{x} {lean} {rise}");
                }
                // Every corner within 10 nm, also 3 m away from the origin.
                for p in &mesh.verts {
                    let p = *p * 1e-3;
                    assert!(out.verts.iter().any(|q| (*q - p).len_sq() < 1e-16), "{x} {lean}");
                }
            }
        }
    }
}

#[test]
fn a_solid_with_no_square_wall_stays_closed() {
    // Shear the prism sideways in X and Z. The steps still sit at two heights.
    for (dx, dz) in [(0.25, 0.), (-0.5, 0.125), (0.75, -0.25)] {
        let mut mesh = leaning(0., 1.);
        for p in &mut mesh.verts {
            let x = p.x + dx * p.z;
            *p = Vec3::new(x, p.y, p.z + dz * x);
        }
        let bytes = write_glb_bytes_with_unit(&mesh, true, Unit::Millimeter).unwrap();
        let mut out = read_glb_bytes(&bytes).unwrap();
        assert_eq!(out.verts.len(), 20, "{dx} {dz}");
        let check = MeshInvariants::compute(&out);
        assert_eq!((check.boundary_edges, check.non_manifold_edges), (0, 0));
        for p in &mesh.verts {
            let p = *p * 1e-3;
            assert!(out.verts.iter().any(|q| (*q - p).len_sq() < 1e-16), "{dx} {dz}");
        }
        for p in &mut out.verts {
            let z = p.z - dz * p.x;
            *p = Vec3::new(p.x - dx * z, p.y, z);
        }
        for rise in rises(&out, 0.01) {
            assert!((rise / 1e-11 - 1.).abs() < 1e-6, "{dx} {dz} {rise}");
        }
    }
}

#[test]
fn steps_at_four_heights_are_refused() {
    // Leaning along the steps lifts the far pair by 0.625 mm. Two charts hold
    // fine detail at two heights only, so this needs more than one cut.
    let mut mesh = leaning(0., 1.);
    for p in &mut mesh.verts {
        p.y += 0.125 * p.z;
    }
    assert!(refused(&mesh));
}

#[test]
fn a_taper_too_small_for_float32_is_refused_not_flattened() {
    assert!(!refused(&leaning(0., 0.01)));
    for lean in [1e-4, 1e-6, 1e-8] {
        assert!(refused(&leaning(0., lean)), "{lean}");
    }
}

#[test]
fn texture_coordinates_follow_the_slanted_cut() {
    let mut mesh = leaning(0., 1.);
    // A linear map of position, so every cut point has one right answer.
    let uv = |p: Vec3| [(p.x / 32. + p.z / 64.) as f32, (p.y / 128.) as f32];
    for f in &mut mesh.faces {
        f.uvs = f.verts.iter().map(|&i| uv(mesh.verts[i])).collect();
    }
    let bytes = write_glb_bytes_with_unit(&mesh, true, Unit::Millimeter).unwrap();
    let size = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + size]).unwrap();
    let num = |v: &serde_json::Value| v.as_u64().unwrap_or(0) as usize;
    let read = |id: &serde_json::Value, width: usize| -> Vec<Vec<f64>> {
        let a = &doc["accessors"][num(id)];
        let view = &doc["bufferViews"][num(&a["bufferView"])];
        let at = 28 + size + num(&view["byteOffset"]) + num(&a["byteOffset"]);
        let floats: Vec<f64> = bytes[at..at + 4 * width * num(&a["count"])].chunks_exact(4)
            .map(|b| f64::from(f32::from_le_bytes(b.try_into().unwrap()))).collect();
        floats.chunks(width).map(<[f64]>::to_vec).collect()
    };
    let (mut seen, mut on_seam) = (0, 0);
    for node in doc["nodes"].as_array().unwrap().iter().filter(|n| n.get("mesh").is_some()) {
        let part = &doc["meshes"][num(&node["mesh"])]["primitives"][0]["attributes"];
        let (points, uvs) = (read(&part["POSITION"], 3), read(&part["TEXCOORD_0"], 2));
        assert_eq!(points.len(), uvs.len());
        for (q, got) in points.iter().zip(&uvs) {
            let world = |d: usize| {
                let shift = node["translation"][d].as_f64().unwrap_or(0.);
                (q[d] * node["scale"][d].as_f64().unwrap() + shift) * 1e3
            };
            let want = uv(Vec3::new(world(0), -world(2), world(1)));
            assert!((0..2).all(|d| (got[d] - f64::from(want[d])).abs() < 1e-6), "{got:?} {want:?}");
            seen += 1;
            on_seam += usize::from(q[2].abs() == 1.);
        }
    }
    assert!(seen > 20 && on_seam >= 8, "{seen} {on_seam}");
}

#[test]
fn a_bent_face_is_refused() {
    let mut mesh = leaning(0., 1.);
    let far = mesh.verts.iter().position(|p| p.x > 20.5 && p.z > 1.).unwrap();
    mesh.verts[far].x += 0.5;
    assert!(refused(&mesh));
}

#[test]
fn normals_smoothed_across_an_edge_are_refused() {
    let mut mesh = solid(&[
        (0., 1.), (10., 1.), (10., 1. + STEP), (20., 1. + STEP), (23., 80.),
        (20., 101. + STEP), (10., 101. + STEP), (10., 101.), (0., 101.),
    ]);
    assert!(refused(&mesh));
    mesh.smooth_angle_deg = Some(5.);
    assert!(!refused(&mesh));
}

// A corner almost touches the middle of a long slanted wall. No short edge
// joins them, so only the finished surface can show that they met.
fn slit(tip: f64, gap: f64) -> PolyMesh {
    let wall = |y: f64| tip + (y - 61.) * (10. - tip) / 40.;
    solid(&[
        (0., 1.), (20., 1.), (20., 1. + STEP), (30., 1. + STEP), (31., 101. + STEP),
        (25., 101. + STEP), (25., 101.), (22., 101.), (wall(87.) + gap, 87.), (tip, 61.),
        (10., 101.), (0., 101.),
    ])
}

#[test]
fn walls_that_rounding_would_push_through_each_other_are_refused() {
    let (mut kept, mut dropped) = (0, 0);
    for i in 0..400 {
        let tip = 4.5 + f64::from(i) * 1e-3;
        assert!(!refused(&slit(tip, 1e-3)));
        let Ok(bytes) = write_glb_bytes_with_unit(&slit(tip, 1e-7), true, Unit::Millimeter) else {
            dropped += 1;
            continue;
        };
        kept += 1;
        let out = read_glb_bytes(&bytes).unwrap();
        let at = |x: f64, y: f64| *out.verts.iter().filter(|p| p.z.abs() < 1e-9)
            .min_by(|a, b| {
                let d = |p: &Vec3| (p.x - x).powi(2) + (p.y - y).powi(2);
                d(a).total_cmp(&d(b))
            }).unwrap();
        // Where the corner ended up, measured against the wall's own ends.
        let wall = tip + 26. * (10. - tip) / 40.;
        let (a, b, corner) = (at(tip * 1e-3, 61e-3), at(10e-3, 101e-3), at(wall * 1e-3, 87e-3));
        let side = (b - a).cross(corner - a).z;
        assert!(side < 0., "tip {tip}: the corner passed through the wall, {side:e}");
    }
    assert!(kept > 50 && dropped > 50, "{kept} {dropped}");
}
