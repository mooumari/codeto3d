//! Mesh simplification by edge collapse with quadric error metrics
//! (Garland & Heckbert 1997).
//!
//! Every vertex carries a quadric: the sum of squared distances to the planes
//! of the triangles around it in the original mesh. Collapsing an edge merges
//! the two quadrics and places the new vertex where the merged quadric is
//! smallest, so flat areas collapse to a few large triangles while curved areas
//! and sharp edges keep the vertices they need. The quadrics only rank the
//! collapses: whether one is allowed is decided by the true surface. The field
//! is evaluated at the new vertex and at points on every changed triangle, and
//! the collapse is refused if any of them strays more than the tolerance.
//! Collapses that would fold the surface, create slivers or break manifoldness
//! are refused too.
//!
//! Every triangle keeps its material. Borders between materials are hard
//! constraints: a vertex on a border can only merge along the border, and a
//! vertex merging into a border vertex does not move it. Sharp color borders are
//! borders too (each side is a color region, packed into the face materials
//! while simplifying). Wherever colors vary, a merge must keep the colors the
//! changed triangles show within `COLOR_MATCH` of the field's (see
//! `colors_hold`): one check for smooth blends and for sharp borders.
//!
//! Merged vertices move along the surface, so their normals are measured again
//! from the field at their final positions.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use glam::{DVec3, Vec3};

use crate::bounds::Aabb;
use crate::mesh::{Field, Mesh};
use crate::par::par_map;
use crate::qef::Qef;

/// Weight of the planes that pin material borders, relative to surface planes.
const BORDER_WEIGHT: f64 = 4.0;
/// Triangles around a sharp vertex within this of a triangle (cosine of 50°, the
/// export's crease angle) are on its side of the edge.
const SIDE_DOT: f32 = 0.643;
/// The export's tests (see `shading`): a flat triangle (cosine of 2°), and a
/// corner sample sure of its side (cosine of 30°).
const EXPORT_FLAT_DOT: f32 = 0.9994;
const EXPORT_SURE_DOT: f32 = 0.866;
/// A collapse may not turn any triangle by more than this (cosine of ~75°).
const MIN_NORMAL_DOT: f32 = 0.25;
/// Triangles with worse quality than this (1 = equilateral) are not created.
const MIN_QUALITY: f32 = 0.08;
/// Colors closer than this in every channel (linear RGB) count as the same; it is
/// also how far the mesh's blended colors may drift from the field's.
pub(crate) const COLOR_MATCH: f32 = 0.03;
/// A step this big (in some channel) between neighbors may be a sharp color
/// border (when the change is sudden), not part of a smooth blend. Small enough
/// for subtle stripes (wood grain); the border test then checks it is sudden.
pub(crate) const COLOR_JUMP: f32 = 0.04;
/// Shading limit at the default tolerance (a quarter voxel): at points on a new
/// triangle, the blend of its corner normals (what renderers draw) may differ
/// from the field's normal by at most this many degrees. A long triangle reaching
/// from a curved area into a flat one breaks it and would show as a streak; big
/// triangles on smooth curves blend well and pass. A looser tolerance loosens it
/// too (with the square root of the ratio), up to `MAX_SHADE_DEGREES`.
const SHADE_DEGREES: f32 = 10.0;
const MAX_SHADE_DEGREES: f32 = 40.0;
/// The shading limit where the true surface under a triangle is flat (its normal
/// the same, within `FLAT_SPREAD_DEGREES`, at every sample): any shading slope on a
/// flat face shows, unlike on a curve. Scales with the tolerance like `SHADE_DEGREES`.
const FLAT_SHADE_DEGREES: f32 = 3.0;
const FLAT_SPREAD_DEGREES: f32 = 1.0;
/// Where shading is checked on a triangle (barycentric): near each corner, where
/// that corner's normal dominates the blend (and where streaks start), and in
/// the middle, where all three count alike: a long triangle from a rounded
/// edge across a flat side shaded within the limit near its corners but
/// tilted by a third of the edge's turn in the middle (dents along a lamp's
/// round base).
const SHADE_SAMPLES: [[f32; 3]; NS] = [[0.8, 0.1, 0.1], [0.1, 0.8, 0.1], [0.1, 0.1, 0.8], [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]];
const NS: usize = 4;
/// A sample past the shading limit still passes when the merge left it as it
/// was: the blend and the field's normal there both within this (cosine of
/// 0.25°) of before. Rounding noise only, so the shading cannot creep.
const SAME_SHADE_DOT: f32 = 0.99999;
/// A bend this sharp (degrees) within half a cell is too tight for any mesh to
/// shade: samples on it are judged a little way further in (see
/// `State::tight_bend`).
const TIGHT_BEND_DEGREES: f32 = 45.0;
/// On a round bend the normal in the middle differs from both sides by more
/// than this (degrees); on a sharp crease it matches one side.
const ROUND_BEND_DEGREES: f32 = 5.0;
/// Input faces around a vertex meeting at more than this (cosine of 50°, as in
/// shading::CREASE_DEGREES) mark a sharp edge, whose exported normals are split
/// per side; the shading check uses the triangle's own normal there.
const SHARP_DOT: f32 = 0.643;

/// The most times a pass over a chunk puts an edge to the full shape and
/// shading checks (the passes after it try again, starting where it gave
/// up; the last pass has no limit: a small rounded box needs the tries; 2
/// left a rounded box with a ball cut out 16% heavier).
const MOST_TRIES: u32 = 3;

/// A merge on a flat area (see `State::flat_merge`): normals within this of the
/// plane's (cosine of about 0.6°), points within this part of the tolerance of it.
const FLAT_MERGE_DOT: f32 = 0.99995;
const FLAT_MERGE_DEPTH: f32 = 0.02;

/// What to simplify toward.
/// A vertex's skin weights: up to 4 (bone, weight) pairs, weights summing to 1.
pub type SkinKey = ([u16; 4], [f32; 4]);

/// For skinned meshes, the most the weights may change along one edge (half the
/// summed difference: 0 same, 1 entirely different bones). Keeps a few rings of
/// vertices across every joint's blend so the skin bends smoothly there.
pub(crate) const SKIN_STEP: f32 = 0.3;

pub(crate) fn skin_diff(a: &SkinKey, b: &SkinKey) -> f32 {
    let w = |k: &SkinKey, bone: u16| (0..4).filter(|&i| k.0[i] == bone && k.1[i] > 0.0).map(|i| k.1[i]).sum::<f32>();
    let mut d = 0.0;
    for i in 0..4 {
        if a.1[i] > 0.0 {
            d += (a.1[i] - w(b, a.0[i])).abs();
        }
        if b.1[i] > 0.0 && w(a, b.0[i]) == 0.0 {
            d += b.1[i];
        }
    }
    d * 0.5
}

#[derive(Clone, Copy, Debug)]
pub struct Target {
    /// Allowed surface deviation (world units). Collapses up to this error are free.
    pub tolerance: f32,
    /// Keep collapsing past the tolerance until at most this many triangles remain.
    pub max_triangles: Option<usize>,
    /// Never go past the tolerance: stop at `max_triangles` or when nothing within
    /// the tolerance is left, with every shape check on (levels of detail).
    pub within: bool,
    /// Merges on flat areas may skip the field (see `State::flat_merge`). Not
    /// with textures: the borders of what is painted are in the pictures, not
    /// the mesh, and the merges must not be steered across them any other way.
    /// (Tried: a tea tin's painted front shaded 15% worse.)
    pub flat: bool,
}

/// How fast the field rises at a point (1 for a true distance), from its value
/// `v` there and `g`, the values a step `e` either side along x, y and z (+x,
/// -x, +y, -y, +z, -z). 1 on a crease (the slopes forward and backward point
/// different ways) or where it hardly rises at all.
fn field_slope(g: &[f32; 6], v: f32, e: f32) -> f32 {
    let fwd = Vec3::new(g[0] - v, g[2] - v, g[4] - v) / e;
    let back = Vec3::new(v - g[1], v - g[3], v - g[5]) / e;
    let slope = (fwd + back).length() * 0.5;
    if fwd.normalize_or_zero().dot(back.normalize_or_zero()) > SMOOTH_SLOPE_DOT && slope > 1e-3 {
        slope
    } else {
        1.0
    }
}

/// Forward and backward slopes closer than this (cosine of 10°): no crease
/// between them (as `quality::off_by`).
const SMOOTH_SLOPE_DOT: f32 = 0.985;

pub(crate) fn same_color(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= COLOR_MATCH)
}

/// Whether two neighbors' colors differ by a sharp border.
pub(crate) fn color_jump(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).any(|i| (a[i] - b[i]).abs() > COLOR_JUMP)
}

fn quality(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let area2 = (b - a).cross(c - a).length();
    let l = (b - a).length_squared() + (c - b).length_squared() + (a - c).length_squared();
    if l <= 0.0 { 0.0 } else { 2.0 * 3f32.sqrt() * area2 / l }
}

