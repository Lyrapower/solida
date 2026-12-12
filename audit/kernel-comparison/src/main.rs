//! Same inputs through three pure-Rust boolean kernels: manifold-rust 0.19.6 (solida's),
//! boolmesh 0.2.3, meshbool (git, Manifold v3.5.1 port). Every result is judged by the same
//! independent checks computed here from the output triangles: volume (divergence theorem,
//! relative to the bbox centre) and closedness (each directed edge matched by its reverse).
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

type Soup = (Vec<f64>, Vec<usize>); // flat xyz, flat tri indices

fn judge(s: &Soup) -> (f64, bool, usize) {
    let (p, t) = s;
    if t.is_empty() {
        return (0.0, true, 0);
    }
    let n = p.len() / 3;
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for i in 0..n {
        for k in 0..3 {
            lo[k] = lo[k].min(p[3 * i + k]);
            hi[k] = hi[k].max(p[3 * i + k]);
        }
    }
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let q = |i: usize| [p[3 * i] - c[0], p[3 * i + 1] - c[1], p[3 * i + 2] - c[2]];
    let mut vol = 0.0;
    for tri in t.chunks_exact(3) {
        let (a, b, d) = (q(tri[0]), q(tri[1]), q(tri[2]));
        vol += (a[0] * (b[1] * d[2] - b[2] * d[1]) - a[1] * (b[0] * d[2] - b[2] * d[0]) + a[2] * (b[0] * d[1] - b[1] * d[0])) / 6.0;
    }
    // weld identical positions, then directed-edge balance
    let mut id = std::collections::HashMap::new();
    let key: Vec<usize> = (0..n)
        .map(|i| {
            let k = (p[3 * i].to_bits(), p[3 * i + 1].to_bits(), p[3 * i + 2].to_bits());
            let l = id.len();
            *id.entry(k).or_insert(l)
        })
        .collect();
    let mut bal: std::collections::HashMap<(usize, usize), i64> = std::collections::HashMap::new();
    for tri in t.chunks_exact(3) {
        for e in 0..3 {
            let (a, b) = (key[tri[e]], key[tri[(e + 1) % 3]]);
            if a == b {
                continue;
            }
            *bal.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    (vol, bal.values().all(|&v| v == 0), t.len() / 3)
}

trait Kernel {
    type M;
    fn name() -> &'static str;
    fn make(s: &Soup) -> Result<Self::M, String>;
    fn op(a: &Self::M, b: &Self::M, op: &str) -> Result<Self::M, String>;
    fn out(m: &Self::M) -> Soup;
}

struct Mr;
impl Kernel for Mr {
    type M = manifold_rust::manifold::Manifold;
    fn name() -> &'static str { "manifold-rust 0.19.6" }
    fn make(s: &Soup) -> Result<Self::M, String> {
        let g = manifold_rust::types::MeshGL64 { num_prop: 3, vert_properties: s.0.clone(), tri_verts: s.1.iter().map(|&i| i as u64).collect(), ..Default::default() };
        let m = Self::M::from_mesh_gl64(&g);
        if m.status() == manifold_rust::types::Error::NoError { Ok(m) } else { Err(format!("{:?}", m.status())) }
    }
    fn op(a: &Self::M, b: &Self::M, op: &str) -> Result<Self::M, String> {
        let r = match op { "add" => a.union(b), "cut" => a.difference(b), _ => a.intersection(b) };
        if r.status() == manifold_rust::types::Error::NoError { Ok(r) } else { Err(format!("{:?}", r.status())) }
    }
    fn out(m: &Self::M) -> Soup {
        let g = m.get_mesh_gl64(-1);
        let np = g.num_prop as usize;
        (g.vert_properties.chunks_exact(np).flat_map(|v| v[..3].to_vec()).collect(), g.tri_verts.iter().map(|&i| i as usize).collect())
    }
}

struct Bm;
/// boolmesh has no empty manifold: a boolean whose result is empty returns
/// Err("empty pos matrix"). The adapter represents that as None and applies the set rules
/// (∅ ∪ X = X, ∅ − X = ∅, ∅ ∩ X = ∅, X − ∅ = X ...). Any other error is reported as an error;
/// a None where the exact answer is not empty shows up as a wrong volume.
impl Kernel for Bm {
    type M = Option<boolmesh::prelude::Manifold>;
    fn name() -> &'static str { "boolmesh 0.2.3" }
    fn make(s: &Soup) -> Result<Self::M, String> { boolmesh::prelude::Manifold::new(&s.0, &s.1).map(Some) }
    fn op(a: &Self::M, b: &Self::M, op: &str) -> Result<Self::M, String> {
        match (a, b, op) {
            (None, _, "add") => return Ok(b.clone()),
            (_, None, "add") | (_, None, "cut") => return Ok(a.clone()),
            (None, _, _) | (_, None, _) => return Ok(None),
            _ => {}
        }
        let t = match op { "add" => boolmesh::prelude::OpType::Add, "cut" => boolmesh::prelude::OpType::Subtract, _ => boolmesh::prelude::OpType::Intersect };
        match boolmesh::compute_boolean(a.as_ref().unwrap(), b.as_ref().unwrap(), t) {
            Ok(m) => Ok(Some(m)),
            Err(e) if e == "empty pos matrix" => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn out(m: &Self::M) -> Soup {
        match m {
            Some(m) => (m.ps.iter().flat_map(|v| [v.x, v.y, v.z]).collect(), m.hs.iter().map(|h| h.tail).collect()),
            None => (vec![], vec![]),
        }
    }
}

struct Mb;
impl Kernel for Mb {
    type M = meshbool::MeshBool;
    fn name() -> &'static str { "meshbool (git 28d2925)" }
    fn make(s: &Soup) -> Result<Self::M, String> {
        let mut g = meshbool::MeshGL64::default();
        g.num_prop = 3;
        g.vert_properties = s.0.clone();
        g.tri_verts = s.1.iter().map(|&i| i as u64).collect();
        let m = Self::M::from_meshgl(&g);
        if format!("{:?}", m.status()) == "NoError" { Ok(m) } else { Err(format!("{:?}", m.status())) }
    }
    fn op(a: &Self::M, b: &Self::M, op: &str) -> Result<Self::M, String> {
        let r = match op { "add" => a + b, "cut" => a - b, _ => a ^ b };
        if format!("{:?}", r.status()) == "NoError" { Ok(r) } else { Err(format!("{:?}", r.status())) }
    }
    fn out(m: &Self::M) -> Soup {
        let g = m.get_mesh_gl_64(-1);
        let np = g.num_prop as usize;
        (g.vert_properties.chunks_exact(np).flat_map(|v| v[..3].to_vec()).collect(), g.tri_verts.iter().map(|&i| i as usize).collect())
    }
}

fn run<K: Kernel>(c: &serde_json::Value) -> serde_json::Value {
    let solids: Vec<Soup> = c["solids"].as_array().unwrap().iter().map(|s| {
        (s["p"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect(), s["t"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect())
    }).collect();
    let ops: Vec<String> = c["ops"].as_array().unwrap().iter().map(|o| o.as_str().unwrap().to_string()).collect();
    let t0 = Instant::now();
    let r = catch_unwind(AssertUnwindSafe(|| -> Result<Soup, String> {
        let mut m = K::make(&solids[0])?;
        for (op, s) in ops.iter().zip(&solids[1..]) {
            let o = K::make(s)?;
            m = K::op(&m, &o, op)?;
        }
        Ok(K::out(&m))
    }));
    let us = t0.elapsed().as_micros() as u64;
    match r {
        Ok(Ok(soup)) => {
            let (vol, closed, tris) = judge(&soup);
            serde_json::json!({"kernel": K::name(), "id": c["id"], "status": "ok", "vol": vol, "closed": closed, "tris": tris, "us": us})
        }
        Ok(Err(e)) => serde_json::json!({"kernel": K::name(), "id": c["id"], "status": "error", "error": e, "us": us}),
        Err(p) => {
            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            serde_json::json!({"kernel": K::name(), "id": c["id"], "status": "panic", "error": msg.chars().take(160).collect::<String>(), "us": us})
        }
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let which = std::env::args().nth(1).unwrap();
    let path = std::env::args().nth(2).unwrap();
    let cases: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for c in cases.as_array().unwrap() {
        let r = match which.as_str() { "mr" => run::<Mr>(c), "bm" => run::<Bm>(c), _ => run::<Mb>(c) };
        println!("{r}");
    }
}
