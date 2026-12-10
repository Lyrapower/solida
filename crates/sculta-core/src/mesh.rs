//! Polyhedral B-Rep mesh with double-precision vertices, half-edge adjacency queries,
//! persistent topological lineage, and semantic face tags.

use crate::analytic::{AnalyticSurface, SurfaceRef};
use crate::math::{Aabb, Vec3};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use std::collections::{BTreeMap, HashMap};

pub type LineageId = u64;

#[inline]
fn default_emissive_strength() -> f32 {
    1.0
}

#[inline]
fn default_ior() -> f32 {
    1.5
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Material {
    pub name: String,
    /// Display sRGB `[r, g, b]` plus linear `alpha` in `0.0..=1.0`.
    /// Converted to linear RGB on glTF 2.0 `baseColorFactor` export.
    pub color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Display sRGB emissive color `[r, g, b]` in `0.0..=1.0` (all zeros = non-emissive).
    #[serde(default)]
    pub emissive: [f32; 3],
    /// Emissive intensity multiplier (`>= 0.0`, default `1.0`; emits `KHR_materials_emissive_strength` when `!= 1.0`).
    #[serde(default = "default_emissive_strength")]
    pub emissive_strength: f32,
    /// Optical transmission factor `0.0..=1.0` (`KHR_materials_transmission`) for glass/water.
    #[serde(default)]
    pub transmission: f32,
    /// Index of refraction (`1.0..=3.0`, default `1.5`; emits `KHR_materials_ior` when `!= 1.5`).
    #[serde(default = "default_ior")]
    pub ior: f32,
    /// Render both sides of faces (emits glTF `doubleSided: true`).
    #[serde(default)]
    pub double_sided: bool,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            name: "default".into(),
            color: [0.78, 0.80, 0.84, 1.0],
            metallic: 0.0,
            roughness: 0.55,
            emissive: [0.0, 0.0, 0.0],
            emissive_strength: 1.0,
            transmission: 0.0,
            ior: 1.5,
            double_sided: false,
        }
    }
}

/// Where a part's exported glTF node origin (pivot) sits. Geometry is written relative to the
/// pivot and the node is translated to it, so the part lands in the same world position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum Pivot {
    /// World origin: vertices stay in world space and the node has no translation (legacy behaviour).
    #[default]
    Origin,
    /// Bounding-box centre.
    Center,
    /// Bounding-box bottom centre (centre in X/Y, minimum Z): the usual engine "BottomCenter" pivot.
    Base,
    /// Explicit point in model coordinates (for example a hinge axis).
    Point([f64; 3]),
}

impl Pivot {
    /// Parse a named pivot mode: `origin`, `center`/`centre`, or `base`/`bottom`.
    pub fn parse(name: &str) -> Result<Self, String> {
        match name.trim().to_ascii_lowercase().as_str() {
            "origin" | "world" => Ok(Pivot::Origin),
            "center" | "centre" => Ok(Pivot::Center),
            "base" | "bottom" => Ok(Pivot::Base),
            other => Err(format!(
                "unknown pivot '{other}' (expected origin, center, base, or a point (x,y,z))"
            )),
        }
    }

    /// Resolve the pivot to a point in model coordinates for `mesh`.
    pub fn resolve(&self, mesh: &PolyMesh) -> Vec3 {
        match *self {
            Pivot::Origin => Vec3::ZERO,
            Pivot::Point(p) => Vec3::new(p[0], p[1], p[2]),
            Pivot::Center | Pivot::Base => {
                if mesh.verts.is_empty() {
                    return Vec3::ZERO;
                }
                let bb = mesh.aabb();
                let c = (bb.min + bb.max) * 0.5;
                if *self == Pivot::Base {
                    Vec3::new(c.x, c.y, bb.min.z)
                } else {
                    c
                }
            }
        }
    }

    /// Short label used in diagnostics and glTF extras.
    pub fn label(&self) -> String {
        match *self {
            Pivot::Origin => "origin".into(),
            Pivot::Center => "center".into(),
            Pivot::Base => "base".into(),
            Pivot::Point(p) => format!("({}, {}, {})", p[0], p[1], p[2]),
        }
    }
}

/// Optional rendering & decal metadata boxed on [`PolyMesh`] so intermediate CSG primitives
/// pay only 8 bytes and zero heap allocations when unused.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MeshRenderMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tangent_mode: Option<TangentMode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decal_anchors: Vec<DecalAnchor>,
}
/// Tangent-frame generation policy for glTF 2.0 `TANGENT` (`VEC4`) export.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TangentMode {
    /// MikkTSpace-style UV-derivative tangent frame weighted by corner opening angle.
    Mikk,
    /// Analytic circumferential/radial spun-metal tangent frame (`T = normalize(axis × (p - origin))`
    /// orthogonalized against `N`) around `(origin, axis)`.
    Radial { origin: Vec3, axis: Vec3 },
}

/// Oriented bounding-box (OBB) projection frame for compositing high-DPI 2D decals
/// (e.g. from Clipen) onto 3D surfaces at render or texture-bake time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecalAnchor {
    pub name: String,
    /// Anchor center on/near the target surface in model coordinates.
    pub origin: Vec3,
    /// Outward unit surface normal (`+Z` of the decal frame; projection shoots along `-normal`).
    pub normal: Vec3,
    /// Unit artwork "up" vector (`+Y` of the 2D decal, orthogonal to `normal`).
    pub up: Vec3,
    /// `[width, height, depth]` of the projection OBB in model units.
    pub size: [f64; 3],
    /// Optional compositor preset or tag (e.g. `"silkscreen"`, `"foil_sticker"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

