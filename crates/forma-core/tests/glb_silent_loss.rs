//! Details that used to vanish from an export that reported success.
use forma_core::export::{
    glb_flattened_faces, glb_flattened_warning, write_glb_bytes_with_unit,
    write_scene_glb_bytes_with_options,
};
use forma_core::import::read_glb_bytes;
use forma_core::instancing::{GlbSceneOptions, SceneExportNode, Trs};
use forma_core::invariants::MeshInvariants;
use forma_core::math::Vec3;
use forma_core::{PolyMesh, Unit};
use std::sync::Arc;

fn solid(points: &[(f64, f64)]) -> PolyMesh {
    forma_core::primitives::make_extrude_2d(points, 0., 5., 1).expect("valid profile")
}

fn single(mesh: &PolyMesh) -> Result<Vec<u8>, String> {
    write_glb_bytes_with_unit(mesh, true, Unit::Millimeter)
}

fn scene(meshes: &[&Arc<PolyMesh>]) -> Result<Vec<u8>, String> {
    let names = ["a", "b"];
    let nodes: Vec<_> = meshes.iter().zip(names)
        .map(|(mesh, name)| SceneExportNode { name, group: None, mesh, trs: Trs::IDENTITY }).collect();
    write_scene_glb_bytes_with_options(&nodes, Unit::Millimeter, GlbSceneOptions::default())
}

fn mesh_count(bytes: &[u8]) -> usize {
    let size = u32::from_le_bytes(bytes[12..16].try_into().expect("length")) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + size]).expect("json");
    doc["meshes"].as_array().map_or(0, Vec::len)
}

/// Notches whose two lips are `gap` apart, with no edge joining the lips.
fn notched(at: &[f64], gap: f64) -> PolyMesh {
    let mut points = vec![(0., 1.), (100., 1.), (100., 51.)];
    for &x in at.iter().rev() {
        points.extend([(x + gap, 51.), (x - 7., 21.), (x, 51.)]);
    }
    points.push((0., 51.));
    solid(&points)
}

fn wall(top: f64) -> PolyMesh {
    solid(&[(0., 0.), (20., 0.), (20. + top, 100.), (0., 100.)])
}

/// Width gained by the right wall between its foot and its top, in mm.
fn lean(mesh: &PolyMesh) -> f64 {
    let right = |top: bool| mesh.verts.iter().filter(|p| (p.y > 0.05) == top)
        .map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    (right(true) - right(false)) * 1e3
}

#[test]
fn a_narrow_notch_stays_open() {
    for gap in [1e-5, 1e-6, 1e-7, 1e-8] {
        let mesh = Arc::new(notched(&[63.7], gap));
        for bytes in [single(&mesh).unwrap(), scene(&[&mesh]).unwrap()] {
            let out = read_glb_bytes(&bytes).unwrap();
            assert_eq!(out.verts.len(), mesh.verts.len(), "{gap}: lips welded");
            let check = MeshInvariants::compute(&out);
            assert_eq!((check.boundary_edges, check.non_manifold_edges), (0, 0), "{gap}");
            assert_eq!(glb_flattened_faces(&bytes), 0);
        }
    }
}

#[test]
fn two_notches_no_origin_can_keep_are_an_error() {
    assert!(single(&notched(&[33.3, 77.7], 1e-3)).is_ok());
    let mesh = Arc::new(notched(&[33.3, 77.7], 1e-8));
    for result in [single(&mesh), scene(&[&mesh])] {
        assert!(result.unwrap_err().contains("GLB precision"));
    }
}

#[test]
fn a_slight_lean_survives() {
    for top in [1e-4, 1e-5, 1e-6, 1e-7, 1e-8, -1e-8] {
        let mesh = Arc::new(wall(top));
        for bytes in [single(&mesh).unwrap(), scene(&[&mesh]).unwrap()] {
            let got = lean(&read_glb_bytes(&bytes).unwrap());
            assert!((got / top - 1.).abs() < 1e-3, "{top}: {got}");
            assert_eq!(glb_flattened_faces(&bytes), 0);
        }
    }
}

#[test]
fn two_leaning_walls_use_two_charts() {
    let mesh = Arc::new(solid(&[(0., 0.), (20., 0.), (20. + 1e-8, 100.), (-1e-8, 100.)]));
    for bytes in [single(&mesh).unwrap(), scene(&[&mesh]).unwrap()] {
        let out = read_glb_bytes(&bytes).unwrap();
        assert!((lean(&out) / 1e-8 - 1.).abs() < 1e-3);
        let left = |top: bool| out.verts.iter().filter(|p| (p.y > 0.05) == top)
            .map(|p| p.x).fold(f64::INFINITY, f64::min);
        assert!(((left(false) - left(true)) / 1e-11 - 1.).abs() < 1e-3);
        let check = MeshInvariants::compute(&out);
        assert_eq!((check.boundary_edges, check.non_manifold_edges), (0, 0));
        assert_eq!(glb_flattened_faces(&bytes), 0);
    }
}

#[test]
fn a_lean_that_cannot_be_kept_is_reported() {
    // Three walls lean at X = 0, 10 and 20. Two charts hold two of them.
    let mesh = Arc::new(solid(&[
        (0., 0.), (20., 0.), (20. + 1e-8, 100.), (10. + 1e-8, 100.), (10., 0.5), (1e-8, 100.),
    ]));
    for bytes in [single(&mesh).unwrap(), scene(&[&mesh]).unwrap()] {
        assert!(glb_flattened_faces(&bytes) > 0);
        assert!(glb_flattened_warning(&bytes).unwrap().starts_with("WARN: "));
    }
    let plain = single(&wall(0.)).unwrap();
    assert_eq!((glb_flattened_faces(&plain), glb_flattened_warning(&plain)), (0, None));
    assert_eq!(glb_flattened_faces(b"glTF"), 0);
}

#[test]
fn a_leaning_part_is_not_merged_with_a_straight_one() {
    for top in [1e-5, 1e-6, 1e-8] {
        let (straight, leaning) = (Arc::new(wall(0.)), Arc::new(wall(top)));
        for pair in [[&straight, &leaning], [&leaning, &straight]] {
            let bytes = scene(&pair).unwrap();
            assert_eq!(mesh_count(&bytes), 2, "{top}");
            // Summed over both parts, only the leaning one may move: two depths.
            let out = read_glb_bytes(&bytes).unwrap();
            let sum = |high: bool| out.verts.iter().filter(|p| p.x > 0.019 && (p.y > 0.05) == high)
                .map(|p| (p.x - 0.02) * 1e3).sum::<f64>();
            assert!(((sum(true) - sum(false)) / (2. * top) - 1.).abs() < 1e-3, "{top}");
        }
    }
}

#[test]
fn real_copies_still_share_one_mesh() {
    let a = Arc::new(wall(0.));
    let mut moved = wall(0.);
    for p in &mut moved.verts {
        *p = Vec3::new(p.x + 731.3, p.y - 0.1, p.z + 9.7);
    }
    let b = Arc::new(moved);
    assert_eq!(mesh_count(&scene(&[&a, &b]).unwrap()), 1);
}
