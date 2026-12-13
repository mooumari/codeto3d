//! How close a finished mesh looks to the true shape: the benchmark's
//! scoreboard (`inspect` with `CODETO3D_QUALITY` set).
//!
//! Every triangle of the export mesh (sharp edges split, as a renderer gets it)
//! is sampled at a few points. At each point three things are compared with the
//! field the mesh was made from:
//! - **off**: how far the point is from the true surface, in tolerances (the
//!   simplifier promises at most 1 on what it makes);
//! - **light**: the angle between the normal a renderer draws there (the blend
//!   of the corner normals) and the true surface's normal. Big angles show as
//!   stripes and blotches;
//! - **color**: how far the blended corner colors are from the true color
//!   (largest of red, green, blue; 0 to 1). Not for textured objects, whose
//!   colors are in pictures.
//! - **material**: whether the triangle's material is the one the true shape
//!   has there (with textures, only what the pictures cannot hold: glass, glow).
//!
//! Points are weighted by the surface area they stand for (in the world), so a
//! big object counts more than a small one.

use crate::BuiltObject;
use glam::{Mat4, Vec3};
use serde_json::{json, Value};

/// Light angle buckets: a quarter degree each, up to 90Â°.
const BINS: usize = 360;
const BIN_DEGREES: f32 = 0.25;
/// A blended color this far off (on a 0 to 1 scale) shows as the wrong color.
const WRONG_COLOR: f32 = 0.1;
/// Light this far off shows as a visible shading fault.
const BAD_LIGHT_DEGREES: f32 = 10.0;