struct State {
    fmat: Vec<u32>,
    colors: Vec<[f32; 3]>,
    /// Whether the mesh has more than one color (with textures, all are white).
    colored: bool,
    /// Materials (with their color regions) whose own vertices differ in color: the export
    /// blends their vertex colors right up to a border, through the border
    /// vertices' colors, instead of showing one flat color (see `colors_hold`).
    blended: Vec<u32>,
    /// The field's normal at each vertex's current position.
    vn: Vec<Vec3>,
    /// Step for measuring the field's normal (a fraction of a voxel).
    grad_eps: f32,
    /// Cosine of the shading limit (see `SHADE_DEGREES`).
    min_shade_dot: f32,
    /// Cosine of the shading limit on flat areas (see `FLAT_SHADE_DEGREES`).
    min_flat_shade_dot: f32,
    /// Vertices on a sharp edge of the input mesh (faces disagree by more than 50°).
    sharp0: Vec<bool>,
    /// Skin weights per vertex, for meshes that will be skinned.
    skin: Option<Vec<SkinKey>>,
    pos: Vec<Vec3>,
    q: Vec<Qef>,
    faces: Vec<[u32; 3]>,
    face_alive: Vec<bool>,
    vfaces: Vec<Vec<u32>>,
    stamp: Vec<u32>,
    alive: Vec<bool>,
    /// Scratch for `can_collapse`.
    tmp: std::cell::RefCell<Vec<u32>>,
    /// The field's material at each vertex, once asked (u32::MAX: not yet).
    vmat: std::cell::RefCell<Vec<u32>>,
}

/// Face materials (with their color regions packed in) whose vertices off any
/// border (all of whose triangles are of that one) do not all share one color:
/// they show blended vertex colors rather than one flat color.
fn blended_materials(faces: &[[u32; 3]], fmat: &[u32], colors: &[[f32; 3]]) -> Vec<u32> {
    let mut own: Vec<u32> = vec![u32::MAX; colors.len()];
    const SEAM: u32 = u32::MAX - 1;
    for (t, &m) in faces.iter().zip(fmat) {
        for &v in t {
            let o = &mut own[v as usize];
            *o = if *o == u32::MAX || *o == m { m } else { SEAM };
        }
    }
    let mut first: HashMap<u32, [f32; 3]> = HashMap::new();
    let mut out = Vec::new();
    for (v, &m) in own.iter().enumerate() {
        if m >= SEAM || out.contains(&m) {
            continue;
        }
        let c = *first.entry(m).or_insert(colors[v]);
        if !same_color(c, colors[v]) {
            out.push(m);
        }
    }
    out
}

impl State {
    /// Number of different materials on the triangles around v.
    fn material_count(&self, v: u32) -> usize {
        let fs = &self.vfaces[v as usize];
        let Some(&first) = fs.first() else { return 0 };
        let m0 = self.fmat[first as usize];
        let mut other = None;
        for &f in fs {
            let m = self.fmat[f as usize];
            if m != m0 {
                match other {
                    None => other = Some(m),
                    Some(o) if o != m => return 3,
                    _ => {}
                }
            }
        }
        if other.is_some() { 2 } else { 1 }
    }

    /// Whether the two triangles sharing edge a-b have different materials.
    /// How many border edges (between different materials or regions) meet at v.
    fn border_edges(&self, v: u32) -> usize {
        let mut nbrs = Vec::new();
        self.neighbors(v, &mut nbrs);
        nbrs.iter().filter(|&&w| self.is_border_edge(v, w)).count()
    }

    fn is_border_edge(&self, a: u32, b: u32) -> bool {
        let mut ms = self.vfaces[a as usize].iter().filter(|&&f| self.faces[f as usize].contains(&b)).map(|&f| self.fmat[f as usize]);
        match (ms.next(), ms.next()) {
            (Some(x), Some(y)) => x != y,
            _ => false,
        }
    }

    /// Whether v sits on a sharp edge or corner. Decided on the input mesh, whose
    /// small grid triangles follow the surface closely; merged triangles can be
    /// long and tilted, and would make smooth fillets look sharp.
    fn sharp(&self, v: u32) -> bool {
        self.sharp0[v as usize]
    }

