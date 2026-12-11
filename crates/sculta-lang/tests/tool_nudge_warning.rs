//! #490 v2: exercises real geometry, not an injected warning or a fake kernel.
use sculta_core::boolean::BOOLEAN_APPROXIMATE_CODE as CODE;
use sculta_core::{Observation, Scene};
use sculta_lang::{eval_script_typed, Dialect};

const CORNER: &str = "p = box(2,2,2) | add(box(1,1,1), at=(1.5,1.5,1.5))";
const EDGE: &str = "p = cyl(1,2,segs=64) | add(box(2,2,2),at=(2,0,0))";
const DIAMOND: &str = "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1,1,segs=4))";
const EXACT: &str = "p = box(2,2,2) | add(box(2,2,2), at=(1,0,0))";

fn eval(strict: bool, dialect: Dialect, src: &str) -> (Observation, Scene) {
    let mut s = Scene::new();
    s.strict_manifold = strict;
    let obs = eval_script_typed(&mut s, dialect, src).expect("script evaluates");
    (obs, s)
}
fn nudge_warnings(o: &Observation) -> Vec<&String> {
    o.warnings.iter().filter(|m| m.contains(CODE)).collect()
}

#[test]
fn issue_490_real_contact_cases_are_reported_or_rejected() {
    for (src, ideal) in [
        (CORNER, 9.0),
        (EDGE, 8.0 + 64.0 * (std::f64::consts::TAU / 64.0).sin()),
        (DIAMOND, 14.0),
    ] {
        let (o, _) = eval(false, Dialect::Pipe, src);
        assert!(o.ok && o.boolean_approximate, "{src}: {o:?}");
        let n = nudge_warnings(&o);
        assert_eq!(n.len(), 1, "{src}: {:?}", o.warnings);
        assert!(n[0].contains("line 1: | add()"));
        let d: f64 = n[0]
            .split("displacement=")
            .nth(1)
            .expect("distance field")
            .split_whitespace()
            .next()
            .expect("distance token")
            .parse()
            .expect("finite displacement");
        assert!(d > 1e-6 && d < 1e-3, "{d}");
        let inv = &o.parts["p"];
        assert!(inv.watertight && inv.consistent_winding && inv.non_manifold_edges == 0);
        assert!(
            (inv.volume - ideal).abs() < 0.01,
            "not an exactness assertion: {}",
            inv.volume
        );
        assert!((inv.volume - ideal).abs() > 1e-9, "fixture no longer exercises current approximate path; update the regression only after independent exactness validation");
        let mut s = Scene::new();
        s.strict_manifold = true;
        let err =
            eval_script_typed(&mut s, Dialect::Pipe, src).expect_err("strict rejects perturbation");
        assert!(
            err.is_invariant_violation() && err.to_string().contains(CODE),
            "{err}"
        );
        assert!(s.part_names().is_empty());
        assert!(!s.observe(0.0, None).boolean_approximate);
    }
}

#[test]
fn exact_controls_are_clean_and_warning_has_correct_statement() {
    for strict in [false, true] {
        for src in [
            EXACT,
            "p = cyl(2,2,segs=64) | cut(cyl(1,3,segs=64))",
            "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1.5,1,segs=4))",
        ] {
            let (o, _) = eval(strict, Dialect::Pipe, src);
            assert!(
                o.ok && !o.boolean_approximate && nudge_warnings(&o).is_empty(),
                "{src}: {o:?}"
            );
        }
    }
    let (o, _) = eval(
        false,
        Dialect::Pipe,
        &format!(
            "{}\n{}",
            CORNER.replace("p =", "a ="),
            EXACT.replace("p =", "b =")
        ),
    );
    assert_eq!(nudge_warnings(&o).len(), 1);
    assert!(nudge_warnings(&o)[0].starts_with("line 1:"));
    assert!((o.parts["b"].volume - 12.0).abs() < 1e-9);
    assert_eq!(o.parts["b"].components, 1);
}

#[test]
fn compact_named_and_inline_tools_and_nested_operations_cannot_bypass() {
    for (dialect, src) in [
        (
            Dialect::Compact,
            "new a box 2 2 2\nnew b box 1 1 1 @ 1.5 1.5 1.5\nadd a b",
        ),
        (
            Dialect::Compact,
            "new a box 2 2 2\nadd a box 1 1 1 @ 1.5 1.5 1.5",
        ),
        (Dialect::Pipe, "p = box(1,1,1,at=[(0,0,0),(1,1,1)])"),
        (
            Dialect::Pipe,
            "p = box(1,1,1) | array(2,step=(1,1,1),union=true)",
        ),
    ] {
        let (o, _) = eval(false, dialect, src);
        assert!(
            o.boolean_approximate && !nudge_warnings(&o).is_empty(),
            "{src}: {o:?}"
        );
        let mut s = Scene::new();
        s.strict_manifold = true;
        let err = eval_script_typed(&mut s, dialect, src).expect_err("strict fails closed");
        assert!(err.to_string().contains(CODE), "{src}: {err}");
        assert!(s.part_names().is_empty());
    }
}

#[test]
fn failed_transaction_and_scene_switch_do_not_launder_or_leak_nudges() {
    let mut s = Scene::new();
    eval_script_typed(&mut s, Dialect::Pipe, "base=box(1,1,1)").expect("base");
    let rev = s.revision();
    let fp = s.get_part("base").expect("base").geometry_fingerprint();
    assert!(eval_script_typed(&mut s, Dialect::Pipe, &format!("{CORNER}\nq=box(-1,1,1)")).is_err());
    assert_eq!(s.revision(), rev);
    assert_eq!(s.get_part("base").expect("base").geometry_fingerprint(), fp);
    assert!(!s.observe(0.0, None).boolean_approximate);
    assert!(s.get_part("p").is_err());
    let o = eval_script_typed(&mut s, Dialect::Pipe, CORNER).expect("permissive");
    assert!(o.boolean_approximate);
    let o =
        eval_script_typed(&mut s, Dialect::Pipe, "q=box(1,1,1,at=(10,0,0))").expect("next eval");
    assert!(o.boolean_approximate && !nudge_warnings(&o).is_empty());
    s.take_warnings();
    assert!(s.observe(0.0, None).boolean_approximate);
    assert!(s
        .lint(Default::default())
        .findings
        .iter()
        .any(|f| f.code == CODE));
    s.undo().expect("undo");
    s.strict_manifold = true;
    assert!(eval_script_typed(&mut s, Dialect::Pipe, EXACT)
        .expect_err("tainted session")
        .to_string()
        .contains(CODE));
    assert!(s.export_part_glb_bytes(None).is_err());
    assert!(!eval(true, Dialect::Pipe, EXACT).0.boolean_approximate);
}

#[test]
fn direct_parser_public_entries_use_transactional_policy() {
    let mut s = Scene::new();
    s.strict_manifold = true;
    assert!(sculta_lang::pipeline::eval_pipe_typed(&mut s, CORNER)
        .expect_err("pipe direct")
        .to_string()
        .contains(CODE));
    assert!(s.part_names().is_empty());
    assert!(sculta_lang::compact::eval_compact(
        &mut s,
        "new a box 2 2 2\nadd a box 1 1 1 @ 1.5 1.5 1.5"
    )
    .expect_err("compact direct")
    .contains(CODE));
    assert!(s.part_names().is_empty());
}
