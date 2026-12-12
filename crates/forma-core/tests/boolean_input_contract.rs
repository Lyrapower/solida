use forma_core::boolean::{boolean_op, boolean_batch, BoolOp};
use forma_core::primitives::make_box;
#[test]
fn malformed_inputs_reject_before_geometry() {
    let good = make_box(2.0, 2.0, 2.0, 0);
    for case in 0..4 {
        let mut bad = good.clone();
        match case {
            0 => bad.verts[0].x = f64::NAN,
            1 => bad.faces[0].verts[0] = usize::MAX,
            2 => bad.faces[0].verts.clear(),
            _ => bad.faces[0].verts[1] = bad.faces[0].verts[0],
        }
        for op in [BoolOp::Union, BoolOp::Difference, BoolOp::Intersect] {
            assert!(boolean_op(&bad, &good, op, None, 1).is_err());
            assert!(boolean_op(&good, &bad, op, None, 1).is_err());
            assert!(boolean_batch(&good, &[good.clone(), bad.clone()], op, None, 1).is_err());
            assert!(boolean_batch(&bad, &[], op, None, 1).is_err());
        }
    }
}