    /// Whether the true surface is sharp at v: the field's normal a little way
    /// into each triangle around v disagrees between triangles. The same test
    /// `shading::split_creases_map` uses to split the export.
    fn field_sharp(&self, v: u32, s: &mut Scratch, dist: &mut Dist) -> bool {
        let p = self.pos[v as usize];
        let (e, cell) = (self.grad_eps, self.grad_eps * 20.0);
        s.pts.clear();
        for &f in &self.vfaces[v as usize] {
            let t = self.faces[f as usize];
            let c = (self.pos[t[0] as usize] + self.pos[t[1] as usize] + self.pos[t[2] as usize]) / 3.0;
            let to = c - p;
            let q = p + to.normalize_or_zero() * (to.length() * 0.5).min(cell * 0.5);
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                s.pts.push(q + axis * e);
                s.pts.push(q - axis * e);
            }
        }
        s.vals.resize(s.pts.len(), 0.0);
        dist(&s.pts, &mut s.vals);
        let ns: Vec<Vec3> =
            s.vals.chunks_exact(6).map(|g| Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero()).collect();
        ns.iter().enumerate().any(|(i, n)| ns[i + 1..].iter().any(|m| n.dot(*m) < SHARP_DOT))
    }

    /// Whether colors may change around a or b: a vertex there has a different
    /// color (a blend) or sits on a border (it shows a color per side).
    fn colors_vary(&self, a: u32, b: u32) -> bool {
        let c = self.colors[a as usize];
        [a, b]
            .iter()
            .flat_map(|&v| &self.vfaces[v as usize])
            .flat_map(|&f| self.faces[f as usize])
            .any(|w| !same_color(self.colors[w as usize], c) || self.material_count(w) > 1)
    }

    /// Whether the colors still look right after merging b into a at x (with
    /// color cx there): on every changed triangle, at its center and halfway
    /// to each corner, the color it shows must be within `COLOR_MATCH` of the
    /// field's. A triangle next to a border (between materials or color
    /// regions) shows its side's color, as in the export: the field's color in
    /// its middle before the merge. Elsewhere it shows the blend of its corners'
    /// colors. One check for smooth blends and for sharp borders (a triangle
    /// stretched across to the other side). Not with textures: the pictures hold
    /// the colors (the mesh's are all white), and material borders stay put
    /// on their own (see `removable` and `keeps_border`).
    fn colors_hold(&self, a: u32, b: u32, x: Vec3, cx: [f32; 3], paint: &mut SampleAt) -> bool {
        let x_border = self.material_count(a) > 1 || self.material_count(b) > 1;
        for &v in &[a, b] {
            for &f in &self.vfaces[v as usize] {
                let t = self.faces[f as usize];
                if t.contains(&a) && t.contains(&b) {
                    continue;
                }
                let border = |i: u32| if i == a || i == b { x_border } else { self.material_count(i) > 1 };
                let on_border = t.iter().any(|&i| border(i));

                // A border on a crease (two colored shapes joined; the corners'
                // normals lean far from the triangle): the color right at the
                // crease flips with tiny moves, so it cannot be judged there. The
                // border itself stays put (see `removable`).
                if on_border {
                    let q = t.map(|i| self.pos[i as usize]);
                    let own = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
                    if t.iter().any(|&w| self.vn[w as usize].dot(own) < 0.8) {
                        continue;
                    }
                }
                // A side of one flat color shows that color up to the border; a
                // side whose colors blend (a soft paint edge fading out into the
                // fur) blends its corners' colors right up to it, as anywhere: a
                // long triangle from a light border vertex into the dark showed
                // a light streak (a spike) there.
                let flat = !self.blended.contains(&self.fmat[f as usize]);
                let side = (on_border && flat).then(|| {
                    let before = t.iter().map(|&i| self.pos[i as usize]).sum::<Vec3>() / 3.0;
                    paint(before).c
                });
                let corner = t.map(|i| {
                    let p = if i == a || i == b { x } else { self.pos[i as usize] };
                    let c = match side {
                        Some(sc) => sc,
                        _ if i == a || i == b => Vec3::from(cx),
                        _ => Vec3::from(self.colors[i as usize]),
                    };
                    (p, c)
                });
                let center = (corner[0].0 + corner[1].0 + corner[2].0) / 3.0;
                let center_c = (corner[0].1 + corner[1].1 + corner[2].1) / 3.0;
                for k in 0..4 {
                    let (q, shown) = if k == 0 { (center, center_c) } else { (center.lerp(corner[k - 1].0, 0.5), center_c.lerp(corner[k - 1].1, 0.5)) };
                    if (paint(q).c - shown).abs().max_element() > COLOR_MATCH {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn neighbors(&self, v: u32, out: &mut Vec<u32>) {
        out.clear();
        for &f in &self.vfaces[v as usize] {
            for &w in &self.faces[f as usize] {
                if w != v {
                    out.push(w);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// Cost (mean squared distance to the original planes) and position of collapsing a-b.
    fn cost(&self, a: u32, b: u32) -> (f64, Vec3) {
        let q = self.q[a as usize].add(&self.q[b as usize]);
        let mid = ((self.pos[a as usize] + self.pos[b as usize]) * 0.5).as_dvec3();
        let x: DVec3 = q.solve(mid, 1e-3);
        // Do not let a badly conditioned solve move the vertex far from the edge.
        let len = self.pos[a as usize].distance(self.pos[b as usize]) as f64;
        let x = if x.distance(mid) > 2.0 * len { mid } else { x };
        (q.eval(x) / q.w.max(1e-30), x.as_vec3())
    }

    /// Whether collapsing a-b into a vertex at `x` keeps the mesh manifold and unfolded.
    fn can_collapse(&self, a: u32, b: u32, x: Vec3, locked: &[bool], na: &mut Vec<u32>, nb: &mut Vec<u32>) -> bool {
        // The triangles first: no folds, no slivers (cheap, and refuses most).
        for &v in &[a, b] {
            for &f in &self.vfaces[v as usize] {
                let t = self.faces[f as usize];
                if t.contains(&a) && t.contains(&b) {
                    continue;
                }
                let p = t.map(|i| self.pos[i as usize]);
                let moved = t.map(|i| if i == v { x } else { self.pos[i as usize] });
                let n0 = (p[1] - p[0]).cross(p[2] - p[0]);
                let n1 = (moved[1] - moved[0]).cross(moved[2] - moved[0]);
                if n1.length_squared() == 0.0 || n0.normalize_or_zero().dot(n1.normalize()) < MIN_NORMAL_DOT {
                    return false;
                }
                let q1 = quality(moved[0], moved[1], moved[2]);
                if q1 < MIN_QUALITY && q1 < quality(p[0], p[1], p[2]) {
                    return false;
                }
            }
        }
        // Link condition: the only vertices adjacent to both are the tips of the two shared triangles.
        self.neighbors(a, na);
        self.neighbors(b, nb);
        let common = na.iter().filter(|v| nb.binary_search(v).is_ok()).count();
        let shared = self.vfaces[a as usize].iter().filter(|&&f| self.faces[f as usize].contains(&b)).count();
        if shared != 2 || common != 2 {
            return false;
        }
        // Every vertex must keep at least 3 neighbors; otherwise a small closed
        // piece (a tetrahedron) would flatten into two back-to-back triangles.
        if na.len() + nb.len() - 4 < 3 {
            return false;
        }
        let mut tmp = self.tmp.borrow_mut();
        for &w in na.iter().filter(|v| nb.binary_search(v).is_ok()) {
            self.neighbors(w, &mut tmp);
            if tmp.len() <= 3 {
                return false;
            }
        }
        // Locked vertices are shared with another chunk that cannot see this one:
        // a new edge between two of them could duplicate an edge made over there.
        if locked[a as usize] && nb.iter().any(|&w| w != a && locked[w as usize] && na.binary_search(&w).is_err()) {
            return false;
        }
        // Skinned: no new edge may span a large change in weights.
        if let Some(sk) = &self.skin {
            let ka = &sk[a as usize];
            if nb.iter().any(|&w| w != a && na.binary_search(&w).is_err() && skin_diff(ka, &sk[w as usize]) > SKIN_STEP) {
                return false;
            }
        }
        true
    }

    /// Checks the new vertex, the centroid of every triangle the collapse changes,
    /// and the midpoint of every new edge (from x to a neighbor of either
    /// endpoint), against the true surface. Each changed triangle must also face
    /// the way the field rises: just in front of its centroid the field must be
    /// larger than just behind it, so a collapse cannot fold the surface onto the
    /// far side of a thin wall. Finally the shading must hold: at each changed
    /// triangle's centroid, the blend of its corner normals (what a renderer draws)
    /// must point close to the field's normal there.
    #[allow(clippy::too_many_arguments)]
    fn stays_on_surface(
        &self,
        a: u32,
        b: u32,
        x: Vec3,
        tol: f32,
        na: &[u32],
        nb: &[u32],
        s: &mut Scratch,
        dist: &mut Dist,
    ) -> bool {
        // Two checks. The shape: x, each changed triangle's centroid with a probe
        // in front and behind, and the midpoint of every new edge must lie on the
        // surface. The shading (checked first, as it refuses far more often).
        s.pts.clear();
        s.pts.push(x);
        s.pairs.clear();
        s.tris.clear();
        s.turn.clear();
        // The front/behind probes stay within half a cell: a larger tolerance
        // (far levels of detail) must not let them jump over a thin wall.
        let h = (tol * 0.5).min(self.grad_eps * 10.0);
        for &v in &[a, b] {
            for &f in &self.vfaces[v as usize] {
                let t = self.faces[f as usize];
                if t.contains(&a) && t.contains(&b) {
                    continue;
                }
                let p = t.map(|i| if i == a || i == b { x } else { self.pos[i as usize] });
                let c = (p[0] + p[1] + p[2]) / 3.0;
                let ci = s.pts.len();
                s.pts.push(c);
                let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
                if n != Vec3::ZERO && h > 0.0 {
                    s.pairs.push(s.pts.len());
                    s.pts.push(c + n * h);
                    s.pts.push(c - n * h);
                }
                // How far the merge turns it: the most turned are the likeliest
                // to shade wrong, and are checked first (see below).
                let n0 = (self.pos[t[1] as usize] - self.pos[t[0] as usize]).cross(self.pos[t[2] as usize] - self.pos[t[0] as usize]).normalize_or_zero();
                s.turn.push(n0.dot(n));
                s.tris.push((t, ci, 0, n));
            }
        }
        let edges = s.pts.len();
        for &w in na.iter().chain(nb) {
            if w != a && w != b {
                s.pts.push(x.lerp(self.pos[w as usize], 0.5));
            }
        }

        // Stage 2, the shading: the field's normal at x, then near each corner of
        // every changed triangle (where that corner's normal dominates the blend),
        // from forward differences. Triangles go one at a time, so a refusal (the
        // common case on bumpy shapes) stops early.
        let e = self.grad_eps;
        let mut g = [0.0f32; 6];
        let gp = [x + Vec3::X * e, x - Vec3::X * e, x + Vec3::Y * e, x - Vec3::Y * e, x + Vec3::Z * e, x - Vec3::Z * e];
        dist(&gp, &mut g);
        let nx = Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
        s.normal = nx;
        // Corners on a sharp edge get a normal per side when exported.
        let x_sharp = self.sharp(a) || self.sharp(b);
        // Border vertices (between materials or color regions) are split too,
        // each side getting its own normal.
        let x_border = self.material_count(a) > 1 || self.material_count(b) > 1;
        if s.looks.len() > 1 << 20 {
            s.looks.clear();
        }
        // Every triangle must pass, so the order changes nothing but how soon
        // a refusal is found: the most turned first.
        s.order.clear();
        s.order.extend(0..s.tris.len());
        let turn = &s.turn;
        s.order.sort_by(|&i, &j| turn[i].total_cmp(&turn[j]));
        for &i in &s.order {
            let (t, _, _, n) = s.tris[i];
            if n == Vec3::ZERO {
                continue;
            }
            let now = self.shade_dots(t, a, b, x, nx, x_sharp, x_border, &mut s.looks, dist, true);
            // Near each corner the triangle must shade within the limit, or, on a
            // bend too tight for any mesh (an edge rounded by less than about half
            // a cell, where even the input's small triangles shade off), exactly
            // as it did before the merge: a merge that only slides a corner along
            // such an edge (straight along its length) changes nothing there.
            let mut before = None;
            for k in 0..NS {
                let Some(new) = now[k] else { continue };
                if new.dot >= new.limit {
                    continue;
                }
                // Only a sample on a tight bend may pass by shading as before.
                if !new.tight {
                    return false;
                }
                let before = before.get_or_insert_with(|| self.shade_dots(t, u32::MAX, u32::MAX, x, nx, false, false, &mut s.looks, dist, false));
                let same = |old: &Shade| {
                    new.tight && old.tight && new.blend.dot(old.blend) >= SAME_SHADE_DOT && new.field.dot(old.field) >= SAME_SHADE_DOT
                };
                if before[k].as_ref().is_some_and(same) {
                    continue;
                }
                return false;
            }
        }
        // Stage 1 check (after stage 2, which refuses far more often).
        s.vals.resize(s.pts.len(), 0.0);
        dist(&s.pts, &mut s.vals);
        // The field's value is a distance only where it rises 1 per meter.
        // Blends (smooth unions and cuts), tapers and scaled shapes rise slower,
        // so a value within the tolerance can be a point further off than it:
        // the tolerance shrinks by the slope at x (as `quality::off_by` judges
        // it). Not on a crease, where the slopes either side partly cancel.
        let tol = tol * field_slope(&g, s.vals[0], e).min(1.0);
        let near = |d: f32| d.abs() <= tol;
        if !near(s.vals[0]) || !s.tris.iter().all(|t| near(s.vals[t.1])) || !s.vals[edges..].iter().all(|&d| near(d)) {
            return false;
        }
        if !s.pairs.iter().all(|&k| s.vals[k] > s.vals[k + 1]) {
            return false;
        }
        true
    }

    /// Whether the true surface bends too tightly at q for any mesh to shade it:
    /// the field's normal a quarter cell to either side (along the triangle,
    /// whose normal is n) turns by more than `TIGHT_BEND_DEGREES`. An edge
    /// rounded by less than about half a cell: the mesh makes it a crease or a
    /// strip of small cells, and where a sample lands on it is chance. Only a
    /// round bend: the field's normal at q (`at`) must lie between the two
    /// sides, unlike on a sharp crease, which the export splits and shades.
    fn tight_bend(&self, q: Vec3, n: Vec3, at: Vec3, dist: &mut Dist) -> bool {
        let e = self.grad_eps;
        let d = self.grad_eps * 5.0;
        let u = n.any_orthonormal_vector();
        let v = n.cross(u);
        let mut pts = [Vec3::ZERO; 16];
        for (j, c) in [q + u * d, q - u * d, q + v * d, q - v * d].into_iter().enumerate() {
            pts[j * 4] = c;
            pts[j * 4 + 1] = c + Vec3::X * e;
            pts[j * 4 + 2] = c + Vec3::Y * e;
            pts[j * 4 + 3] = c + Vec3::Z * e;
        }
        let mut vals = [0.0f32; 16];
        dist(&pts, &mut vals);
        let g = |j: usize| {
            let g = &vals[j * 4..j * 4 + 4];
            Vec3::new(g[1] - g[0], g[2] - g[0], g[3] - g[0]).normalize_or_zero()
        };
        let cos = TIGHT_BEND_DEGREES.to_radians().cos();
        let apart = ROUND_BEND_DEGREES.to_radians().cos();
        [(0, 1), (2, 3)].iter().any(|&(i, j)| {
            g(i) != Vec3::ZERO && g(j) != Vec3::ZERO && g(i).dot(g(j)) < cos && at.dot(g(i)) < apart && at.dot(g(j)) < apart
        })
    }

    /// How triangle t will shade near each corner (at `SHADE_SAMPLES`): the dot
    /// of the blend of its corner normals with the field's normal there, and the
    /// limit for it; None where it cannot be judged. Corners a and b are moved to
    /// x, with the field's normal nx (`u32::MAX` for both: the triangle as it is).
    /// With `early`, the samples after the first that fails outright (past
    /// the limit, not on a tight bend) are left out.
    #[allow(clippy::too_many_arguments)]
    fn shade_dots(
        &self,
        t: [u32; 3],
        a: u32,
        b: u32,
        x: Vec3,
        nx: Vec3,
        x_sharp: bool,
        x_border: bool,
        looks: &mut HashMap<([u32; 9], u8), (Vec3, Vec3)>,
        dist: &mut Dist,
        early: bool,
    ) -> [Option<Shade>; NS] {
        let e = self.grad_eps;
        let mut pts = [Vec3::ZERO; 4 * NS];
        let mut vals = [0.0f32; 4 * NS];
        let p = t.map(|i| if i == a || i == b { x } else { self.pos[i as usize] });
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        if n == Vec3::ZERO {
            return [None; NS];
        }
        for (k, w) in SHADE_SAMPLES.iter().enumerate() {
            let q = p[0] * w[0] + p[1] * w[1] + p[2] * w[2];
            pts[k * 4] = q;
            pts[k * 4 + 1] = q + Vec3::X * e;
            pts[k * 4 + 2] = q + Vec3::Y * e;
            pts[k * 4 + 3] = q + Vec3::Z * e;
        }
        dist(&pts, &mut vals);
        // How the export will light each corner (see
        // `shading::split_creases_map`): a smooth corner by the field's
        // normal there, a corner on a sharp edge by its side of the edge.
        let c = (p[0] + p[1] + p[2]) / 3.0;
        // Triangles touching a border between materials or color regions:
        // when the border lies on a crease (a union of two colored shapes),
        // samples right on it have no one normal.
        let on_border = t.iter().any(|&i| if i == a || i == b { x_border } else { self.material_count(i) > 1 });
        let mut corner = [Vec3::ZERO; 3];
        for k in 0..3 {
            let i = t[k];
            let (vn, sharp) = if i == a || i == b { (nx, x_sharp || x_border) } else { (self.vn[i as usize], self.sharp(i) || self.material_count(i) > 1) };
            corner[k] = if !on_border && (sharp || vn == Vec3::ZERO) {
                // As the export does it (`shading::split_creases_map`).
                // Each triangle around the corner gets a direction: its
                // own if it lies on a flat face (the field halfway to each
                // corner agrees with it), else the field's normal a little
                // way into it by this corner (its own when the two
                // disagree badly). The corner's normal is the average of
                // the directions on this triangle's side, by size.
                let moved = |w: u32| if w == a || w == b { x } else { self.pos[w as usize] };
                let mut look_into = |q: [Vec3; 3], at: usize| -> (Vec3, Vec3) {
                    let area = (q[1] - q[0]).cross(q[2] - q[0]);
                    let own = area.normalize_or_zero();
                    let c = (q[0] + q[1] + q[2]) / 3.0;
                    let to = c - q[at];
                    let o = q[at] + to.normalize_or_zero() * (to.length() * 0.5).min(self.grad_eps * 10.0);
                    // (No direction of its own: nothing to measure.)
                    if own == Vec3::ZERO {
                        return (own, area);
                    }
                    // The field's normal at a point, forward differences.
                    let mut normal_at = |base: Vec3| {
                        let gp = [base, base + Vec3::X * e, base + Vec3::Y * e, base + Vec3::Z * e];
                        let mut gv = [0.0f32; 4];
                        dist(&gp, &mut gv);
                        Vec3::new(gv[1] - gv[0], gv[2] - gv[0], gv[3] - gv[0]).normalize_or_zero()
                    };
                    // On a flat face when the field agrees with it halfway to
                    // each corner: asked one corner at a time, as most
                    // triangles disagree at the first or agree at all three
                    // (8 or 12 points, not 16; a third of a gear's simplifying
                    // was spent here).
                    if (0..3).all(|j| normal_at((c + q[j]) * 0.5).dot(own) >= EXPORT_FLAT_DOT) {
                        return (own, area);
                    }
                    let n = normal_at(o);
                    let d = if n != Vec3::ZERO && n.dot(own) >= EXPORT_SURE_DOT { n } else { own };
                    (d, d * area.length())
                };
                let mut look = |q: [Vec3; 3], at: usize| -> (Vec3, Vec3) {
                    let key = (std::array::from_fn(|j| q[j / 3][j % 3].to_bits()), at as u8);
                    if let Some(&got) = looks.get(&key) {
                        return got;
                    }
                    let got = look_into(q, at);
                    looks.insert(key, got);
                    got
                };
                let (mine, _) = look(p, k);
                let around: &[u32] = if i == a || i == b { &[a, b] } else { std::slice::from_ref(&t[k]) };
                let mut sum = Vec3::ZERO;
                for &v in around {
                    for &f in &self.vfaces[v as usize] {
                        let tf = self.faces[f as usize];
                        if tf.contains(&a) && tf.contains(&b) {
                            continue;
                        }
                        let q = tf.map(moved);
                        let at = tf.iter().position(|&w| w == v).unwrap();
                        let (d, weighted) = look(q, at);
                        if d.dot(mine) >= SIDE_DOT {
                            sum += weighted;
                        }
                    }
                }
                let side = sum.normalize_or_zero();
                if side == Vec3::ZERO { n } else { side }
            } else if sharp || vn == Vec3::ZERO {
                // Next to a border each side is one material or color: the
                // field a little way into this triangle.
                let to = c - p[k];
                let q = p[k] + to.normalize_or_zero() * (to.length() * 0.5).min(self.grad_eps * 10.0);
                let gp = [q, q + Vec3::X * e, q + Vec3::Y * e, q + Vec3::Z * e];
                let mut gv = [0.0f32; 4];
                dist(&gp, &mut gv);
                let f = Vec3::new(gv[1] - gv[0], gv[2] - gv[0], gv[3] - gv[0]).normalize_or_zero();
                if f == Vec3::ZERO { n } else { f }
            } else {
                vn
            };
        }
        let field: [Vec3; NS] = std::array::from_fn(|k| {
            let g = &vals[k * 4..k * 4 + 4];
            Vec3::new(g[1] - g[0], g[2] - g[0], g[3] - g[0]).normalize_or_zero()
        });
        let flat_cos = FLAT_SPREAD_DEGREES.to_radians().cos();
        let flat = field.iter().all(|f| *f != Vec3::ZERO && f.dot(field[0]) > flat_cos);
        let limit = if flat { self.min_flat_shade_dot } else { self.min_shade_dot };
        let mut out = [None; NS];
        for (k, w) in SHADE_SAMPLES.iter().enumerate() {
            let g = &vals[k * 4..k * 4 + 4];
            let mut field_n = field[k];
            if field_n == Vec3::ZERO {
                continue;
            }
            let mut blend = (corner[0] * w[0] + corner[1] * w[1] + corner[2] * w[2]).normalize_or_zero();
            let mut dot = blend.dot(field_n);
            let q = pts[k * 4];
            if dot < limit && on_border {
                // A sample right on a crease has no one normal: the
                // differences backward disagree with those forward. Skip it.
                let bp = [q - Vec3::X * e, q - Vec3::Y * e, q - Vec3::Z * e];
                let mut bv = [0.0f32; 3];
                dist(&bp, &mut bv);
                let back_n = Vec3::new(g[0] - bv[0], g[0] - bv[1], g[0] - bv[2]).normalize_or_zero();
                if back_n.dot(field_n) < self.min_shade_dot {
                    continue;
                }
            }
            let mut tight = false;
            if dot < limit && self.tight_bend(q, n, field_n, dist) {
                tight = true;
                // The sample is on a bend too tight for any mesh (see
                // `tight_bend`): judge the shading a little way further in,
                // toward the middle, where the field is steady; a small
                // triangle wholly on the bend cannot be judged.
                let to = c - q;
                let len = to.length();
                if len == 0.0 {
                    continue;
                }
                let t = (self.grad_eps * 10.0).min(len) / len;
                let q2 = q + to * t;
                let gp = [q2, q2 + Vec3::X * e, q2 + Vec3::Y * e, q2 + Vec3::Z * e];
                let mut gv = [0.0f32; 4];
                dist(&gp, &mut gv);
                let f2 = Vec3::new(gv[1] - gv[0], gv[2] - gv[0], gv[3] - gv[0]).normalize_or_zero();
                if f2 == Vec3::ZERO || self.tight_bend(q2, n, f2, dist) {
                    continue;
                }
                let w2: [f32; 3] = std::array::from_fn(|j| w[j] + t * (1.0 / 3.0 - w[j]));
                blend = (corner[0] * w2[0] + corner[1] * w2[1] + corner[2] * w2[2]).normalize_or_zero();
                field_n = f2;
                dot = blend.dot(f2);
            }
            out[k] = Some(Shade { dot, limit, blend, field: field_n, tight });
            // `early`: stop at the first sample that fails outright (the
            // merge is refused there; the rest would not be looked at).
            if early && dot < limit && !tight {
                break;
            }
        }
        out
    }

    /// Whether merging border vertex b into a keeps the border (between
    /// materials or color regions) where the field has it: every border edge of
    /// b becomes an edge from a, and the true border must pass within `tol` of
    /// its middle (the two sides are told apart by sampling the field inside the
    /// two triangles along the old edge).
    fn keeps_border(&self, a: u32, b: u32, tol: f32, paint: &mut SampleAt) -> bool {
        let pa = self.pos[a as usize];
        let n = self.vn[a as usize];
        let centroid = |f: u32| self.faces[f as usize].iter().map(|&i| self.pos[i as usize]).sum::<Vec3>() / 3.0;
        let mut nbrs = Vec::new();
        self.neighbors(b, &mut nbrs);
        for &w in &nbrs {
            if w == a {
                continue;
            }
            let mut fs = self.vfaces[b as usize].iter().copied().filter(|&f| self.faces[f as usize].contains(&w));
            let (Some(f1), Some(f2)) = (fs.next(), fs.next()) else { continue };
            if self.fmat[f1 as usize] == self.fmat[f2 as usize] {
                continue;
            }
            let (s1, s2) = (paint(centroid(f1)), paint(centroid(f2)));
            // The two faces' own materials. A sliver hugging the border can have its
            // middle on the other side, so both samples land on one side; the
            // materials still tell the sides apart.
            let (m1, m2) = (crate::borders::face_material(self.fmat[f1 as usize]), crate::borders::face_material(self.fmat[f2 as usize]));
            let side = |s: &crate::sdf::Sample| -> bool {
                if s1.m != s2.m {
                    s.m == s1.m
                } else if m1 != m2 {
                    s.m == m1
                } else {
                    (s.c - s1.c).abs().element_sum() <= (s.c - s2.c).abs().element_sum()
                }
            };
            if s1.m == s2.m && m1 == m2 && !color_jump(s1.c.into(), s2.c.into()) {
                // The sides look alike here (a border fading out): nothing to keep.
                continue;
            }
            let pw = self.pos[w as usize];
            let m = 0.5 * (pa + pw);
            let u = (pw - pa).cross(n).normalize_or_zero() * tol.max(1e-6);
            if u == Vec3::ZERO {
                continue;
            }
            // The true border must cross the band within the tolerance of the new
            // edge. Probe in between too: a painted line thinner than the band has
            // the same side at both ends, though the border runs right there.
            let first = side(&paint(m - u));
            if [-0.5f32, 0.0, 0.5, 1.0].iter().all(|&k| side(&paint(m + u * k)) == first) {
                return false;
            }
        }
        true
    }

    /// Whether merging b into a changes nothing anyone could see: b, a and
    /// every other neighbor of b lie on one plane (within a sliver of the
    /// tolerance), the field's normal at each of them is that plane's, none is
    /// sharp (except on a sharp edge the plane ends at: a box's rim, which the
    /// export shades by side) or on a border, and the colors around are one.
    /// (Letting the rows next to a box's edges merge here, without asking the
    /// field, made a door frame of boxes simplify 3.3 times faster.) With a staying
    /// put, the new triangles then cover exactly what the old ones did (when
    /// none turns over, which `can_collapse` checks), so the field need not be
    /// asked. Some(true) when a's neighbors are on the plane too: then a may
    /// also move along the plane (the triangles around both cover the same).
    ///
    /// One ring further out the surface must still face the same way and show
    /// the same material (the field's, which with textures can change where
    /// the mesh's does not): the long new triangles stop short of where it
    /// starts to bend (a rim rounded by less than a cell) or changes material,
    /// which the full checks look after.
    fn flat_merge(&self, a: u32, b: u32, tol: f32, paint: &mut SampleAt, nb: &mut Vec<u32>) -> Option<bool> {
        let n = self.vn[b as usize];
        if n == Vec3::ZERO || self.material_count(a) != 1 {
            return None;
        }
        if self.colored && self.colors_vary(a, b) {
            return None;
        }
        let m = self.field_material(b, paint);
        let near = tol * FLAT_MERGE_DEPTH;
        let pb = self.pos[b as usize];
        if !self.flat_around(b, n, pb, near, m, paint, nb) {
            return None;
        }
        Some(self.flat_around(a, n, pb, near, m, paint, nb))
    }

    /// The field's material at v (kept until v moves).
    fn field_material(&self, v: u32, paint: &mut SampleAt) -> u32 {
        let mut known = self.vmat.borrow_mut();
        if known[v as usize] == u32::MAX {
            known[v as usize] = paint(self.pos[v as usize]).m;
        }
        known[v as usize]
    }

    /// Whether v, its neighbors and theirs are on the plane through p with
    /// normal n, with the field's material m (see `flat_merge`).
    #[allow(clippy::too_many_arguments)]
    fn flat_around(&self, v: u32, n: Vec3, p: Vec3, near: f32, m: u32, paint: &mut SampleAt, nb: &mut Vec<u32>) -> bool {
        let facing = |w: u32| !self.sharp0[w as usize] && self.vn[w as usize].dot(n) >= FLAT_MERGE_DOT && self.material_count(w) == 1;
        let on_plane = |w: u32| (self.pos[w as usize] - p).dot(n).abs() <= near;
        let on = |w: u32| facing(w) && on_plane(w);
        // A neighbour on a sharp edge of the true surface (a box's edge) may
        // lie on the plane too: the export splits its normal by side, so this
        // side shades flat whatever lies beyond the edge. Not further out:
        // its other neighbours are across the edge.
        let edge = |w: u32| self.sharp0[w as usize] && self.material_count(w) == 1 && on_plane(w);
        if !on(v) || self.field_material(v, paint) != m {
            return false;
        }
        for &f in &self.vfaces[v as usize] {
            let t = self.faces[f as usize].map(|i| self.pos[i as usize]);
            if (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero().dot(n) < FLAT_MERGE_DOT {
                return false;
            }
        }
        self.neighbors(v, nb);
        if !nb.iter().all(|&w| on(w) || (edge(w) && self.field_material(w, paint) == m)) {
            return false;
        }
        let mut far = std::mem::take(&mut *self.tmp.borrow_mut());
        let mut ok = true;
        'out: for &w in nb.iter() {
            if self.sharp0[w as usize] {
                continue;
            }
            self.neighbors(w, &mut far);
            for &u in &far {
                if !(facing(u) || edge(u)) || self.field_material(u, paint) != m {
                    ok = false;
                    break 'out;
                }
            }
        }
        *self.tmp.borrow_mut() = far;
        ok
    }

    /// Whether v may be removed by merging it into `keep`: locked vertices
    /// never go, and border vertices only go along their border.
    fn removable(&self, v: u32, keep: u32, locked: &[bool]) -> bool {
        if locked[v as usize] {
            return false;
        }
        match self.material_count(v) {
            1 => true,
            // A border passes through v once: two border edges. More means the
            // border pinches there (two squares of one color touching at a
            // corner), and v must stay.
            2 => self.is_border_edge(v, keep) && self.border_edges(v) == 2,
            _ => false,
        }
    }
}

/// Evaluates the field at a batch of points.
pub type Dist<'a> = dyn FnMut(&[Vec3], &mut [f32]) + 'a;

/// The field's color at a point.
pub type SampleAt<'a> = dyn FnMut(Vec3) -> crate::sdf::Sample + 'a;

/// How a triangle shades at one sample (see `State::shade_dots`).
#[derive(Clone, Copy)]
struct Shade {
    /// The blend of the corner normals against the field's normal.
    dot: f32,
    limit: f32,
    blend: Vec3,
    field: Vec3,
    /// Whether the sample sat on a tight bend (see `State::tight_bend`).
    tight: bool,
}

#[derive(Default)]
struct Scratch {
    pts: Vec<Vec3>,
    vals: Vec<f32>,
    /// Indices of (front, back) probe pairs in `pts`.
    pairs: Vec<usize>,
    /// The field's normal at the new vertex (set by a successful check).
    normal: Vec3,
    /// Changed triangles: (corners, centroid index, gradient index, face normal).
    tris: Vec<([u32; 3], usize, usize, Vec3)>,
    /// Per changed triangle, its old normal against its new one; and the
    /// order the triangles' shading is checked in.
    turn: Vec<f32>,
    order: Vec<usize>,
    /// Each triangle corner's direction as the export sees it (see
    /// `State::stays_on_surface`), by the triangle's corners and which corner:
    /// the same triangles come up again and again.
    looks: std::collections::HashMap<([u32; 9], u8), (Vec3, Vec3)>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    cost_bits: u64,
    a: u32,
    b: u32,
    sa: u32,
    sb: u32,
    /// Where the merged vertex fits best (bits of x, y, z): still right when
    /// popped, as the stamps say nothing around changed.
    best: [u32; 3],
}

/// Meshes over this size are cut into chunks, and get a region pass (see `simplify`).
const CHUNK_TRIANGLES: usize = 30_000;
/// The most triangles per chunk in the first chunk pass on big meshes (over
/// `BIG_TRIANGLES`): small enough that every core gets some (one chunk's pass
/// runs on one core). Smaller meshes keep `CHUNK_TRIANGLES`: more chunks leave
/// more borders, which only a second chunk pass cleans well.
const FIRST_CHUNK_TRIANGLES: usize = 12_000;
const BIG_TRIANGLES: usize = 240_000;
/// About this many triangles per region in the region pass (see `simplify`).
const REGION_TRIANGLES: usize = 5_000;
/// At most this many regions: each region border is checked again by the last pass.
const MAX_REGIONS: usize = 16;
/// The last pass starts from the edges within this many edges of a region
/// border. Right at the border is not enough: a flat side cut by a border was
/// simplified up to it from both sides, and cleaning it up takes room.
const BORDER_RINGS: usize = 2;
/// Batches of at least this many points are measured on all cores.
const BULK_POINTS: usize = 4096;

/// Simplifies a mesh made from `field`. Large meshes are cut into spatial
/// chunks simplified in parallel (with the vertices on chunk borders locked),
/// twice with the borders moved. Then a region pass: the joined mesh is cut
/// into a few big regions, simplified again in parallel from fresh quadrics (it
/// finds what a pass over the whole mesh would). The last pass over the whole
/// mesh starts only from the edges near region borders, the rest being done.
/// Every collapse is checked against the field, so the passes cannot add up
/// to more than the tolerance.
///
/// `skin`: per input vertex, the skin weights it will get. Simplification then
/// keeps enough vertices across joints for the skin to bend smoothly.
pub fn simplify(mesh: &Mesh, target: Target, field: &Field, skin: Option<&[SkinKey]>) -> Mesh {
    let tris = mesh.triangle_count();
    let max_tris = target.max_triangles.unwrap_or(usize::MAX);
    if tris == 0 || (target.tolerance <= 0.0 && tris <= max_tris) {
        return mesh.clone();
    }
    let times = std::env::var_os("CODETO3D_TIMES").is_some();
    let t0 = crate::Watch::start();
    let per_axis = ((tris as f64 / CHUNK_TRIANGLES as f64).cbrt().ceil() as usize).clamp(1, 4);
    let flat_ok = target.flat;
    let chunked = Target { tolerance: target.tolerance, max_triangles: None, within: false, flat: target.flat };
    let (joined, src) = if per_axis > 1 {
        let first = if tris > BIG_TRIANGLES { FIRST_CHUNK_TRIANGLES } else { CHUNK_TRIANGLES };
        let (m, src, _) = chunked_pass(mesh, chunked, field, per_axis, first, skin, false, flat_ok);
        // The chunks' borders stay at full detail. Run again with the borders moved
        // half a chunk, so the old borders are inside a chunk and get simplified there,
        // also in parallel. Only when much is left: on small meshes the whole pass
        // is quick, and it shades a little better than two rounds of chunks.
        if m.triangle_count() > CHUNK_TRIANGLES {
            let sk = skin.map(|s| src.iter().map(|&g| s[g as usize]).collect::<Vec<_>>());
            let (m, src2, _) = chunked_pass(&m, chunked, field, per_axis, CHUNK_TRIANGLES, sk.as_deref(), true, flat_ok);
            let src: Vec<u32> = src2.iter().map(|&i| src[i as usize]).collect();
            (m, src)
        } else {
            (m, src)
        }
    } else {
        (mesh.clone(), (0..mesh.positions.len() as u32).collect())
    };
    if times { eprintln!("    simplify: {tris} triangles, {per_axis}^3 chunks -> {} in {:.2} s", joined.triangle_count(), t0.secs()); }
    // The region pass, only when much is left (a whole pass over a small mesh
    // is quick, and it shades a little better). Not for levels of detail that
    // stop at a triangle count: the regions know no count and could go further.
    let regions = (joined.triangle_count() / REGION_TRIANGLES).min(MAX_REGIONS);
    let (joined, src, seed) = if joined.triangle_count() > CHUNK_TRIANGLES && !(target.within && target.max_triangles.is_some()) {
        let tr = crate::Watch::start();
        let sk = skin.map(|s| src.iter().map(|&g| s[g as usize]).collect::<Vec<_>>());
        let part = joined.triangle_count().div_ceil(regions);
        let (m, src2, seam) = chunked_pass(&joined, chunked, field, 1, part, sk.as_deref(), false, flat_ok);
        if times { eprintln!("    simplify: {regions} regions -> {} in {:.2} s", m.triangle_count(), tr.secs()); }
        let src: Vec<u32> = src2.iter().map(|&i| src[i as usize]).collect();
        let seam = near_borders(&m, seam, BORDER_RINGS);
        (m, src, Some(seam))
    } else {
        (joined, src, None)
    };
    let joined_skin = skin.map(|s| src.iter().map(|&g| s[g as usize]).collect::<Vec<_>>());
    let t1 = crate::Watch::start();
    let (mut probe, mut colors) = (field.probe(), field.probe());
    let locked = vec![false; joined.positions.len()];
    let mut out = pass(
        &joined,
        target,
        field.cell_size(),
        &locked,
        seed.as_deref(),
        joined_skin.as_deref(),
        flat_ok,
        // (The last pass: nothing comes after it to try again.)
        u32::MAX,
        &mut |p, out| if p.len() >= BULK_POINTS { field.eval_par(p, out) } else { probe.eval_many(p, out) },
        &mut |p| colors.sample(p),
    )
    .0;
    if times { eprintln!("    simplify: whole pass -> {} in {:.2} s", out.triangle_count(), t1.secs()); }
    let t2 = crate::Watch::start();
    // Flat sides the merges could not clean (turned boxes): cut them again.
    if skin.is_none() && target.tolerance > 0.0 {
        if let Some(flat) = crate::planar::flatten(&out, target.tolerance, field.cell_size(), field) {
            out = flat;
        }
    }
    if times { eprintln!("    simplify: flatten {:.2} s", t2.secs()); }
    refresh_normals(&mut out, mesh, field);
    out
}

/// Measures every vertex's normal again: the field's gradient at its final
/// position. A merged vertex slides along the surface, and on a curve the normal
/// it carried from its old spot is wrong at the new one: shading shows that as
/// dents. Unmoved vertices are measured the same way, so neighbors agree (the
/// mesher's normals are averaged over a cell, which differs near tight curves).
pub(crate) fn refresh_normals(out: &mut Mesh, _original: &Mesh, field: &Field) {
    let moved: Vec<usize> = (0..out.positions.len()).collect();
    if moved.is_empty() {
        return;
    }
    let e = field.cell_size() * 0.05;
    let mut pts = Vec::with_capacity(moved.len() * 6);
    for &i in &moved {
        let p = Vec3::from(out.positions[i]);
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            pts.push(p + axis * e);
            pts.push(p - axis * e);
        }
    }
    let mut d = vec![0.0; pts.len()];
    field.eval_par(&pts, &mut d);
    for (k, &i) in moved.iter().enumerate() {
        let g = &d[k * 6..k * 6 + 6];
        let n = Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
        if n != Vec3::ZERO && n.is_finite() {
            out.normals[i] = n.into();
        }
    }
}

/// Marks the vertices within `rings` edges of a marked one.
fn near_borders(mesh: &Mesh, mut near: Vec<bool>, rings: usize) -> Vec<bool> {
    for _ in 0..rings {
        let mut next = near.clone();
        for t in mesh.indices.chunks_exact(3) {
            if t.iter().any(|&v| near[v as usize]) {
                for &v in t {
                    next[v as usize] = true;
                }
            }
        }
        near = next;
    }
    near
}

/// Returns the joined mesh, per vertex its index in `mesh`, and per vertex
/// whether it sits on a chunk border (it was locked).
/// `part_size`: the most triangles per chunk (unless `shifted`).
/// `shifted`: the chunk borders sit half a chunk off (one more chunk per axis), so
/// they fall inside the chunks of an unshifted pass.
#[allow(clippy::too_many_arguments)]
fn chunked_pass(
    mesh: &Mesh,
    target: Target,
    field: &Field,
    per_axis: usize,
    part_size: usize,
    skin: Option<&[SkinKey]>,
    shifted: bool,
    flat_ok: bool,
) -> (Mesh, Vec<u32>, Vec<bool>) {
    let pos: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from(*p)).collect();
    let b = Aabb::from_points(pos.iter().copied());
    let cell = b.size() / per_axis as f32 + Vec3::splat(1e-6);
    let fmat = mesh.triangle_materials();
    let center = |t: &[u32]| (pos[t[0] as usize] + pos[t[1] as usize] + pos[t[2] as usize]) / 3.0;
    let face_chunk: Vec<usize> = if shifted {
        // A grid half a cell off (one more cell per axis).
        let n = per_axis + 1;
        mesh.indices
            .chunks_exact(3)
            .map(|t| {
                let i = ((center(t) - b.min) / cell + Vec3::splat(0.5)).floor().max(Vec3::ZERO).as_uvec3().min(glam::UVec3::splat(n as u32 - 1));
                (i.x + n as u32 * (i.y + n as u32 * i.z)) as usize
            })
            .collect()
    } else {
        // Halved at the middle triangle along the longest side, again and again,
        // until each part is small: parts of even size keep every core busy (a
        // grid over a room's walls leaves most cells empty and a few full).
        let centers: Vec<Vec3> = mesh.indices.chunks_exact(3).map(center).collect();
        let mut chunk = vec![0usize; centers.len()];
        let mut order: Vec<u32> = (0..centers.len() as u32).collect();
        let mut next = 0;
        let mut stack: Vec<&mut [u32]> = vec![&mut order[..]];
        while let Some(part) = stack.pop() {
            if part.len() <= part_size {
                for &f in part.iter() {
                    chunk[f as usize] = next;
                }
                next += 1;
                continue;
            }
            let pb = Aabb::from_points(part.iter().map(|&f| centers[f as usize]));
            let size = pb.size();
            let axis = if size.x >= size.y && size.x >= size.z { 0 } else if size.y >= size.z { 1 } else { 2 };
            let mid = part.len() / 2;
            part.select_nth_unstable_by(mid, |&a, &b| centers[a as usize][axis].total_cmp(&centers[b as usize][axis]).then(a.cmp(&b)));
            let (lo, hi) = part.split_at_mut(mid);
            stack.push(hi);
            stack.push(lo);
        }
        chunk
    };
    let n_chunks = face_chunk.iter().max().map_or(0, |&m| m + 1);
    let mut chunk_faces: Vec<Vec<u32>> = vec![Vec::new(); n_chunks];
    let mut owner = vec![u32::MAX; pos.len()];
    let mut shared = vec![false; pos.len()];
    for (f, t) in mesh.indices.chunks_exact(3).enumerate() {
        let c = face_chunk[f];
        chunk_faces[c].push(f as u32);
        for &v in t {
            let o = &mut owner[v as usize];
            if *o == u32::MAX {
                *o = c as u32;
            } else if *o != c as u32 {
                shared[v as usize] = true;
            }
        }
    }
    // Simplify each chunk on its own, with shared vertices locked.
    let results = par_map(&chunk_faces, |faces| {
        let mut local = HashMap::new();
        let mut sub = Mesh::default();
        let mut globals = Vec::new();
        let mut locked = Vec::new();
        for &f in faces {
            for k in 0..3 {
                let g = mesh.indices[f as usize * 3 + k];
                let l = *local.entry(g).or_insert_with(|| {
                    let gi = g as usize;
                    sub.positions.push(mesh.positions[gi]);
                    sub.normals.push(mesh.normals[gi]);
                    sub.colors.push(mesh.colors[gi]);
                    sub.materials.push(mesh.materials[gi]);
                    globals.push(g);
                    locked.push(shared[gi]);
                    (sub.positions.len() - 1) as u32
                });
                sub.indices.push(l);
            }
            sub.face_materials.push(fmat[f as usize]);
        }
        let (mut probe, mut colors) = (field.probe(), field.probe());
        let sub_skin = skin.map(|s| globals.iter().map(|&g| s[g as usize]).collect::<Vec<_>>());
        let (out, kept, gave_up) = pass(
            &sub,
            target,
            field.cell_size(),
            &locked,
            None,
            sub_skin.as_deref(),
            flat_ok,
            MOST_TRIES,
            &mut |p, o| if p.len() >= BULK_POINTS { field.eval_par(p, o) } else { probe.eval_many(p, o) },
            &mut |p| colors.sample(p),
        );
        // Map surviving shared vertices back to their global ids.
        let ids: Vec<Option<u32>> = kept.iter().map(|&l| locked[l as usize].then(|| globals[l as usize])).collect();
        let src: Vec<u32> = kept.iter().map(|&l| globals[l as usize]).collect();
        (out, ids, src, gave_up)
    });
    // Join, merging shared vertices.
    let mut out = Mesh::default();
    let mut slot: HashMap<u32, u32> = HashMap::new();
    let mut out_src = Vec::new();
    let mut seam = Vec::new();
    for (m, ids, src, gave_up) in results {
        let mut map = Vec::with_capacity(m.positions.len());
        for (i, id) in ids.iter().enumerate() {
            let existing = id.and_then(|g| slot.get(&g).copied());
            let idx = match existing {
                Some(s) => s,
                None => {
                    out.positions.push(m.positions[i]);
                    out.normals.push(m.normals[i]);
                    out.colors.push(m.colors[i]);
                    out.materials.push(m.materials[i]);
                    out_src.push(src[i]);
                    seam.push(id.is_some() || gave_up[i]);
                    let s = (out.positions.len() - 1) as u32;
                    if let Some(g) = id {
                        slot.insert(*g, s);
                    }
                    s
                }
            };
            map.push(idx);
        }
        out.indices.extend(m.indices.iter().map(|&i| map[i as usize]));
        out.face_materials.extend_from_slice(&m.face_materials);
    }
    (out, out_src, seam)
}

/// One simplification pass. Returns the mesh and, for each of its vertices,
/// the index it had in the input.
/// `cell` is the field's voxel size. `seed`: when given, only edges touching a
/// marked vertex are tried at first (the rest were tried by an earlier pass);
/// merges then bring the edges around them in.
fn pass(
    mesh: &Mesh,
    target: Target,
    cell: f32,
    locked: &[bool],
    seed: Option<&[bool]>,
    skin: Option<&[SkinKey]>,
    flat_ok: bool,
    most_tries: u32,
    dist: &mut Dist,
    paint: &mut SampleAt,
) -> (Mesh, Vec<u32>, Vec<bool>) {
    let tol2 = (target.tolerance.max(0.0) as f64).powi(2);
    let mut tris = mesh.triangle_count();
    let max_tris = target.max_triangles.unwrap_or(usize::MAX);
    let nv = mesh.positions.len();
    let faces: Vec<[u32; 3]> = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let fmat = mesh.triangle_materials();
    let pos: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::from(*p)).collect();

    let mut q = vec![Qef::default(); nv];
    let mut vfaces: Vec<Vec<u32>> = vec![Vec::new(); nv];
    let mut edge_faces: HashMap<(u32, u32), [u32; 2]> = HashMap::with_capacity(faces.len() * 3 / 2);
    for (fi, t) in faces.iter().enumerate() {
        let p = t.map(|i| pos[i as usize]);
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        let area = 0.5 * n.length() as f64;
        let n = n.normalize_or_zero();
        for &v in t {
            q[v as usize].add_plane(p[0], n, area);
            vfaces[v as usize].push(fi as u32);
        }
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let e = edge_faces.entry((a.min(b), a.max(b))).or_insert([u32::MAX; 2]);
            if e[0] == u32::MAX { e[0] = fi as u32 } else { e[1] = fi as u32 }
        }
    }
    // Fixed order: floating point sums (and so every later decision) depend on it,
    // and the same input must always give the same mesh.
    let mut edge_faces: Vec<((u32, u32), [u32; 2])> = edge_faces.into_iter().collect();
    edge_faces.sort_unstable_by_key(|e| e.0);
    // Pin material borders: a plane through each border edge, perpendicular to the surface.
    for &((a, b), fs) in &edge_faces {
        if fs[1] == u32::MAX || fmat[fs[0] as usize] == fmat[fs[1] as usize] {
            continue;
        }
        let (pa, pb) = (pos[a as usize], pos[b as usize]);
        for f in fs {
            let t = faces[f as usize].map(|i| pos[i as usize]);
            let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
            let side = (pb - pa).cross(n).normalize_or_zero();
            let w = BORDER_WEIGHT * pa.distance_squared(pb) as f64;
            q[a as usize].add_plane(pa, side, w);
            q[b as usize].add_plane(pa, side, w);
        }
    }

    let mut colors: Vec<[f32; 3]> = mesh.colors.clone();
    let mut st = State {
        blended: blended_materials(&faces, &fmat, &mesh.colors),
        fmat: fmat.clone(),
        colored: colors.iter().any(|&c| !same_color(c, colors[0])),
        colors: colors.clone(),
        vn: {
            // The field's normal at every input vertex, measured the same way as
            // at merged vertices (and as `refresh_normals` does at the end).
            let e = cell * 0.05;
            let mut pts = Vec::with_capacity(nv * 6);
            for p in &pos {
                for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                    pts.push(*p + axis * e);
                    pts.push(*p - axis * e);
                }
            }
            let mut d = vec![0.0; pts.len()];
            dist(&pts, &mut d);
            d.chunks_exact(6)
                .zip(&mesh.normals)
                .map(|(g, old)| {
                    let n = Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero();
                    if n == Vec3::ZERO || !n.is_finite() { Vec3::from(*old) } else { n }
                })
                .collect()
        },
        grad_eps: cell * 0.05,
        min_shade_dot: {
            let ratio = (target.tolerance / (cell * 0.25)).max(0.0).sqrt();
            (SHADE_DEGREES * ratio).clamp(SHADE_DEGREES * 0.5, MAX_SHADE_DEGREES).to_radians().cos()
        },
        min_flat_shade_dot: {
            let ratio = (target.tolerance / (cell * 0.25)).max(0.0).sqrt();
            (FLAT_SHADE_DEGREES * ratio).clamp(FLAT_SHADE_DEGREES * 0.5, MAX_SHADE_DEGREES).to_radians().cos()
        },
        sharp0: {
            let fnorm: Vec<Vec3> = faces
                .iter()
                .map(|t| {
                    let p = t.map(|i| pos[i as usize]);
                    (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero()
                })
                .collect();
            // A vertex is sharp when its triangles disagree and the true surface
            // agrees: the field's normal a little way into each triangle (the same
            // test `shading::split_creases_map` uses to split the export). Small
            // rounded edges have sharp-looking triangles but are not sharp.
            let mut sharp: Vec<bool> = vfaces
                .iter()
                .map(|fs| {
                    fs.iter().enumerate().any(|(i, &f)| fs[i + 1..].iter().any(|&g| fnorm[f as usize].dot(fnorm[g as usize]) < SHARP_DOT))
                })
                .collect();
            let e = cell * 0.05;
            let mut pts = Vec::new();
            for (v, fs) in vfaces.iter().enumerate() {
                if !sharp[v] {
                    continue;
                }
                let p = pos[v];
                for &f in fs {
                    let t = faces[f as usize];
                    let c = (pos[t[0] as usize] + pos[t[1] as usize] + pos[t[2] as usize]) / 3.0;
                    let to = c - p;
                    let q = p + to.normalize_or_zero() * (to.length() * 0.5).min(cell * 0.5);
                    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                        pts.push(q + axis * e);
                        pts.push(q - axis * e);
                    }
                }
            }
            let mut d = vec![0.0; pts.len()];
            dist(&pts, &mut d);
            let mut k = 0;
            for (v, fs) in vfaces.iter().enumerate() {
                if !sharp[v] {
                    continue;
                }
                let ns: Vec<Vec3> = d[k..k + fs.len() * 6]
                    .chunks_exact(6)
                    .map(|g| Vec3::new(g[0] - g[1], g[2] - g[3], g[4] - g[5]).normalize_or_zero())
                    .collect();
                k += fs.len() * 6;
                sharp[v] = ns.iter().enumerate().any(|(i, n)| ns[i + 1..].iter().any(|m| n.dot(*m) < SHARP_DOT));
            }
            sharp
        },
        skin: skin.map(|s| s.to_vec()),
        pos,
        q,
        face_alive: vec![true; faces.len()],
        faces,
        vfaces,
        stamp: vec![0; nv],
        alive: vec![true; nv],
        tmp: Default::default(),
        vmat: std::cell::RefCell::new(vec![u32::MAX; nv]),
    };
    let mut normals: Vec<[f32; 3]> = mesh.normals.clone();
    let mut materials: Vec<u32> = mesh.materials.clone();

    let mut heap = BinaryHeap::with_capacity(edge_faces.len());
    let push = |heap: &mut BinaryHeap<Reverse<Entry>>, st: &State, a: u32, b: u32| {
        let (c, best) = st.cost(a, b);
        let best = best.to_array().map(f32::to_bits);
        heap.push(Reverse(Entry { cost_bits: c.to_bits(), a, b, sa: st.stamp[a as usize], sb: st.stamp[b as usize], best }));
    };
    for &((a, b), _) in &edge_faces {
        if seed.is_none_or(|s| s[a as usize] || s[b as usize]) {
            push(&mut heap, &st, a, b);
        }
    }
    drop(edge_faces);

    let tol = target.tolerance.max(0.0);
    let (mut na, mut nb, mut nf) = (Vec::new(), Vec::new(), Vec::new());
    let mut scratch = Scratch::default();
    // Phase 1 keeps the surface within the tolerance. Phase 2 (only with a
    // triangle budget) ignores it and keeps collapsing the cheapest edges.
    let mut within_tolerance = true;
    // Refused edges may become fine once their surroundings change; they get
    // another try while rounds make progress.
    let mut retry: Vec<(u32, u32)> = Vec::new();
    let mut tris_at_round = tris;
    // Vertices at or next to a merge in this round.
    let mut touched = vec![false; nv];
    // How often each edge was put to the full checks (see `MOST_TRIES`).
    let mut tries: HashMap<(u32, u32), u32> = HashMap::new();
    // Vertices of edges given up on: the next pass starts there too.
    let mut gave_up = vec![false; nv];
    loop {
        let Some(Reverse(e)) = heap.pop() else {
            if !retry.is_empty() && tris < tris_at_round {
                tris_at_round = tris;
                // Only edges by a merge since they were refused: whether a
                // merge passes depends on the triangles within two edges of
                // it, so the others would be refused again. (Trying every
                // refused edge again took most of the time, for nothing.)
                for (a, b) in std::mem::take(&mut retry) {
                    if st.alive[a as usize] && st.alive[b as usize] && (touched[a as usize] || touched[b as usize]) {
                        push(&mut heap, &st, a, b);
                    }
                }
                touched.iter_mut().for_each(|t| *t = false);
                continue;
            }
            retry.clear();
            if within_tolerance && tris > max_tris && !target.within {
                within_tolerance = false;
                for (fi, t) in st.faces.iter().enumerate() {
                    if st.face_alive[fi] {
                        for k in 0..3 {
                            push(&mut heap, &st, t[k], t[(k + 1) % 3]);
                        }
                    }
                }
                continue;
            }
            break;
        };
        if target.within && tris <= max_tris {
            break;
        }
        if within_tolerance && tris <= max_tris && f64::from_bits(e.cost_bits) > tol2 {
            // Even the average plane error is over the tolerance: nothing cheaper is left.
            heap.clear();
            continue;
        }
        if !within_tolerance && tris <= max_tris {
            break;
        }
        let (mut a, mut b) = (e.a, e.b);
        if !st.alive[a as usize] || !st.alive[b as usize] || st.stamp[a as usize] != e.sa || st.stamp[b as usize] != e.sb {
            continue;
        }
        // b is the vertex that goes away; prefer removing the less constrained one.
        let rank = |v: u32| {
            if locked[v as usize] {
                3
            } else {
                st.material_count(v)
            }
        };
        if rank(b) > rank(a) {
            std::mem::swap(&mut a, &mut b);
        }
        if !st.removable(b, a, locked) {
            retry.push((a, b));
            continue;
        }
        // (The best spot is the same either way round: the sum of the two quadrics,
        // solved around the edge's middle.)
        let best = Vec3::from_array(e.best.map(f32::from_bits));
        // Where the merged vertex may go: the best spot for the planes around
        // it, else where a already is. The best spot can be off the
        // true surface: on an edge rounded by less than a voxel, the planes
        // meet at the sharp corner outside it.
        let spots: &[Vec3] = if rank(a) >= 2 {
            // a is locked or on a border: it must not move.
            &[st.pos[a as usize]]
        } else {
            &[best, st.pos[a as usize]]
        };
        let (mut x, mut fits) = (best, false);
        // On a flat area nothing needs measuring (see `State::flat_merge`): a
        // spot on the plane is tried for the shape alone (and one off it not
        // at all). Asked only once a spot passes for the shape.
        let mut flat = None;
        for &spot in spots {
            if !st.can_collapse(a, b, spot, locked, &mut na, &mut nb) {
                continue;
            }
            if !within_tolerance {
                (x, fits) = (spot, true);
                break;
            }
            let flat = *flat.get_or_insert_with(|| if flat_ok { st.flat_merge(a, b, tol, paint, &mut nf) } else { None });
            if let Some(a_free) = flat {
                let (pa, pb, n) = (st.pos[a as usize], st.pos[b as usize], st.vn[b as usize]);
                let on_plane = spot == pa || (a_free && (spot - pb).dot(n).abs() <= tol * FLAT_MERGE_DEPTH);
                if on_plane {
                    scratch.normal = Vec3::ZERO;
                    (x, fits) = (spot, true);
                    break;
                }
                continue;
            }
            *tries.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            if !st.stays_on_surface(a, b, spot, tol, &na, &nb, &mut scratch, dist) {
                continue;
            }
            (x, fits) = (spot, true);
            break;
        }
        if !fits {
            // Refused for the shape, the shading or the surface: all depend on
            // the triangles around, and may pass once those merged. (Only shape
            // refusals came back before, and a box rounded by a fifth of a cell
            // kept 122 triangles where 12 do.) But not again and again: an
            // edge the full checks refused three times passed a fourth time
            // about once in a hundred or less, and the tries after the first
            // were half of the checks on an engraved ring (a later pass tries
            // it afresh: see `MOST_TRIES`).
            if tries.get(&(a.min(b), a.max(b))).is_some_and(|&n| n >= most_tries) {
                gave_up[a as usize] = true;
                gave_up[b as usize] = true;
                continue;
            }
            retry.push((a, b));
            continue;
        }
        if within_tolerance && st.material_count(b) == 2 && !st.keeps_border(a, b, tol, paint) {
            retry.push((a, b));
            continue;
        }
        // Where colors vary the merged vertex takes the field's color at x (unless
        // it stays where a is), and the colors must still look right.
        let varies = within_tolerance && st.colored && st.colors_vary(a, b);
        let cx = if rank(a) >= 2 || !varies { colors[a as usize] } else { paint(x).c.into() };
        if varies && !st.colors_hold(a, b, x, cx, paint) {
            retry.push((a, b));
            continue;
        }
        let blend = varies && st.material_count(b) == 1;
        if within_tolerance && scratch.normal != Vec3::ZERO {
            st.vn[a as usize] = scratch.normal;
        }
        let merged_sharp = st.sharp0[a as usize] || st.sharp0[b as usize];
        // Keep the attributes of whichever endpoint is closer to the new position.
        let (au, bu) = (a as usize, b as usize);
        if st.pos[bu].distance_squared(x) < st.pos[au].distance_squared(x) {
            normals[au] = normals[bu];
            colors[au] = colors[bu];
            materials[au] = materials[bu];
            st.colors[au] = colors[bu];
        }
        if blend {
            colors[au] = cx;
            st.colors[au] = cx;
        }
        st.pos[au] = x;
        st.vmat.get_mut()[au] = u32::MAX;
        st.q[au] = st.q[au].add(&st.q[bu]);
        let bf = std::mem::take(&mut st.vfaces[bu]);
        for f in bf {
            let t = &mut st.faces[f as usize];
            if t.contains(&a) {
                st.face_alive[f as usize] = false;
                tris -= 1;
                for &v in t.iter() {
                    if v != b {
                        st.vfaces[v as usize].retain(|&g| g != f);
                    }
                }
            } else {
                for v in t.iter_mut() {
                    if *v == b {
                        *v = a;
                    }
                }
                st.vfaces[au].push(f);
            }
        }
        st.alive[bu] = false;
        st.stamp[au] += 1;
        st.stamp[bu] += 1;
        // Where a sharp vertex merged, measure again whether the new spot is sharp.
        if merged_sharp {
            st.sharp0[au] = st.field_sharp(a, &mut scratch, dist);
        }
        // Only edges touching the merged vertex change cost; their old entries are now stale.
        st.neighbors(a, &mut na);
        touched[au] = true;
        for &v in &na {
            push(&mut heap, &st, a, v);
            // Two edges deep: a corner's light takes in the triangles around it.
            if !touched[v as usize] {
                touched[v as usize] = true;
                st.neighbors(v, &mut nb);
                for &w in &nb {
                    touched[w as usize] = true;
                }
            }
        }
    }

    // Compact.
    let mut remap = vec![u32::MAX; nv];
    let mut out = Mesh::default();
    let mut kept = Vec::new();
    for (fi, t) in st.faces.iter().enumerate() {
        if !st.face_alive[fi] {
            continue;
        }
        out.face_materials.push(st.fmat[fi]);
        for &v in t {
            if remap[v as usize] == u32::MAX {
                remap[v as usize] = out.positions.len() as u32;
                kept.push(v);
                out.positions.push(st.pos[v as usize].into());
                out.normals.push(normals[v as usize]);
                out.colors.push(colors[v as usize]);
                out.materials.push(materials[v as usize]);
            }
            out.indices.push(remap[v as usize]);
        }
    }
    let gave_up = kept.iter().map(|&v| gave_up[v as usize]).collect();
    (out, kept, gave_up)
}