impl DecalAnchor {
    /// Construct a validated, orthonormalized [`DecalAnchor`].
    ///
    /// # Errors
    /// Returns an error if `name` is empty, coordinates/dimensions are non-finite or non-positive,
    /// `normal` is zero-length, or an explicit `up` vector is parallel to `normal`.
    pub fn try_new(
        name: impl Into<String>,
        origin: Vec3,
        normal: Vec3,
        up: Option<Vec3>,
        size: [f64; 3],
        mode: Option<String>,
    ) -> Result<Self, String> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err("decal_anchor: name must not be empty".into());
        }
        if !origin.is_finite()
            || !normal.is_finite()
            || !size.iter().all(|x| x.is_finite() && *x > 1e-9)
        {
            return Err(format!(
                "decal_anchor '{name}': origin, normal, and positive size=[w,h,d] must be finite"
            ));
        }
        let n_len = normal.len();
        if n_len <= 1e-12 {
            return Err(format!(
                "decal_anchor '{name}': normal vector must be non-zero"
            ));
        }
        let n = normal / n_len;
        let u = if let Some(u_raw) = up {
            if !u_raw.is_finite() || u_raw.len_sq() <= 1e-18 {
                return Err(format!(
                    "decal_anchor '{name}': up vector must be finite and non-zero"
                ));
            }
            let proj = u_raw - n * n.dot(u_raw);
            let pl = proj.len();
            if pl <= 1e-9 {
                return Err(format!(
                    "decal_anchor '{name}': up vector ({:.3},{:.3},{:.3}) cannot be parallel to normal ({:.3},{:.3},{:.3})",
                    u_raw.x, u_raw.y, u_raw.z, n.x, n.y, n.z
                ));
            }
            proj / pl
        } else {
            let seed = if n.z.abs() > 0.9 { Vec3::Y } else { Vec3::Z };
            (seed - n * n.dot(seed)).normalized()
        };
        Ok(Self {
            name,
            origin,
            normal: n,
            up: u,
            size,
            mode: mode.filter(|s| !s.trim().is_empty()),
        })
    }

    /// Right-handed artwork `+X` basis vector (`right × up == normal`).
    #[inline]
    #[must_use]
    pub fn right(&self) -> Vec3 {
        self.up.cross(self.normal).normalized()
    }

    #[inline]
    #[must_use]
    pub fn translated(&self, delta: Vec3) -> Self {
        let mut out = self.clone();
        out.origin += delta;
        out
    }

    #[must_use]
    pub fn rotated_mat3(&self, m: &[[f64; 3]; 3]) -> Self {
        let n = self.normal.mul_mat3(m).normalized();
        let u_raw = self.up.mul_mat3(m);
        let u_proj = u_raw - n * n.dot(u_raw);
        let u = if u_proj.len_sq() > 1e-18 {
            u_proj.normalized()
        } else {
            let seed = if n.z.abs() > 0.9 { Vec3::Y } else { Vec3::Z };
            (seed - n * n.dot(seed)).normalized()
        };
        Self {
            name: self.name.clone(),
            origin: self.origin.mul_mat3(m),
            normal: n,
            up: u,
            size: self.size,
            mode: self.mode.clone(),
        }
    }

    #[must_use]
    pub fn scaled(&self, s: Vec3) -> Self {
        let r0 = self.right();
        let scale_vec = |v: Vec3| Vec3::new(v.x * s.x, v.y * s.y, v.z * s.z);
        let sx_r = scale_vec(r0).len().max(1e-12);
        let sy_u = scale_vec(self.up).len().max(1e-12);
        let sz_n = scale_vec(self.normal).len().max(1e-12);

        // Surface normal transforms by inverse-transpose (reflecting across negative axes).
        let n_cof = Vec3::new(
            if s.x.abs() > 1e-12 {
                self.normal.x / s.x
            } else {
                self.normal.x
            },
            if s.y.abs() > 1e-12 {
                self.normal.y / s.y
            } else {
                self.normal.y
            },
            if s.z.abs() > 1e-12 {
                self.normal.z / s.z
            } else {
                self.normal.z
            },
        );
        let n = if n_cof.len_sq() > 1e-18 {
            n_cof.normalized()
        } else {
            self.normal
        };
        let u_sc = scale_vec(self.up);
        let u_proj = u_sc - n * n.dot(u_sc);
        let u = if u_proj.len_sq() > 1e-18 {
            u_proj.normalized()
        } else {
            let seed = if n.z.abs() > 0.9 { Vec3::Y } else { Vec3::Z };
            (seed - n * n.dot(seed)).normalized()
        };
        Self {
            name: self.name.clone(),
            origin: scale_vec(self.origin),
            normal: n,
            up: u,
            size: [
                self.size[0] * sx_r,
                self.size[1] * sy_u,
                self.size[2] * sz_n,
            ],
            mode: self.mode.clone(),
        }
    }

    /// Serialize this anchor into glTF 2.0 JSON coordinates (scaled to metres, and rotated to Y-up when `yup`).
    #[must_use]
    pub fn to_gltf_json(
        &self,
        yup: bool,
        meters_per_unit: f64,
        part: Option<&str>,
    ) -> serde_json::Value {
        let conv = |v: Vec3| -> [f64; 3] {
            if yup {
                [v.x, v.z, -v.y]
            } else {
                [v.x, v.y, v.z]
            }
        };
        let r = self.right();
        let mut obj = serde_json::json!({
            "name": self.name,
            "origin": conv(self.origin * meters_per_unit),
            "right": conv(r),
            "up": conv(self.up),
            "normal": conv(self.normal),
            "size": [
                self.size[0] * meters_per_unit,
                self.size[1] * meters_per_unit,
                self.size[2] * meters_per_unit,
            ],
        });
        if let Some(p) = part {
            obj["part"] = serde_json::json!(p);
        }
        if let Some(ref m) = self.mode {
            obj["mode"] = serde_json::json!(m);
        }
        obj
    }
}

impl Material {
    /// True when the material uses alpha blending (`color[3] < 1.0`).
    #[inline]
    pub fn is_alpha_blended(&self) -> bool {
        self.color[3] < 1.0 - 1e-4
    }

