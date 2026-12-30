use forma_core::export::{write_glb_bytes_with_unit, write_scene_glb_bytes_with_options};
use forma_core::import::read_glb_bytes;
use forma_core::instancing::{GlbSceneOptions, SceneExportNode, Trs};
use forma_core::invariants::MeshInvariants;
use forma_core::math::Vec3;
use forma_core::{PolyMesh, Unit};
use std::sync::Arc;

fn steps(y: f64) -> Result<PolyMesh, String> {
    let points = [
        (0., 0.), (10., 0.), (10., 0.001), (20., 0.001),
        (20., 0.00101), (30., 0.00101), (30., 0.0010101), (40., 0.0010101),
        (40., 0.00101011), (60., 0.00101011), (60., 40.), (0., 40.),
    ];
    let mut mesh = forma_core::primitives::make_extrude_2d(&points, 0., 10., 1)?;
    mesh.translate(Vec3::new(0., y, 0.));
    Ok(mesh)
}

#[test]
fn actual_reader_preserves_steps_across_two_writes() {
    for yup in [false, true] {
        for offset in [0., 0.125, 0.5, 1., -1., 10.] {
            let mut mesh = steps(offset).unwrap();
            for unit in [Unit::Millimeter, Unit::Meter] {
                let bytes = write_glb_bytes_with_unit(&mesh, yup, unit).unwrap();
                mesh = read_glb_bytes(&bytes).unwrap();
                assert_eq!((mesh.verts.len(), mesh.faces.len()), (24, 44));
                assert_eq!(MeshInvariants::compute(&mesh).boundary_edges, 0);
                let mut ys: Vec<_> = mesh.verts.iter()
                    .filter(|p| (p.x - 0.04).abs() < 2e-9 && p.z == 0.)
                    .map(|p| p.y).collect();
                ys.sort_by(f64::total_cmp);
                assert_eq!(ys.len(), 2);
                assert!((ys[0] - (offset + 0.0010101) * 0.001).abs() < 1e-17);
                assert!(((ys[1] - ys[0]) / 1e-11 - 1.).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn grouped_rotated_scaled_instances_restore_origin_before_trs() {
    let mesh = Arc::new(steps(1.).unwrap());
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let nodes: Vec<_> = (0..16).map(|i| SceneExportNode {
        name: "part", group: Some("assembly"), mesh: &mesh,
        trs: Trs { translation: [3., 100. * f64::from(i), 2.],
                   rotation: [0., 0., q, q], scale: [1., 2., 0.5] },
    }).collect();
    for yup in [false, true] {
        for deduplicate in [false, true] {
            let opts = GlbSceneOptions { yup, deduplicate, gpu_instancing: true, preserve_node_names: false };
            let bytes = write_scene_glb_bytes_with_options(&nodes, Unit::Millimeter, opts).unwrap();
            let out = read_glb_bytes(&bytes).unwrap();
            assert_eq!((out.verts.len(), out.faces.len()), (16*24, 16*44));
            for i in 0..16 {
                let mut xs: Vec<_> = out.verts.iter()
                    .filter(|p| (p.y - (0.1*f64::from(i)+0.04)).abs() < 2e-9 && (p.z-0.002).abs()<1e-12)
                    .map(|p| p.x).collect();
                xs.sort_by(f64::total_cmp);
                assert_eq!(xs.len(), 2);
                assert!((xs[1] - (3.-2.*1.0010101)*0.001).abs() < 1e-15);
                assert!(((xs[1]-xs[0])/2e-11-1.).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn mixed_islands_preserve_world_edges_and_materials() {
    let mut mesh = steps(1.).unwrap();
    let mut far = steps(101.).unwrap();
    for v in &mut far.verts {
        if (v.y - 101.00101011).abs() < 1e-12 {
            v.y = 101.0010111; // 1 nm instead of 0.01 nm
        }
    }
    for (m, name) in [(&mut mesh, "near"), (&mut far, "far")] {
        m.add_material(forma_core::mesh::Material { name: name.to_owned(), ..Default::default() });
    }
    mesh.append_mesh(&far);
    for yup in [true, false] {
        let bytes = write_glb_bytes_with_unit(&mesh, yup, Unit::Millimeter).unwrap();
        let out = read_glb_bytes(&bytes).unwrap();
        assert_eq!((out.verts.len(), out.faces.len()), (48, 88));
        assert_eq!(MeshInvariants::compute(&out).boundary_edges, 0);
        assert_eq!(out.materials.len(), 2);
        let mut levels: Vec<_> = out.verts.iter()
            .filter(|p| (p.x-0.04).abs() < 2e-9 && p.z == 0.)
            .map(|p| p.y).collect();
        levels.sort_by(f64::total_cmp);
        assert_eq!(levels.len(), 4);
        assert!(((levels[1]-levels[0])/1e-11-1.).abs() < 1e-6);
        assert!(((levels[3]-levels[2])/1e-9-1.).abs() < 1e-6);
        assert!((levels[2]-levels[0]-0.1).abs() < 1e-14);
    }
}

#[test]
fn shared_surface_cannot_be_silently_torn_apart() {
    let mut mesh = steps(1.).unwrap();
    let n = mesh.verts.len();
    mesh.append_mesh(&steps(101.).unwrap());
    mesh.add_face(vec![0, 1, n+1, n], 3, None);
    assert!(write_glb_bytes_with_unit(&mesh, true, Unit::Millimeter)
        .unwrap_err().contains("GLB precision"));
}

#[test]
fn one_prototype_multiple_instances_does_not_drop_islands() {
    let mut mesh = steps(-101.).unwrap();
    mesh.append_mesh(&steps(1.).unwrap());
    let mesh = Arc::new(mesh);
    let nodes: Vec<_> = (0..5).map(|i| SceneExportNode {
        name: "pair", group: Some("assembly"), mesh: &mesh,
        trs: Trs::from_translation(Vec3::new(80. * f64::from(i), 0., 0.)),
    }).collect();
    let opts = GlbSceneOptions { gpu_instancing: true, ..Default::default() };
    let bytes = write_scene_glb_bytes_with_options(&nodes, Unit::Millimeter, opts).unwrap();
    let out = read_glb_bytes(&bytes).unwrap();
    assert_eq!((out.verts.len(), out.faces.len()), (240, 440));
    assert_eq!(MeshInvariants::compute(&out).boundary_edges, 0);
}

#[test]
fn similar_profiles_must_not_share_different_rises() {
    let near = Arc::new(steps(1.).unwrap());
    let mut far = steps(101.).unwrap();
    for v in &mut far.verts {
        if (v.y - 101.00101011).abs() < 1e-12 {
            v.y += 1e-8;
        }
    }
    let far = Arc::new(far);
    let nodes = [&near, &far].map(|mesh| SceneExportNode {
        name: "step", group: None, mesh, trs: Trs::IDENTITY,
    });
    let bytes = write_scene_glb_bytes_with_options(&nodes, Unit::Millimeter, GlbSceneOptions::default()).unwrap();
    let out = read_glb_bytes(&bytes).unwrap();
    let mut levels: Vec<_> = out.verts.iter()
        .filter(|p| (p.x-0.04).abs()<2e-9 && p.z==0.)
        .map(|p| p.y).collect();
    levels.sort_by(f64::total_cmp);
    assert_eq!(levels.len(), 4);
    assert!(((levels[1]-levels[0])/1e-11-1.).abs() < 1e-6);
    assert!(((levels[3]-levels[2])/2e-11-1.).abs() < 1e-6);
}

#[test]
fn tiny_instance_offsets_survive_automatic_trs_composition() {
    let mut first = steps(1.).unwrap();
    first.scale(Vec3::new(0.001, 0.001, 0.001));
    let mut second = first.clone();
    second.translate(Vec3::new(0.08, 0., 0.));
    let a = Arc::new(first);
    let b = Arc::new(second);
    let nodes = [
        SceneExportNode { name: "a", group: None, mesh: &a, trs: Trs::IDENTITY },
        SceneExportNode { name: "b", group: None, mesh: &b,
            trs: Trs::from_translation(Vec3::new(0., 1e-11, 0.)) },
    ];
    let bytes = write_scene_glb_bytes_with_options(&nodes, Unit::Meter, GlbSceneOptions::default()).unwrap();
    let mesh = read_glb_bytes(&bytes).unwrap();
    let low = |x: f64| mesh.verts.iter().filter(|p| (p.x-x).abs()<2e-9)
        .map(|p| p.y).fold(f64::INFINITY, f64::min);
    assert!((low(0.12)-low(0.04)-1e-11).abs()<1e-17);
}

#[test]
fn translated_copies_keep_the_reference_rise_in_single_and_scene_paths() {
    for step in [-110., -80., -55., 50., 75., 120.] {
        let first = steps(1.).unwrap();
        let mut other = first.clone();
        other.translate(Vec3::new(0., step, 0.));
        let mut both = first;
        both.append_mesh(&other);
        let mesh = Arc::new(both);
        let node = SceneExportNode { name: "pair", group: None, mesh: &mesh, trs: Trs::IDENTITY };
        for bytes in [
            write_glb_bytes_with_unit(&mesh, true, Unit::Millimeter).unwrap(),
            write_scene_glb_bytes_with_options(&[node], Unit::Millimeter, GlbSceneOptions::default()).unwrap(),
        ] {
            let out = read_glb_bytes(&bytes).unwrap();
            let mut levels: Vec<_> = out.verts.iter()
                .filter(|p| (p.x-0.04).abs()<2e-9 && p.z==0.)
                .map(|p| p.y).collect();
            levels.sort_by(f64::total_cmp);
            assert_eq!(levels.len(), 4);
            for pair in levels.chunks_exact(2) {
                assert!(((pair[1]-pair[0])/1e-11-1.).abs()<1e-6, "step {step}");
            }
        }
    }
}
