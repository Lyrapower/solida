// A reconstruction of the CC0-1.0 stair-step fixture by raykholo:
// https://github.com/tangency-labs/models/pull/21
// Pinned outside input: 11eb06a0c2949cb9c6cfb747f027540801faed62.
// This checks OBJ coordinate serialization, not STEP import or healing.
use forma_core::export::{write_obj_bytes, write_scene_obj_bytes};
use forma_core::primitives::make_extrude_2d;
use forma_core::PolyMesh;

fn fixture() -> PolyMesh {
    make_extrude_2d(
        &[
            (0.0, 0.0), (10.0, 0.0), (10.0, 0.001), (20.0, 0.001),
            (20.0, 0.00101), (30.0, 0.00101), (30.0, 0.0010101),
            (40.0, 0.0010101), (40.0, 0.00101011), (60.0, 0.00101011),
            (60.0, 40.0), (0.0, 40.0),
        ],
        0.0, 10.0, 1,
    ).expect("extrude external staircase")
}
fn vertices(bytes: &[u8]) -> Vec<[f64; 3]> {
    let text = std::str::from_utf8(bytes).expect("OBJ UTF-8");
    text.lines().filter_map(|line| {
        let rest = line.strip_prefix("v ")?;
        let mut tokens = rest.split_whitespace();
        let v = std::array::from_fn(|_| tokens.next().expect("coordinate")
            .parse::<f64>().expect("valid decimal"));
        assert!(tokens.next().is_none(), "three coordinates only");
        Some(v)
    }).collect()
}
fn expected(mesh: &PolyMesh) -> Vec<[f64; 3]> {
    mesh.verts.iter().map(|v| [v.x, v.y, v.z]).collect()
}
#[test]
fn single_obj_retains_sub_nanometer_steps() {
    let mesh = fixture();
    let actual = vertices(&write_obj_bytes(&mesh).expect("OBJ export"));
    assert_eq!(actual, expected(&mesh), "reader must recover every source coordinate");
    for x in [10.0, 20.0, 30.0, 40.0] {
        let mut ys: Vec<_> = actual.iter().filter(|p| p[0] == x && p[2] == 0.0).map(|p| p[1]).collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup();
        assert_eq!(ys.len(), 2, "step at x={x} collapsed");
    }
}
#[test]
fn scene_obj_retains_sub_nanometer_steps() {
    let mesh = fixture();
    let actual = vertices(&write_scene_obj_bytes(&[("first", &mesh), ("second", &mesh)]).expect("scene OBJ export"));
    let expected = expected(&mesh);
    assert_eq!(actual.len(), expected.len() * 2);
    assert_eq!(&actual[..expected.len()], expected.as_slice());
    assert_eq!(&actual[expected.len()..], expected.as_slice());
}