/// Sample points inside a triangle (weights of its corners), each standing for
/// a quarter of its area.
const INSIDE: [[f32; 3]; 4] = [
    [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
    [2.0 / 3.0, 1.0 / 6.0, 1.0 / 6.0],
    [1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0],
    [1.0 / 6.0, 1.0 / 6.0, 2.0 / 3.0],
];
/// Edge middles: checked for distance only (where a long edge sags most).
const EDGES: [[f32; 3]; 3] = [[0.5, 0.5, 0.0], [0.0, 0.5, 0.5], [0.5, 0.0, 0.5]];

#[derive(Clone)]
pub struct Quality {
    area: f64,
    off_max: f32,
    off_sum: f64,
    /// Area further off than the tolerance.
    off_bad: f64,
    /// Area whose light was measured (points right on a crease have no one normal).
    light_area: f64,
    light_sum: f64,
    light_bins: Vec<f64>,
    color_area: f64,
    color_sum: f64,
    color_wrong: f64,
    /// Area whose triangle has another material than the true shape there.
    material_wrong: f64,
}

impl Default for Quality {
    fn default() -> Self {
        Quality {
            area: 0.0,
            off_max: 0.0,
            off_sum: 0.0,
            off_bad: 0.0,
            light_area: 0.0,
            light_sum: 0.0,
            light_bins: vec![0.0; BINS],
            color_area: 0.0,
            color_sum: 0.0,
            color_wrong: 0.0,
            material_wrong: 0.0,
        }
    }
}

impl Quality {
    pub fn add(&mut self, o: &Quality) {
        self.area += o.area;
        self.off_max = self.off_max.max(o.off_max);
        self.off_sum += o.off_sum;
        self.off_bad += o.off_bad;
        self.light_area += o.light_area;
        self.light_sum += o.light_sum;
        for (a, b) in self.light_bins.iter_mut().zip(&o.light_bins) {
            *a += b;
        }
        self.color_area += o.color_area;
        self.color_sum += o.color_sum;
        self.color_wrong += o.color_wrong;
        self.material_wrong += o.material_wrong;
    }

    /// The light angle that all but `share` of the surface stays under.
    fn light_worst(&self, share: f64) -> f32 {
        let mut left = self.light_area * share;
        for (i, w) in self.light_bins.iter().enumerate().rev() {
            left -= w;
            if left < 0.0 {
                return (i + 1) as f32 * BIN_DEGREES;
            }
        }
        0.0
    }

    pub fn json(&self) -> Value {
        let r = |v: f64, d: i32| {
            let k = 10f64.powi(d);
            (v * k).round() / k
        };
        let per = |sum: f64, area: f64| if area > 0.0 { sum / area } else { 0.0 };
        let bad: f64 = self.light_bins[(BAD_LIGHT_DEGREES / BIN_DEGREES) as usize..].iter().sum();
        let mut v = json!({
            "offMax": r(self.off_max as f64, 2),
            "offMean": r(per(self.off_sum, self.area), 3),
            "offBad": r(100.0 * per(self.off_bad, self.area), 2),
            "lightMean": r(per(self.light_sum, self.light_area), 2),
            "light99": self.light_worst(0.01),
            "lightBad": r(100.0 * per(bad, self.light_area), 2),
            "materialWrong": r(100.0 * per(self.material_wrong, self.area), 2),
        });
        if self.color_area > 0.0 {
            v["colorMean"] = json!(r(per(self.color_sum, self.color_area), 4));
            v["colorWrong"] = json!(r(100.0 * per(self.color_wrong, self.color_area), 2));
        }
        v
    }
}

/// Whether `inspect` should measure (it costs about as much as meshing once more).
pub fn wanted() -> bool {
    std::env::var_os("CODETO3D_QUALITY").is_some()
}

/// The quality of every object in the tree, together.
pub fn scene(objects: &[BuiltObject], parent: Mat4, mats: &crate::Materials) -> Quality {
    let mut q = Quality::default();
    for o in objects {
        let world = parent * crate::transform_matrix(&o.transform);
        q.add(&object(o, world, Some(mats)));
        q.add(&scene(&o.children, world, mats));
    }
    q
}

/// One object's own mesh (not its children). A cloth is left out: it is made
/// from its fall, not from its field.
/// `mats` tells which materials the pictures merge (with textures); without
/// them, materials are compared by number.
pub fn object(obj: &BuiltObject, world: Mat4, mats: Option<&crate::Materials>) -> Quality {
    if obj.mesh.indices.is_empty() || obj.cloth {
        return Quality::default();
    }
    let (m, _) = obj.shaded();
    let field = &*obj.field;
    let e = field.cell_size() * 0.05;
    let tol = obj.tolerance.max(field.cell_size() * 0.01);
    // Local area to world area.
    let scale2 = (world.determinant().abs().cbrt() as f64).powi(2);
    let colored = !obj.textured;
    let same = |a: u32, b: u32| match mats {
        Some(mats) if obj.textured => crate::painted_kind(&mats.list[a as usize]) == crate::painted_kind(&mats.list[b as usize]),
        _ => a == b,
    };
    let fmat = m.triangle_materials();
    let tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let chunks: Vec<&[[u32; 3]]> = tris.chunks(2048).collect();
    let parts = crate::par::par_map_init(&chunks, || field.probe(), |probe, chunk| {
        let mut q = Quality::default();
        let mut pts = Vec::with_capacity(chunk.len() * 7 * 7);
        for t in chunk.iter() {
            let p = t.map(|i| Vec3::from(m.positions[i as usize]));
            for w in INSIDE {
                let x = p[0] * w[0] + p[1] * w[1] + p[2] * w[2];
                pts.push(x);
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    pts.push(x + axis * e);
                    pts.push(x - axis * e);
                }
            }
            for w in EDGES {
                let x = p[0] * w[0] + p[1] * w[1] + p[2] * w[2];
                pts.push(x);
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    pts.push(x + axis * e);
                    pts.push(x - axis * e);
                }
            }
        }
        let mut d = vec![0.0f32; pts.len()];
        probe.eval_many(&pts, &mut d);
        let mut k = 0;
        for t in chunk.iter() {
            let fi = (t.as_ptr() as usize - tris.as_ptr() as usize) / std::mem::size_of::<[u32; 3]>();
            let p = t.map(|i| Vec3::from(m.positions[i as usize]));
            let n = t.map(|i| Vec3::from(m.normals[i as usize]));
            let c = t.map(|i| Vec3::from(m.colors[i as usize]));
            let area = 0.5 * (p[1] - p[0]).cross(p[2] - p[0]).length() as f64 * scale2;
            let a = area / INSIDE.len() as f64;
            for w in INSIDE {
                let g = &d[k..k + 7];
                let x = pts[k];
                k += 7;
                let off = off_by(g, e, tol);
                q.area += a;
                q.off_sum += off as f64 * a;
                q.off_max = q.off_max.max(off);
                if off > 1.0 {
                    q.off_bad += a;
                }
                // The true normal, unless the point sits on a crease: there the
                // differences forward and backward disagree.
                let fwd = Vec3::new(g[1] - g[0], g[3] - g[0], g[5] - g[0]).normalize_or_zero();
                let back = Vec3::new(g[0] - g[2], g[0] - g[4], g[0] - g[6]).normalize_or_zero();
                let truth = Vec3::new(g[1] - g[2], g[3] - g[4], g[5] - g[6]).normalize_or_zero();
                let drawn = (n[0] * w[0] + n[1] * w[1] + n[2] * w[2]).normalize_or_zero();
                if truth != Vec3::ZERO && drawn != Vec3::ZERO && fwd.dot(back) > 10f32.to_radians().cos() {
                    let angle = drawn.dot(truth).clamp(-1.0, 1.0).acos().to_degrees();
                    q.light_area += a;
                    q.light_sum += angle as f64 * a;
                    q.light_bins[((angle / BIN_DEGREES) as usize).min(BINS - 1)] += a;
                }
                let truth_here = probe.sample(x);
                if !same(truth_here.m, fmat[fi]) {
                    q.material_wrong += a;
                }
                if colored {
                    let want = truth_here.c;
                    let got = c[0] * w[0] + c[1] * w[1] + c[2] * w[2];
                    let diff = (want - got).abs().max_element();
                    q.color_area += a;
                    q.color_sum += diff as f64 * a;
                    if diff > WRONG_COLOR {
                        q.color_wrong += a;
                    }
                }
            }
            for _ in EDGES {
                q.off_max = q.off_max.max(off_by(&d[k..k + 7], e, tol));
                k += 7;
            }
        }
        q
    });
    let mut q = Quality::default();
    for p in &parts {
        q.add(p);
    }
    q
}

/// How far a point is from the true surface, in tolerances, from the field there
/// and on both sides along each axis (`g`, 7 values, a step `e` apart). Many
/// shapes (tapered, bent, blended) do not give true distances; the field's
/// slope there corrects for that. Not on a crease, where the slopes forward
/// and backward point different ways and partly cancel.
fn off_by(g: &[f32], e: f32, tol: f32) -> f32 {
    let fwd = Vec3::new(g[1] - g[0], g[3] - g[0], g[5] - g[0]) / e;
    let back = Vec3::new(g[0] - g[2], g[0] - g[4], g[0] - g[6]) / e;
    let smooth = fwd.normalize_or_zero().dot(back.normalize_or_zero()) > 10f32.to_radians().cos();
    let slope = (fwd + back).length() * 0.5;
    let d = if smooth && slope > 1e-3 { g[0] / slope } else { g[0] };
    d.abs() / tol
}