    /// True when any emissive channel is non-zero with positive strength.
    #[inline]
    pub fn has_emissive(&self) -> bool {
        self.emissive_strength > 1e-4
            && (self.emissive[0] > 1e-6 || self.emissive[1] > 1e-6 || self.emissive[2] > 1e-6)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Face {
    pub verts: SmallVec<[usize; 4]>,
    pub lineage: LineageId,
    pub tags: SmallVec<[String; 2]>,
    pub op_id: u32,
    #[serde(default)]
    pub mat_id: u16,
    #[serde(default)]
    pub uvs: Vec<[f32; 2]>,
    #[serde(default)]
    pub colors: Vec<[f32; 4]>,
    #[serde(default)]
    pub surface: Option<SurfaceRef>,
}

impl Face {
    pub fn new(verts: impl Into<SmallVec<[usize; 4]>>, lineage: LineageId, op_id: u32) -> Self {
        Self {
            verts: verts.into(),
            lineage,
            tags: SmallVec::new(),
            op_id,
            mat_id: 0,
            uvs: Vec::new(),
            colors: Vec::new(),
            surface: None,
        }
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        let t = tag.into();
        if !self.tags.iter().any(|x| x == &t) {
            self.tags.push(t);
        }
        self
    }

    pub fn add_tag(&mut self, tag: impl Into<String>) {
        let t = tag.into();
        if !self.tags.iter().any(|x| x == &t) {
            self.tags.push(t);
        }
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// Canonical undirected edge key (min_v, max_v).
#[inline]
pub fn edge_key(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Adjacency index computed on demand for O(1) topological queries.
#[derive(Debug, Clone)]
pub struct EdgeAdjacency {
    /// Undirected edge -> list of incident face indices.
    pub edge_faces: HashMap<(usize, usize), SmallVec<[usize; 2]>>,
    /// Directed half-edge (u, v) -> count of faces using it in that direction.
    pub directed_counts: HashMap<(usize, usize), usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolyMesh {
    pub verts: Vec<Vec3>,
    pub faces: Vec<Face>,
    #[serde(default)]
    pub materials: Vec<Material>,
    #[serde(default)]
    pub smooth_angle_deg: Option<f64>,
    #[serde(default)]
    pub weighted_normals: bool,
    /// Per-part export pivot; `None` falls back to the scene's export default.
    #[serde(default)]
    pub pivot: Option<Pivot>,
    /// Optional explicit tangent-frame policy and named OBB decal projection frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_meta: Option<Box<MeshRenderMeta>>,
    #[serde(default)]
    pub surfaces: Vec<AnalyticSurface>,
    next_lineage: LineageId,
}

impl Default for PolyMesh {
    fn default() -> Self {
        Self::new()
    }
}

/// Default auto-smooth dihedral threshold in degrees (keeps 45°/60°/90° hard edges crisp
/// while smoothly shading curved primitives, multi-segment bevels, and organic surfaces).
pub const DEFAULT_SMOOTH_ANGLE_DEG: f64 = 35.0;

impl PolyMesh {
    pub fn new() -> Self {
        Self {
            verts: Vec::new(),
            faces: Vec::new(),
            materials: Vec::new(),
            smooth_angle_deg: Some(DEFAULT_SMOOTH_ANGLE_DEG),
            weighted_normals: true,
            pivot: None,
            render_meta: None,
            surfaces: Vec::new(),
            next_lineage: 1,
        }
    }

    /// Explicit tangent-frame generation mode, if configured.
    #[inline]
    #[must_use]
    pub fn tangent_mode(&self) -> Option<TangentMode> {
        self.render_meta.as_ref().and_then(|m| m.tangent_mode)
    }

    /// Set or clear the explicit tangent-frame generation mode.
    pub fn set_tangent_mode(&mut self, mode: Option<TangentMode>) {
        match mode {
            Some(tm) => {
                self.render_meta
                    .get_or_insert_with(|| Box::new(MeshRenderMeta::default()))
                    .tangent_mode = Some(tm);
            }
            None => {
                if let Some(ref mut meta) = self.render_meta {
                    meta.tangent_mode = None;
                    if meta.decal_anchors.is_empty() {
                        self.render_meta = None;
                    }
                }
            }
        }
    }

    /// Attached oriented bounding-box (OBB) decal projection frames.
    #[inline]
    #[must_use]
    pub fn decal_anchors(&self) -> &[DecalAnchor] {
        self.render_meta
            .as_ref()
            .map_or(&[], |m| m.decal_anchors.as_slice())
    }

    /// Infer a revolution `(origin, axis)` from this mesh's active analytic quadric surfaces
    /// (falling back to `(aabb.center(), +Z)` when no revolved surface is tagged).
    #[must_use]
    pub fn infer_radial_axis(&self) -> (Vec3, Vec3) {
        for f in &self.faces {
            if let Some(sr) = f.surface {
                if let Some(&surf) = self.surfaces.get(sr.id as usize) {
                    match surf {
                        AnalyticSurface::Cylinder { origin, axis, .. }
                        | AnalyticSurface::Cone { origin, axis, .. } => {
                            if axis.len_sq() > 1e-12 {
                                return (origin, axis.normalized());
                            }
                        }
                        AnalyticSurface::Torus { center, axis, .. } => {
                            if axis.len_sq() > 1e-12 {
                                return (center, axis.normalized());
                            }
                        }
                        AnalyticSurface::Plane { .. } | AnalyticSurface::Sphere { .. } => {}
                    }
                }
            }
        }
        let c = if self.verts.is_empty() {
            Vec3::ZERO
        } else {
            self.aabb().center()
        };
        (c, Vec3::Z)
    }

    /// Attach or replace a named [`DecalAnchor`] on this mesh.
    pub fn add_decal_anchor(&mut self, anchor: DecalAnchor) {
        let anchors = &mut self
            .render_meta
            .get_or_insert_with(|| Box::new(MeshRenderMeta::default()))
            .decal_anchors;
        if let Some(existing) = anchors.iter_mut().find(|a| a.name == anchor.name) {
            *existing = anchor;
        } else {
            anchors.push(anchor);
        }
    }

    /// Append an exact [`AnalyticSurface`] entry to this mesh's surface table and return its ID.
    #[inline]
    pub fn add_surface(&mut self, surf: AnalyticSurface) -> u32 {
        let id = self.surfaces.len() as u32;
        self.surfaces.push(surf);
        id
    }

    /// Clear all analytic surface metadata (e.g. after nonlinear deformation or remeshing).
    pub fn clear_surfaces(&mut self) {
        self.surfaces.clear();
        for f in &mut self.faces {
            f.surface = None;
        }
    }

    /// Compute per-face-corner shading normals respecting `smooth_angle_deg` and `weighted_normals`.
    /// When `smooth_angle_deg` is `None`, returns flat face normals with guaranteed unit-length
    /// fallback from incident non-degenerate faces on collinear/micro-sliver faces.
    pub fn compute_corner_normals(&self) -> Vec<Vec<Vec3>> {
        let nf = self.faces.len();
        let face_n: Vec<Vec3> = (0..nf).map(|fi| self.face_normal(fi)).collect();
        let any_degen = face_n.iter().any(|n| n.len_sq() <= 1e-18);

        if self.smooth_angle_deg.is_none() && !any_degen {
            return (0..nf)
                .map(|fi| vec![face_n[fi]; self.faces[fi].verts.len()])
                .collect();
        }

        let cos_thresh = self
            .smooth_angle_deg
            .map(|deg| deg.clamp(0.0, 180.0).to_radians().cos());
        let raw_area: Vec<f64> = if self.weighted_normals || any_degen {
            (0..nf).map(|fi| self.face_area(fi).max(1e-12)).collect()
        } else {
            vec![1.0; nf]
        };
        let is_bevel_face: Vec<bool> = if self.weighted_normals {
            self.faces
                .iter()
                .map(|f| f.has_tag("bevel") || f.has_tag("bevel_corner"))
                .collect()
        } else {
            vec![false; nf]
        };

        // Group edge-connected coplanar faces (`dihedral < ~0.08°`) with matching bevel-ness so
        // boolean triangulation into uneven sliver triangles never skews planar CAD shading normals.
        let (face_eff_n, face_eff_area): (Vec<Vec3>, Vec<f64>) =
            if self.weighted_normals && cos_thresh.is_some() && nf > 0 {
                let adj = self.build_adjacency();
                let mut cid = vec![usize::MAX; nf];
                let mut c_area: Vec<f64> = Vec::new();
                let mut c_nrm: Vec<Vec3> = Vec::new();
                let mut queue: Vec<usize> = Vec::new();
                for seed in 0..nf {
                    if cid[seed] != usize::MAX {
                        continue;
                    }
                    let id = c_area.len();
                    cid[seed] = id;
                    let n_seed = face_n[seed];
                    if n_seed.len_sq() <= 1e-18 {
                        c_area.push(raw_area[seed]);
                        c_nrm.push(Vec3::ZERO);
                        continue;
                    }
                    let bev_seed = is_bevel_face[seed];
                    let mut sum_a = 0.0;
                    let mut sum_n = Vec3::ZERO;
                    queue.clear();
                    queue.push(seed);
                    while let Some(cur) = queue.pop() {
                        let a = raw_area[cur];
                        sum_a += a;
                        sum_n += face_n[cur] * a;
                        let verts = &self.faces[cur].verts;
                        let m = verts.len();
                        for i in 0..m {
                            let ek = edge_key(verts[i], verts[(i + 1) % m]);
                            if let Some(inc) = adj.edge_faces.get(&ek) {
                                for &nb in inc {
                                    if cid[nb] == usize::MAX
                                        && is_bevel_face[nb] == bev_seed
                                        && face_n[nb].len_sq() > 1e-18
                                        && n_seed.dot(face_n[nb]) >= 1.0 - 1e-6
                                    {
                                        cid[nb] = id;
                                        queue.push(nb);
                                    }
                                }
                            }
                        }
                    }
                    c_area.push(sum_a.max(1e-12));
                    c_nrm.push(if sum_n.len_sq() > 1e-18 {
                        sum_n.normalized()
                    } else {
                        n_seed
                    });
                }
                let eff_n = (0..nf).map(|fi| c_nrm[cid[fi]]).collect();
                let eff_a = (0..nf).map(|fi| c_area[cid[fi]]).collect();
                (eff_n, eff_a)
            } else {
                (face_n, raw_area.clone())
            };

        let mut v_faces: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.verts.len()];
        for (fi, f) in self.faces.iter().enumerate() {
            for (ci, &vi) in f.verts.iter().enumerate() {
                if vi < v_faces.len() {
                    v_faces[vi].push((fi, ci));
                }
            }
        }

        let incident_fallback = |vi: usize| -> Vec3 {
            let mut acc = Vec3::ZERO;
            if vi < v_faces.len() {
                for &(nfi, _) in &v_faces[vi] {
                    let fn1 = face_eff_n[nfi];
                    if fn1.len_sq() > 1e-18 {
                        acc += fn1 * raw_area[nfi];
                    }
                }
            }
            acc
        };

        let mut out = Vec::with_capacity(nf);
        for (fi, f) in self.faces.iter().enumerate() {
            let fn0 = face_eff_n[fi];
            let fn0_valid = fn0.len_sq() > 1e-18;
            let mut cn = Vec::with_capacity(f.verts.len());
            for &vi in &f.verts {
                let mut acc = Vec3::ZERO;
                if let Some(ct) = cos_thresh {
                    if fn0_valid && vi < v_faces.len() {
                        let (mut max_primary_area, mut max_any_area) = (0.0f64, 0.0f64);
                        if self.weighted_normals {
                            for &(nfi, _) in &v_faces[vi] {
                                let fn1 = face_eff_n[nfi];
                                if fn1.len_sq() > 1e-18 && fn0.dot(fn1) >= ct - 1e-6 {
                                    let a = face_eff_area[nfi];
                                    max_any_area = max_any_area.max(a);
                                    if !is_bevel_face[nfi] {
                                        max_primary_area = max_primary_area.max(a);
                                    }
                                }
                            }
                        }
                        for &(nfi, nci) in &v_faces[vi] {
                            let fn1 = face_eff_n[nfi];
                            if fn1.len_sq() > 1e-18 && fn0.dot(fn1) >= ct - 1e-6 {
                                if self.weighted_normals {
                                    // G1 fillet-rail & dominant CAD plane normal locking:
                                    // Primary (non-bevel) CAD planes never absorb chord error from
                                    // `bevel` strips or micro-chamfers >= 16x smaller in coplanar area,
                                    // while adjacent fillet rail corners snap cleanly to the primary plane.
                                    if max_primary_area > 0.0 {
                                        if is_bevel_face[nfi]
                                            || face_eff_area[nfi] * 16.0 < max_primary_area
                                        {
                                            continue;
                                        }
                                    } else if face_eff_area[nfi] * 16.0 < max_any_area {
                                        continue;
                                    }
                                }
                                let mut w = if self.weighted_normals {
                                    face_eff_area[nfi]
                                } else {
                                    1.0
                                };
                                // Multiply by corner opening angle at vertex vi for exact angle+area weighting
                                let nf_verts = &self.faces[nfi].verts;
                                let k = nf_verts.len();
                                if k >= 3 {
                                    let p = self.verts[nf_verts[nci]];
                                    let prev = self.verts[nf_verts[(nci + k - 1) % k]];
                                    let next = self.verts[nf_verts[(nci + 1) % k]];
                                    let e1 = (prev - p).normalized();
                                    let e2 = (next - p).normalized();
                                    let ang = e1.dot(e2).clamp(-1.0, 1.0).acos().max(1e-4);
                                    w *= ang;
                                }
                                acc += fn1 * w;
                            }
                        }
                    }
                } else if fn0_valid {
                    acc = fn0;
                }

                let n = if acc.len_sq() > 1e-18 {
                    acc.normalized()
                } else if fn0_valid {
                    fn0.normalized()
                } else {
                    // Degenerate/collinear sliver face: inherit unit normal from incident valid faces
                    let fb = incident_fallback(vi);
                    if fb.len_sq() > 1e-18 {
                        fb.normalized()
                    } else {
                        let mut face_fb = Vec3::ZERO;
                        for &ovi in &f.verts {
                            face_fb += incident_fallback(ovi);
                        }
                        if face_fb.len_sq() > 1e-18 {
                            face_fb.normalized()
                        } else {
                            Vec3::Z
                        }
                    }
                };
                cn.push(n);
            }
            out.push(cn);
        }
        out
    }

    /// Triangulate face `fi` returning local corner index triples `[ci0, ci1, ci2]` into `faces[fi].verts`.
    pub fn triangulate_face_corners(&self, fi: usize) -> Vec<[usize; 3]> {
        let f = &self.faces[fi];
        let n = f.verts.len();
        if n < 3 {
            return Vec::new();
        }
        if n == 3 {
            return vec![[0, 1, 2]];
        }
        let mut idx_map: HashMap<usize, usize> = HashMap::with_capacity(n);
        for (ci, &vi) in f.verts.iter().enumerate() {
            idx_map.entry(vi).or_insert(ci);
        }
        self.triangulate_face(fi)
            .into_iter()
            .filter_map(|[a, b, c]| Some([*idx_map.get(&a)?, *idx_map.get(&b)?, *idx_map.get(&c)?]))
            .collect()
    }

    /// Register a PBR material on this mesh (deduplicating by name/params) and return its material slot index.
    pub fn add_material(&mut self, mat: Material) -> u16 {
        if let Some(pos) = self.materials.iter().position(|m| m == &mat) {
            return pos as u16;
        }
        let idx = self.materials.len() as u16;
        self.materials.push(mat);
        idx
    }

    /// Assign a PBR material to faces matching `selector`.
    pub fn assign_material_selector(
        &mut self,
        mat: Material,
        selector: &crate::selector::FaceSelector,
    ) {
        let is_all = matches!(selector, crate::selector::FaceSelector::All);
        if !is_all && self.materials.is_empty() {
            self.materials.push(Material::default());
        }
        let selected = selector.select(self);
        let id = self.add_material(mat);
        for fi in selected {
            self.faces[fi].mat_id = id;
        }
    }

    /// Assign a PBR material to all faces, or only faces matching `tag_filter`
    /// (parsed as a [`crate::selector::FaceSelector`] so semantic selectors like `"sides"`,
    /// `"all"`, `"top"`, `"z>0"`, as well as arbitrary face tags, all work uniformly).
    pub fn assign_material(&mut self, mat: Material, tag_filter: Option<&str>) {
        if let Some(filter) = tag_filter {
            if let Ok(sel) = crate::selector::FaceSelector::parse_simple(filter) {
                self.assign_material_selector(mat, &sel);
                return;
            }
        }
        // Ensure slot 0 exists if we're assigning a subset of faces so untagged faces keep default
        if tag_filter.is_some() && self.materials.is_empty() {
            self.materials.push(Material::default());
        }
        let id = self.add_material(mat);
        for f in &mut self.faces {
            if tag_filter.is_none_or(|t| f.has_tag(t)) {
                f.mat_id = id;
            }
        }
    }

    pub fn alloc_lineage(&mut self) -> LineageId {
        let id = self.next_lineage;
        self.next_lineage += 1;
        id
    }

    pub fn add_vert(&mut self, p: Vec3) -> usize {
        let idx = self.verts.len();
        self.verts.push(p);
        idx
    }

    pub fn add_face(
        &mut self,
        verts: impl Into<SmallVec<[usize; 4]>>,
        op_id: u32,
        tag: Option<&str>,
    ) -> usize {
        let lid = self.alloc_lineage();
        let mut f = Face::new(verts, lid, op_id);
        if let Some(t) = tag {
            f.add_tag(t);
        }
        let idx = self.faces.len();
        self.faces.push(f);
        idx
    }

    pub fn add_face_with_tags(
        &mut self,
        verts: impl Into<SmallVec<[usize; 4]>>,
        op_id: u32,
        lineage: Option<LineageId>,
        tags: &[String],
    ) -> usize {
        let lid = lineage.unwrap_or_else(|| self.alloc_lineage());
        let mut f = Face::new(verts, lid, op_id);
        for t in tags {
            f.add_tag(t.clone());
        }
        let idx = self.faces.len();
        self.faces.push(f);
        idx
    }

    pub fn tag_all_faces(&mut self, tag: &str) {
        for f in &mut self.faces {
            f.add_tag(tag);
        }
    }

    pub fn aabb(&self) -> Aabb {
        let mut bb = Aabb::empty();
        for &v in &self.verts {
            bb.include(v);
        }
        bb
    }

    /// Origin-shifted Newell's method for translation-invariant, robust polygon normal.
    pub fn face_normal(&self, fi: usize) -> Vec3 {
        let fv = &self.faces[fi].verts;
        let n = fv.len();
        if n < 3 {
            return Vec3::ZERO;
        }
        let origin = self.verts[fv[0]];
        if n == 3 {
            let e1 = self.verts[fv[1]] - origin;
            let e2 = self.verts[fv[2]] - origin;
            return e1.cross(e2).normalized();
        }
        let mut norm = Vec3::ZERO;
        for i in 0..n {
            let a = self.verts[fv[i]] - origin;
            let b = self.verts[fv[(i + 1) % n]] - origin;
            norm.x += (a.y - b.y) * (a.z + b.z);
            norm.y += (a.z - b.z) * (a.x + b.x);
            norm.z += (a.x - b.x) * (a.y + b.y);
        }
        norm.normalized()
    }

    pub fn face_area(&self, fi: usize) -> f64 {
        let fv = &self.faces[fi].verts;
        if fv.len() < 3 {
            return 0.0;
        }
        let mut area_vec = Vec3::ZERO;
        let v0 = self.verts[fv[0]];
        for i in 1..(fv.len() - 1) {
            let e1 = self.verts[fv[i]] - v0;
            let e2 = self.verts[fv[i + 1]] - v0;
            area_vec += e1.cross(e2);
        }
        0.5 * area_vec.len()
    }

    pub fn face_centroid(&self, fi: usize) -> Vec3 {
        let fv = &self.faces[fi].verts;
        if fv.is_empty() {
            return Vec3::ZERO;
        }
        let mut sum = Vec3::ZERO;
        for &vi in fv {
            sum += self.verts[vi];
        }
        sum / (fv.len() as f64)
    }

    pub fn build_adjacency(&self) -> EdgeAdjacency {
        let mut edge_faces: HashMap<(usize, usize), SmallVec<[usize; 2]>> = HashMap::new();
        let mut directed_counts: HashMap<(usize, usize), usize> = HashMap::new();
        for (fi, f) in self.faces.iter().enumerate() {
            let n = f.verts.len();
            for i in 0..n {
                let u = f.verts[i];
                let v = f.verts[(i + 1) % n];
                if u == v {
                    continue;
                }
                edge_faces.entry(edge_key(u, v)).or_default().push(fi);
                *directed_counts.entry((u, v)).or_insert(0) += 1;
            }
        }
        EdgeAdjacency {
            edge_faces,
            directed_counts,
        }
    }

    /// Dihedral angle (in radians, 0 = coplanar, pi/2 = 90deg corner) between two incident faces.
    pub fn dihedral_angle(&self, f0: usize, f1: usize) -> f64 {
        let n0 = self.face_normal(f0);
        let n1 = self.face_normal(f1);
        let d = n0.dot(n1).clamp(-1.0, 1.0);
        d.acos()
    }

    /// Triangulate a single face using fan (for convex) or ear-clipping (for concave n-gons).
    pub fn triangulate_face(&self, fi: usize) -> SmallVec<[[usize; 3]; 2]> {
        let fv = &self.faces[fi].verts;
        let n = fv.len();
        let mut out = SmallVec::new();
        if n < 3 {
            return out;
        }
        if n == 3 {
            out.push([fv[0], fv[1], fv[2]]);
            return out;
        }
        if n == 4 {
            // For concave quads, only one diagonal stays inside the face; check signed triangle
            // orientations against the Newell face normal before choosing the shorter diagonal.
            let v0 = self.verts[fv[0]];
            let v1 = self.verts[fv[1]];
            let v2 = self.verts[fv[2]];
            let v3 = self.verts[fv[3]];
            let normal = self.face_normal(fi);
            let split02_ok = (v1 - v0).cross(v2 - v0).dot(normal) >= 0.0
                && (v2 - v0).cross(v3 - v0).dot(normal) >= 0.0;
            let split13_ok = (v2 - v1).cross(v3 - v1).dot(normal) >= 0.0
                && (v3 - v1).cross(v0 - v1).dot(normal) >= 0.0;
            let use_02 = match (split02_ok, split13_ok) {
                (true, false) => true,
                (false, true) => false,
                _ => (v0 - v2).len_sq() <= (v1 - v3).len_sq(),
            };
            if use_02 {
                out.push([fv[0], fv[1], fv[2]]);
                out.push([fv[0], fv[2], fv[3]]);
            } else {
                out.push([fv[1], fv[2], fv[3]]);
                out.push([fv[1], fv[3], fv[0]]);
            }
            return out;
        }

        // General ear-clipping projected onto face normal plane
        let normal = self.face_normal(fi);
        if normal.len_sq() < 1e-18 {
            return out;
        }
        let u_axis = if normal.x.abs() < 0.9 {
            normal.cross(Vec3::X).normalized()
        } else {
            normal.cross(Vec3::Y).normalized()
        };
        let v_axis = normal.cross(u_axis).normalized();
        let origin = self.verts[fv[0]];

        let proj = |vi: usize| -> (f64, f64) {
            let d = self.verts[vi] - origin;
            (d.dot(u_axis), d.dot(v_axis))
        };

        let mut poly: Vec<usize> = fv.iter().copied().collect();
        let mut guard = poly.len() * poly.len() + 10;
        while poly.len() > 3 && guard > 0 {
            guard -= 1;
            let m = poly.len();
            let mut clipped = false;
            for i in 0..m {
                let prev = poly[(i + m - 1) % m];
                let curr = poly[i];
                let next = poly[(i + 1) % m];
                let a = proj(prev);
                let b = proj(curr);
                let c = proj(next);
                let cross = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                if cross <= 1e-12 {
                    continue;
                }
                let mut any_inside = false;
                for &vj in &poly[..m] {
                    if vj == prev || vj == curr || vj == next {
                        continue;
                    }
                    if point_in_tri_2d(proj(vj), a, b, c) {
                        any_inside = true;
                        break;
                    }
                }
                if !any_inside {
                    out.push([prev, curr, next]);
                    poly.remove(i);
                    clipped = true;
                    break;
                }
            }
            if !clipped {
                // Fallback fan if polygon is slightly non-planar
                for i in 1..(poly.len() - 1) {
                    out.push([poly[0], poly[i], poly[i + 1]]);
                }
                poly.clear();
                break;
            }
        }
        if poly.len() == 3 {
            out.push([poly[0], poly[1], poly[2]]);
        }
        out
    }

    pub fn triangulated(&self) -> PolyMesh {
        let mut out = PolyMesh::new();
        out.verts = self.verts.clone();
        out.materials = self.materials.clone();
        out.smooth_angle_deg = self.smooth_angle_deg;
        out.weighted_normals = self.weighted_normals;
        out.pivot = self.pivot;
        out.render_meta = self.render_meta.clone();
        out.surfaces = self.surfaces.clone();
        out.next_lineage = self.next_lineage;
        for (fi, f) in self.faces.iter().enumerate() {
            let has_uvs = f.uvs.len() == f.verts.len();
            let has_colors = f.colors.len() == f.verts.len();
            if has_uvs || has_colors {
                for [ca, cb, cc] in self.triangulate_face_corners(fi) {
                    let tri = [f.verts[ca], f.verts[cb], f.verts[cc]];
                    let mut nf = Face::new(SmallVec::from_slice(&tri), f.lineage, f.op_id);
                    nf.tags = f.tags.clone();
                    nf.mat_id = f.mat_id;
                    if has_uvs {
                        nf.uvs = vec![f.uvs[ca], f.uvs[cb], f.uvs[cc]];
                    }
                    if has_colors {
                        nf.colors = vec![f.colors[ca], f.colors[cb], f.colors[cc]];
                    }
                    nf.surface = f.surface;
                    out.faces.push(nf);
                }
            } else {
                for tri in self.triangulate_face(fi) {
                    let mut nf = Face::new(SmallVec::from_slice(&tri), f.lineage, f.op_id);
                    nf.tags = f.tags.clone();
                    nf.mat_id = f.mat_id;
                    nf.surface = f.surface;
                    out.faces.push(nf);
                }
            }
        }
        out
    }

    pub fn translate(&mut self, delta: Vec3) {
        for v in &mut self.verts {
            *v += delta;
        }
        for s in &mut self.surfaces {
            *s = s.translated(delta);
        }
        if let Some(ref mut meta) = self.render_meta {
            if let Some(TangentMode::Radial { origin, axis }) = meta.tangent_mode {
                meta.tangent_mode = Some(TangentMode::Radial {
                    origin: origin + delta,
                    axis,
                });
            }
            for a in &mut meta.decal_anchors {
                *a = a.translated(delta);
            }
        }
    }

    pub fn scale(&mut self, s: Vec3) {
        for v in &mut self.verts {
            v.x *= s.x;
            v.y *= s.y;
            v.z *= s.z;
        }
        if !self.surfaces.is_empty() {
            let mut valid = Vec::with_capacity(self.surfaces.len());
            for surf in &mut self.surfaces {
                if let Some(next) = surf.scaled(s) {
                    *surf = next;
                    valid.push(true);
                } else {
                    valid.push(false);
                }
            }
            if valid.iter().any(|&ok| !ok) {
                for f in &mut self.faces {
                    if let Some(sr) = f.surface {
                        if !valid.get(sr.id as usize).copied().unwrap_or(false) {
                            f.surface = None;
                        }
                    }
                }
            }
        }
        // Flip vertex winding if odd number of negative scale axes. Note: `AnalyticSurface::scaled`
        // preserves outward canonical normals across reflections, so `SurfaceRef::same_sense` stays
        // unchanged when reversing vertex order here.
        if s.x * s.y * s.z < 0.0 {
            for f in &mut self.faces {
                f.verts.reverse();
                if f.uvs.len() == f.verts.len() {
                    f.uvs.reverse();
                }
                if f.colors.len() == f.verts.len() {
                    f.colors.reverse();
                }
            }
        }
        if let Some(ref mut meta) = self.render_meta {
            if let Some(TangentMode::Radial { origin, axis }) = meta.tangent_mode {
                let scaled_orig = Vec3::new(origin.x * s.x, origin.y * s.y, origin.z * s.z);
                let scaled_axis = Vec3::new(axis.x * s.x, axis.y * s.y, axis.z * s.z);
                if scaled_axis.len_sq() > 1e-18 {
                    meta.tangent_mode = Some(TangentMode::Radial {
                        origin: scaled_orig,
                        axis: scaled_axis.normalized(),
                    });
                }
            }
            for a in &mut meta.decal_anchors {
                *a = a.scaled(s);
            }
        }
    }

    pub fn rotate_deg(&mut self, rx: f64, ry: f64, rz: f64) {
        let m = Vec3::euler_xyz_deg_matrix(rx, ry, rz);
        for v in &mut self.verts {
            *v = v.mul_mat3(&m);
        }
        for s in &mut self.surfaces {
            *s = s.rotated_mat3(&m);
        }
        if let Some(ref mut meta) = self.render_meta {
            if let Some(TangentMode::Radial { origin, axis }) = meta.tangent_mode {
                let rot_ax = axis.mul_mat3(&m);
                meta.tangent_mode = Some(TangentMode::Radial {
                    origin: origin.mul_mat3(&m),
                    axis: if rot_ax.len_sq() > 1e-18 {
                        rot_ax.normalized()
                    } else {
                        axis
                    },
                });
            }
            for a in &mut meta.decal_anchors {
                *a = a.rotated_mat3(&m);
            }
        }
    }

    pub fn flip_winding(&mut self) {
        for f in &mut self.faces {
            f.verts.reverse();
            if f.uvs.len() == f.verts.len() {
                f.uvs.reverse();
            }
            if f.colors.len() == f.verts.len() {
                f.colors.reverse();
            }
            if let Some(sr) = f.surface {
                f.surface = Some(sr.flipped());
            }
        }
    }

    pub fn signed_volume(&self) -> f64 {
        let origin = self.verts.first().copied().unwrap_or(Vec3::ZERO);
        let mut vol6 = 0.0;
        for fi in 0..self.faces.len() {
            for [a, b, c] in self.triangulate_face(fi) {
                let va = self.verts[a] - origin;
                let vb = self.verts[b] - origin;
                let vc = self.verts[c] - origin;
                vol6 += va.dot(vb.cross(vc));
            }
        }
        vol6 / 6.0
    }

    pub fn ensure_outward_winding(&mut self) -> bool {
        if self.signed_volume() < 0.0 {
            self.flip_winding();
            true
        } else {
            false
        }
    }

    /// Weld duplicate vertices within `tol` using a deterministic O(N log N) X-sorted spatial sweep
    /// (zero HashMaps, zero per-cell heap allocations), drop degenerate faces, and compact vertices.
    pub fn weld_and_clean(&mut self, tol: f64) {
        let nv = self.verts.len();
        if nv == 0 {
            return;
        }
        let tol_sq = tol * tol;
        // Inline `x` into sort key so 99% of sort comparisons avoid indirect `verts[idx]` cache misses.
        let mut order: Vec<(f64, u32)> = self
            .verts
            .iter()
            .enumerate()
            .map(|(i, v)| (v.x, i as u32))
            .collect();
        let verts = &self.verts;
        order.sort_unstable_by(|&(ax, ai), &(bx, bi)| {
            ax.total_cmp(&bx).then_with(|| {
                let va = verts[ai as usize];
                let vb = verts[bi as usize];
                va.y.total_cmp(&vb.y)
                    .then_with(|| va.z.total_cmp(&vb.z))
                    .then_with(|| ai.cmp(&bi))
            })
        });

        let mut remap: Vec<usize> = vec![0; nv];
        let mut new_verts: Vec<Vec3> = Vec::with_capacity(nv);
        // `new_verts` is emitted in non-decreasing X order, so scanning backwards stops as soon as `p.x - q.x > tol`.
        for &(_, orig_u32) in &order {
            let orig_i = orig_u32 as usize;
            let p = verts[orig_i];
            let mut found = None;
            let mut k = new_verts.len();
            while k > 0 {
                k -= 1;
                let q = new_verts[k];
                if p.x - q.x > tol {
                    break;
                }
                if (p - q).len_sq() <= tol_sq {
                    found = Some(k);
                    break;
                }
            }
            if let Some(ni) = found {
                remap[orig_i] = ni;
            } else {
                let ni = new_verts.len();
                new_verts.push(p);
                remap[orig_i] = ni;
            }
        }

        self.verts = new_verts;
        let mut clean_faces: Vec<Face> = Vec::with_capacity(self.faces.len());
        for mut f in self.faces.drain(..) {
            let has_uvs = f.uvs.len() == f.verts.len();
            let has_colors = f.colors.len() == f.verts.len();
            let mut dedup: SmallVec<[usize; 4]> = SmallVec::new();
            let mut dedup_uvs: Vec<[f32; 2]> = Vec::with_capacity(f.uvs.len());
            let mut dedup_colors: Vec<[f32; 4]> = Vec::with_capacity(f.colors.len());
            for (idx, &vi) in f.verts.iter().enumerate() {
                let nvi = remap[vi];
                if dedup.last().copied() != Some(nvi) {
                    dedup.push(nvi);
                    if has_uvs {
                        dedup_uvs.push(f.uvs[idx]);
                    }
                    if has_colors {
                        dedup_colors.push(f.colors[idx]);
                    }
                }
            }
            if dedup.len() > 1 && dedup.first() == dedup.last() {
                dedup.pop();
                if has_uvs {
                    dedup_uvs.pop();
                }
                if has_colors {
                    dedup_colors.pop();
                }
            }
            if dedup.len() < 3 {
                continue;
            }
            f.verts = dedup;
            if has_uvs {
                f.uvs = dedup_uvs;
            }
            if has_colors {
                f.colors = dedup_colors;
            }
            let v0 = self.verts[f.verts[0]];
            let mut area2 = Vec3::ZERO;
            for k in 1..(f.verts.len() - 1) {
                area2 += (self.verts[f.verts[k]] - v0).cross(self.verts[f.verts[k + 1]] - v0);
            }
            if area2.len_sq() > 1e-24 {
                clean_faces.push(f);
            }
        }
        self.faces = clean_faces;
        self.compact_unused_verts();
    }

    pub fn compact_unused_verts(&mut self) {
        let mut used = vec![false; self.verts.len()];
        for f in &self.faces {
            for &vi in &f.verts {
                if vi < used.len() {
                    used[vi] = true;
                }
            }
        }
        let mut remap = vec![usize::MAX; self.verts.len()];
        let mut new_verts = Vec::with_capacity(self.verts.len());
        for (i, &u) in used.iter().enumerate() {
            if u {
                remap[i] = new_verts.len();
                new_verts.push(self.verts[i]);
            }
        }
        self.verts = new_verts;
        for f in &mut self.faces {
            for vi in &mut f.verts {
                *vi = remap[*vi];
            }
        }
    }

    /// Merge another mesh's geometry, materials, and analytic surfaces into self (disjoint append, no boolean).
    pub fn append_mesh(&mut self, other: &PolyMesh) {
        let offset = self.verts.len();
        self.verts.extend_from_slice(&other.verts);
        let surf_offset = self.surfaces.len() as u32;
        self.surfaces.extend_from_slice(&other.surfaces);
        let default_other_mat = if other.materials.is_empty()
            && !self.materials.is_empty()
            && !other.faces.is_empty()
        {
            Some(self.add_material(Material::default()))
        } else {
            None
        };
        let mat_remap: Vec<u16> = if other.materials.is_empty() {
            Vec::new()
        } else {
            if self.materials.is_empty() && !self.faces.is_empty() {
                self.materials.push(Material::default());
            }
            other
                .materials
                .iter()
                .map(|m| self.add_material(m.clone()))
                .collect()
        };
        for f in &other.faces {
            let mut nf = f.clone();
            for vi in &mut nf.verts {
                *vi += offset;
            }
            if !mat_remap.is_empty() {
                nf.mat_id = mat_remap.get(nf.mat_id as usize).copied().unwrap_or(0);
            } else if let Some(def_id) = default_other_mat {
                nf.mat_id = def_id;
            }
            if let Some(sr) = nf.surface {
                nf.surface = Some(SurfaceRef::new(sr.id + surf_offset, sr.same_sense));
            }
            nf.lineage = self.alloc_lineage();
            self.faces.push(nf);
        }
        if self.tangent_mode().is_none() {
            if let Some(tm) = other.tangent_mode() {
                self.set_tangent_mode(Some(tm));
            }
        }
        for anchor in other.decal_anchors() {
            self.add_decal_anchor(anchor.clone());
        }
    }

    pub fn tag_histogram(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        for f in &self.faces {
            for t in &f.tags {
                *map.entry(t.clone()).or_insert(0) += 1;
            }
        }
        map
    }
}

fn point_in_tri_2d(p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let s1 = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let s2 = (c.0 - b.0) * (p.1 - b.1) - (c.1 - b.1) * (p.0 - b.0);
    let s3 = (a.0 - c.0) * (p.1 - c.1) - (a.1 - c.1) * (p.0 - c.0);
    s1 >= -1e-12 && s2 >= -1e-12 && s3 >= -1e-12
}
