//! Exact meshes of flat-sided shapes joined, overlapped and cut (boxes and
//! outlines pushed straight out, under transforms): the shapes' faces cut
//! against each other with a tree of planes (as csg.js does), in f64. Where
//! the grid misses a thin edge (an arrowhead's, a paper plane's) it comes out
//! toothed; the faces themselves are known exactly.

use glam::{DAffine3, DQuat, DVec3, Vec2, Vec3};

use crate::mesh::{Field, Mesh};
use crate::prim::Prim;
use crate::sdf::Sdf;

/// Most faces going in (the tree's work grows about with their square).
const MOST_FACES: usize = 4000;
/// Most triangles out, when more than the grid's mesh.
const MOST_TRIANGLES: usize = 5000;
/// Most triangles out when a piece is thinner than the grid can follow
/// (a wire mesh of 0.7 cm bars, cells of 12 cm): the grid then goes to cells
/// a few mm across and its mesh, simplified, is no smaller (a fence panel's
/// 61 crossing wires: 19.5k exact triangles, 20k from the grid after 15 s).
const MOST_TRIANGLES_THIN: usize = 60_000;

/// The thinnest box or extruded outline's depth in the shape (world size).
fn thinnest(s: &Sdf, scale: f64) -> f64 {
    match s {
        Sdf::Named { child, .. } | Sdf::Picture { base: child, .. } | Sdf::Slice { child, .. } => thinnest(child, scale),
        Sdf::Transform { s: k, child, .. } => thinnest(child, scale * k.min_element() as f64),
        Sdf::Mirror { child, .. } | Sdf::Repeat { child, .. } | Sdf::RadialRepeat { child, .. } => thinnest(child, scale),
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().map(|c| thinnest(c, scale)).fold(f64::INFINITY, f64::min),
        Sdf::Subtract { base, cut, .. } => thinnest(base, scale).min(thinnest(cut, scale)),
        Sdf::Paint { base, .. } => thinnest(base, scale),
        Sdf::Prim { prim: Prim::Box { half, .. }, .. } => 2.0 * half.min_element() as f64 * scale,
        Sdf::Prim { prim: Prim::Extrude { half_d, .. }, .. } => 2.0 * *half_d as f64 * scale,
        _ => f64::INFINITY,
    }
}

#[derive(Clone, Copy)]
struct Plane {
    n: DVec3,
    w: f64,
}

impl Plane {
    fn flip(&mut self) {
        self.n = -self.n;
        self.w = -self.w;
    }
}

#[derive(Clone)]
struct Poly {
    v: Vec<DVec3>,
    plane: Plane,
    /// How far the face may lie off the true surface (a revolved outline's
    /// ring of flat sides: within the simplifying tolerance, as the grid's
    /// mesh would be); 0 for flat sides and cylinders' prisms.
    slack: f64,
}

impl Poly {
    /// A flat convex face, its corners counter-clockwise seen from outside.
    fn new(v: Vec<DVec3>) -> Option<Poly> {
        // Newell's normal: steady for long thin faces.
        let mut n = DVec3::ZERO;
        for i in 0..v.len() {
            let (a, b) = (v[i], v[(i + 1) % v.len()]);
            n += DVec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
        }
        let l = n.length();
        if !(l > 0.0) || v.len() < 3 {
            return None;
        }
        let n = n / l;
        let c = v.iter().sum::<DVec3>() / v.len() as f64;
        Some(Poly { plane: Plane { n, w: n.dot(c) }, v, slack: 0.0 })
    }

    fn flip(&mut self) {
        self.v.reverse();
        self.plane.flip();
    }
}

const COPLANAR: u8 = 0;
const FRONT: u8 = 1;
const BACK: u8 = 2;

/// `p` cut by `pl` into [coplanar facing the same way, coplanar facing back,
/// in front, behind].
fn split(pl: &Plane, p: Poly, eps: f64, out: &mut [Vec<Poly>; 4]) {
    let mut kind = 0u8;
    let ts: Vec<(f64, u8)> = p
        .v
        .iter()
        .map(|v| {
            let t = pl.n.dot(*v) - pl.w;
            let k = if t < -eps {
                BACK
            } else if t > eps {
                FRONT
            } else {
                COPLANAR
            };
            kind |= k;
            (t, k)
        })
        .collect();
    match kind {
        COPLANAR => {
            let i = if pl.n.dot(p.plane.n) > 0.0 { 0 } else { 1 };
            out[i].push(p);
        }
        FRONT => out[2].push(p),
        BACK => out[3].push(p),
        _ => {
            let n = p.v.len();
            let (mut f, mut b) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
            for i in 0..n {
                let j = (i + 1) % n;
                let ((ti, ki), (tj, kj)) = (ts[i], ts[j]);
                let (vi, vj) = (p.v[i], p.v[j]);
                if ki != BACK {
                    f.push(vi);
                }
                if ki != FRONT {
                    b.push(vi);
                }
                if ki | kj == FRONT | BACK {
                    let t = ti / (ti - tj);
                    let v = vi + (vj - vi) * t;
                    f.push(v);
                    b.push(v);
                }
            }
            if f.len() >= 3 {
                out[2].push(Poly { v: f, plane: p.plane, slack: p.slack });
            }
            if b.len() >= 3 {
                out[3].push(Poly { v: b, plane: p.plane, slack: p.slack });
            }
        }
    }
}

#[derive(Default)]
struct Node {
    plane: Option<Plane>,
    front: Option<Box<Node>>,
    back: Option<Box<Node>>,
    polys: Vec<Poly>,
}

impl Node {
    fn new(polys: Vec<Poly>, eps: f64) -> Node {
        let mut n = Node::default();
        n.build(polys, eps);
        n
    }

    fn invert(&mut self) {
        for p in &mut self.polys {
            p.flip();
        }
        if let Some(pl) = &mut self.plane {
            pl.flip();
        }
        if let Some(f) = &mut self.front {
            f.invert();
        }
        if let Some(b) = &mut self.back {
            b.invert();
        }
        std::mem::swap(&mut self.front, &mut self.back);
    }

    /// The parts of `polys` outside this solid.
    fn clip_polys(&self, polys: Vec<Poly>, eps: f64) -> Vec<Poly> {
        let Some(pl) = self.plane else { return polys };
        let mut o: [Vec<Poly>; 4] = Default::default();
        for p in polys {
            split(&pl, p, eps, &mut o);
        }
        let [cf, cb, mut f, mut b] = o;
        f.extend(cf);
        b.extend(cb);
        let mut f = match &self.front {
            Some(n) => n.clip_polys(f, eps),
            None => f,
        };
        if let Some(n) = &self.back {
            f.extend(n.clip_polys(b, eps));
        }
        f
    }

    fn build(&mut self, polys: Vec<Poly>, eps: f64) {
        if polys.is_empty() {
            return;
        }
        let pl = *self.plane.get_or_insert(polys[0].plane);
        let mut o: [Vec<Poly>; 4] = Default::default();
        for p in polys {
            split(&pl, p, eps, &mut o);
        }
        let [cf, cb, f, b] = o;
        self.polys.extend(cf);
        self.polys.extend(cb);
        if !f.is_empty() {
            self.front.get_or_insert_with(Default::default).build(f, eps);
        }
        if !b.is_empty() {
            self.back.get_or_insert_with(Default::default).build(b, eps);
        }
    }
}

/// The six faces of the box from `lo` to `hi` (its own space), placed by `xf`.
fn cuboid(lo: DVec3, hi: DVec3, xf: DAffine3) -> Option<Vec<Poly>> {
    let c = |x: f64, y: f64, z: f64| {
        let pick = |t: f64, l: f64, h: f64| if t < 0.0 { l } else { h };
        DVec3::new(pick(x, lo.x, hi.x), pick(y, lo.y, hi.y), pick(z, lo.z, hi.z))
    };
    let local = [
        [c(1., -1., -1.), c(1., 1., -1.), c(1., 1., 1.), c(1., -1., 1.)],
        [c(-1., -1., -1.), c(-1., -1., 1.), c(-1., 1., 1.), c(-1., 1., -1.)],
        [c(-1., 1., -1.), c(-1., 1., 1.), c(1., 1., 1.), c(1., 1., -1.)],
        [c(-1., -1., -1.), c(1., -1., -1.), c(1., -1., 1.), c(-1., -1., 1.)],
        [c(-1., -1., 1.), c(1., -1., 1.), c(1., 1., 1.), c(-1., 1., 1.)],
        [c(-1., -1., -1.), c(-1., 1., -1.), c(1., 1., -1.), c(1., -1., -1.)],
    ];
    let flip = xf.matrix3.determinant() < 0.0;
    local
        .into_iter()
        .map(|f| {
            let mut v: Vec<DVec3> = f.into_iter().map(|p| xf.transform_point3(p)).collect();
            if flip {
                v.reverse();
            }
            Poly::new(v)
        })
        .collect()
}

/// The half-space `p . n >= off` (local) as a box past all of the shape
/// (`far` each way, world), its one face on the plane, placed by `xf`.
fn half_space(n: DVec3, off: f64, xf: DAffine3, far: f64) -> Option<Vec<Poly>> {
    let l2 = n.length_squared();
    if !(l2 > 0.0) || !off.is_finite() {
        return None;
    }
    let nn = n / l2.sqrt();
    let u = nn.any_orthonormal_vector();
    let v = nn.cross(u);
    let m = xf.matrix3;
    let reach = far / m.x_axis.length().min(m.y_axis.length()).min(m.z_axis.length()).max(1e-12);
    let frame = DAffine3::from_cols(u, v, nn, n * (off / l2));
    cuboid(DVec3::new(-reach, -reach, 0.0), DVec3::splat(reach), xf * frame)
}

/// Pieces joined two by two, then the pairs, and so on: each cut against
/// pieces of about its own size (one by one, the 18th rib of a container
/// is cut against all 17 before it).
fn union_all(mut pieces: Vec<Vec<Poly>>, eps: f64) -> Vec<Poly> {
    while pieces.len() > 1 {
        let mut next = Vec::with_capacity(pieces.len().div_ceil(2));
        let mut it = pieces.into_iter();
        while let Some(a) = it.next() {
            next.push(match it.next() {
                Some(b) => combine(Op::Union, a, b, eps),
                None => a,
            });
        }
        pieces = next;
    }
    pieces.pop().unwrap_or_default()
}

/// The copies a mirror, repeat or ring of copies makes of its child, each
/// as the transform (in the node's own space) that places it; and the box
/// (node space) each copy is cut to before joining, when the child reaches
/// past its own side of a mirror. None when the copies would be cut in a
/// way not followed here (a repeat or ring whose child reaches past its
/// cell), or are too many.
fn copies(s: &Sdf) -> Option<(Vec<DAffine3>, Option<(DVec3, DVec3)>)> {
    let child = crate::bounds::single_child(s)?;
    let b = crate::bounds::bounds(child);
    if b.is_empty() || !b.min.is_finite() || !b.max.is_finite() {
        return None;
    }
    let (lo, hi) = (b.min.as_dvec3(), b.max.as_dvec3());
    let size = (hi - lo).max_element().max(1e-9);
    match s {
        Sdf::Mirror { axes, .. } => {
            // The field reads the child at |p|: what is on the + side of each
            // axis, copied onto the - side.
            let mut cut_lo = lo - DVec3::splat(size);
            let cut_hi = hi + DVec3::splat(size);
            let mut cut = false;
            for i in 0..3 {
                if axes[i] {
                    if hi[i] <= 0.0 {
                        return None;
                    }
                    if lo[i] < -size * 1e-9 {
                        cut = true;
                    }
                    cut_lo[i] = 0.0;
                }
            }
            let mut out = Vec::new();
            for m in 0..8u32 {
                if (0..3).any(|i| m & (1 << i) != 0 && !axes[i]) {
                    continue;
                }
                let d = DVec3::new(
                    if m & 1 != 0 { -1.0 } else { 1.0 },
                    if m & 2 != 0 { -1.0 } else { 1.0 },
                    if m & 4 != 0 { -1.0 } else { 1.0 },
                );
                out.push(DAffine3::from_scale(d));
            }
            Some((out, cut.then_some((cut_lo, cut_hi))))
        }
        Sdf::Repeat { spacing, count, .. } => {
            let mut offs = vec![DVec3::ZERO];
            for i in 0..3 {
                let (n, sp) = (count[i] as f64, spacing[i] as f64);
                if n > 1.0 && sp > 0.0 {
                    // Each copy owns a cell `spacing` wide: the child must
                    // stay inside it (touching its walls is fine).
                    let reach = lo[i].abs().max(hi[i].abs());
                    if reach > sp * 0.5 * (1.0 + 1e-6) {
                        return None;
                    }
                    let half = (n - 1.0) * 0.5;
                    offs = offs
                        .iter()
                        .flat_map(|o| {
                            (0..n as usize).map(move |k| {
                                let mut o = *o;
                                o[i] += sp * (k as f64 - half);
                                o
                            })
                        })
                        .collect();
                }
                if offs.len() > 2000 {
                    return None;
                }
            }
            Some((offs.into_iter().map(DAffine3::from_translation).collect(), None))
        }
        Sdf::RadialRepeat { count, phase, .. } => {
            let n = *count as usize;
            if n < 2 || n > 720 {
                return None;
            }
            // Each copy owns a wedge 360°/count wide around its angle: the
            // child must stay inside it (the box's corners say how far round
            // it reaches; not around the axis itself).
            if lo.x <= 0.0 && hi.x >= 0.0 && lo.z <= 0.0 && hi.z >= 0.0 {
                return None;
            }
            let half = std::f64::consts::PI / n as f64;
            let ph = *phase as f64;
            let wrap = |a: f64| (a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            let spread = [(lo.x, lo.z), (lo.x, hi.z), (hi.x, lo.z), (hi.x, hi.z)].iter().map(|&(x, z)| wrap(z.atan2(x) - ph).abs()).fold(0.0, f64::max);
            if spread > half * (1.0 - 1e-6) {
                return None;
            }
            Some((
                (0..n)
                    .map(|k| {
                        // Turned by k sectors in the atan2(z, x) sense.
                        let (sn, cs) = (k as f64 * 2.0 * half).sin_cos();
                        DAffine3::from_mat3(glam::DMat3::from_cols(DVec3::new(cs, 0.0, sn), DVec3::Y, DVec3::new(-sn, 0.0, cs)))
                    })
                    .collect(),
                None,
            ))
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Op {
    Union,
    Subtract,
    Intersect,
}

/// The box round some faces' corners.
fn poly_box(ps: &[Poly]) -> (DVec3, DVec3) {
    ps.iter().flat_map(|p| &p.v).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
}

fn flipped(mut ps: Vec<Poly>) -> Vec<Poly> {
    for p in &mut ps {
        p.flip();
    }
    ps
}

/// Two solids' faces joined, cut or overlapped (as csg.js does, each side's
/// faces clipped by the other's tree of planes). Faces clear of the other
/// solid's box are left whole: they are wholly outside it (cut by its far
/// planes they only came out in slivers, a bridge of 21 planks one turned
/// the wrong way); solids whose boxes are apart are not cut at all.
fn combine(op: Op, a: Vec<Poly>, b: Vec<Poly>, eps: f64) -> Vec<Poly> {
    let margin = DVec3::splat(eps * 16.0);
    let (alo, ahi) = poly_box(&a);
    let (blo, bhi) = poly_box(&b);
    let (alo, ahi, blo, bhi) = (alo - margin, ahi + margin, blo - margin, bhi + margin);
    let clear = |p: &Poly, lo: DVec3, hi: DVec3| {
        let (plo, phi) = poly_box(std::slice::from_ref(p));
        phi.cmplt(lo).any() || plo.cmpgt(hi).any()
    };
    if ahi.cmplt(blo).any() || alo.cmpgt(bhi).any() {
        return match op {
            Op::Union => a.into_iter().chain(b).collect(),
            Op::Subtract => a,
            Op::Intersect => Vec::new(),
        };
    }
    let ta = Node::new(a.clone(), eps);
    let tb = Node::new(b.clone(), eps);
    let (a_far, a_near): (Vec<Poly>, Vec<Poly>) = a.into_iter().partition(|p| clear(p, blo, bhi));
    let (b_far, b_near): (Vec<Poly>, Vec<Poly>) = b.into_iter().partition(|p| clear(p, alo, ahi));
    // (As csg.js's steps: a tree's planes stay as built, only the faces
    // clipped change; `clip` keeps what is outside the tree's solid, a face
    // lying on one of its faces the same way round counted outside.)
    // A face clear of the other's box is wholly outside it: whole in a join,
    // kept from the base in a cut, gone from an overlap.
    match op {
        Op::Union => {
            // a outside b; b outside a, less where it lies on a's faces.
            let mut out = tb.clip_polys(a_near, eps);
            let b1 = ta.clip_polys(b_near, eps);
            out.extend(flipped(ta.clip_polys(flipped(b1), eps)));
            out.extend(a_far);
            out.extend(b_far);
            out
        }
        Op::Subtract => {
            let mut ta = ta;
            ta.invert();
            let a1 = tb.clip_polys(flipped(a_near), eps);
            let b1 = flipped(ta.clip_polys(b_near, eps));
            let b2 = ta.clip_polys(b1, eps);
            let mut out = flipped(a1);
            out.extend(b2);
            out.extend(a_far);
            out
        }
        Op::Intersect => {
            let (mut ta, mut tb) = (ta, tb);
            ta.invert();
            let b1 = flipped(ta.clip_polys(b_near, eps));
            tb.invert();
            let a1 = tb.clip_polys(flipped(a_near), eps);
            let b2 = ta.clip_polys(b1, eps);
            let mut out = flipped(a1);
            out.extend(flipped(b2));
            out
        }
    }
}

/// The shape's faces (world space), when it is made only of sharp boxes and
/// sharp extruded outlines, joined, overlapped and cut without blending,
/// under transforms and names.
fn faces(s: &Sdf, xf: DAffine3, eps: f64, paint: bool, dev: f64, rdev: f64, phase: f64, far: f64, count: &mut usize) -> Option<Vec<Poly>> {
    let out = match s {
        Sdf::Named { child, .. } | Sdf::Picture { base: child, .. } => faces(child, xf, eps, paint, dev, rdev, phase, far, count)?,
        Sdf::Transform { t, rot, s, child, .. } => {
            let local = DAffine3::from_scale_rotation_translation(s.as_dvec3(), DQuat::from_array(rot.to_array().map(f64::from)), t.as_dvec3());
            faces(child, xf * local, eps, paint, dev, rdev, phase, far, count)?
        }
        Sdf::Union { children, k } | Sdf::Intersect { children, k } if *k == 0.0 && !children.is_empty() => {
            let op = if matches!(s, Sdf::Union { .. }) { Op::Union } else { Op::Intersect };
            let mut acc = faces(&children[0], xf, eps, paint, dev, rdev, phase, far, count)?;
            for c in &children[1..] {
                let b = faces(c, xf, eps, paint, dev, rdev, phase, far, count)?;
                acc = combine(op, acc, b, eps);
            }
            acc
        }
        // Copies (a row of ribs, posts mirrored to four corners): each
        // copy's faces, joined.
        Sdf::Mirror { .. } | Sdf::Repeat { .. } | Sdf::RadialRepeat { .. } => {
            let child = crate::bounds::single_child(s)?;
            let (places, cut) = copies(s)?;
            // A pure move keeps the faces' shape: made once and moved.
            let moves = places.iter().all(|p| p.matrix3 == glam::DMat3::IDENTITY);
            let first = if moves { Some(faces(child, xf, eps, paint, dev, rdev, phase, far, count)?) } else { None };
            let mut pieces = Vec::with_capacity(places.len());
            for p in &places {
                let piece = match &first {
                    Some(f) => {
                        let d = xf.matrix3 * p.translation;
                        if pieces.len() > 0 {
                            *count += f.len();
                            if *count > MOST_FACES {
                                return None;
                            }
                        }
                        f.iter()
                            .map(|q| Poly { v: q.v.iter().map(|v| *v + d).collect(), plane: Plane { n: q.plane.n, w: q.plane.w + q.plane.n.dot(d) }, slack: q.slack })
                            .collect()
                    }
                    None => {
                        let at = xf * *p;
                        let f = faces(child, at, eps, paint, dev, rdev, phase, far, count)?;
                        match cut {
                            Some((lo, hi)) => combine(Op::Intersect, f, cuboid(lo, hi, at)?, eps),
                            None => f,
                        }
                    }
                };
                pieces.push(piece);
            }
            union_all(pieces, eps)
        }
        Sdf::Subtract { base, cut, k } if *k == 0.0 => {
            let a = faces(base, xf, eps, paint, dev, rdev, phase, far, count)?;
            let b = faces(cut, xf, eps, paint, dev, rdev, phase, far, count)?;
            combine(Op::Subtract, a, b, eps)
        }
        // Paint with a sharp edge, its region flat-sided too: the base's faces
        // cut where the region's edge crosses them (the color comes after,
        // from the shape a hair inside each face).
        // (With textures the picture carries the paint: the base's faces.)
        Sdf::Paint { base, .. } if !paint => faces(base, xf, eps, paint, dev, rdev, phase, far, count)?,
        Sdf::Paint { base, region, k, .. } if *k == 0.0 => {
            let a = faces(base, xf, eps, paint, dev, rdev, phase, far, count)?;
            let r = faces(region, xf, eps, paint, dev, rdev, phase, far, count)?;
            let mut tree = Node::new(r, eps);
            let mut out = tree.clip_polys(a.clone(), eps);
            tree.invert();
            out.extend(tree.clip_polys(a, eps));
            out
        }
        // A flat cut (a prism's sides, a slice): the half-space beyond the
        // plane cut away.
        Sdf::Slice { n, off, child } => {
            let a = faces(child, xf, eps, paint, dev, rdev, phase, far, count)?;
            let b = half_space(n.as_dvec3(), *off as f64, xf, far)?;
            *count += b.len();
            combine(Op::Subtract, a, b, eps)
        }
        Sdf::Prim { prim, .. } => {
            let mut slack = 0.0;
            let local: Vec<Vec<DVec3>> = match prim {
                Prim::Box { half, round } if *round == 0.0 => {
                    let h = half.as_dvec3();
                    let c = |x: f64, y: f64, z: f64| DVec3::new(x * h.x, y * h.y, z * h.z);
                    vec![
                        vec![c(1., -1., -1.), c(1., 1., -1.), c(1., 1., 1.), c(1., -1., 1.)],
                        vec![c(-1., -1., -1.), c(-1., -1., 1.), c(-1., 1., 1.), c(-1., 1., -1.)],
                        vec![c(-1., 1., -1.), c(-1., 1., 1.), c(1., 1., 1.), c(1., 1., -1.)],
                        vec![c(-1., -1., -1.), c(1., -1., -1.), c(1., -1., 1.), c(-1., -1., 1.)],
                        vec![c(-1., -1., 1.), c(1., -1., 1.), c(1., 1., 1.), c(-1., 1., 1.)],
                        vec![c(-1., -1., -1.), c(-1., 1., -1.), c(1., 1., -1.), c(1., -1., -1.)],
                    ]
                }
                // A sharp cylinder among flat pieces (a wedge on a post): a prism
                // of as many sides as keep it within `dev` of the round, its
                // corners a hair outside, its sides' middles a hair inside, as
                // much inside it as in the round.
                Prim::Cylinder { r, half_h, round } if *round == 0.0 && dev > 0.0 => {
                    let r = *r as f64;
                    // (`dev` is in the world: here it is smaller by the
                    // largest stretch of the transforms above.)
                    let m = xf.matrix3;
                    let dev = dev / m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length());
                    // As much inside as the round (the volume right: corners
                    // out a third of the bulge, sides' middles in two thirds).
                    let pi = std::f64::consts::PI;
                    let fit = |n: usize| {
                        let rr = r * (2.0 * pi / (n as f64 * (2.0 * pi / n as f64).sin())).sqrt();
                        (rr, (rr - r).max(r - rr * (pi / n as f64).cos()))
                    };
                    let mut n = ((pi / (1.0 - 1.5 * dev / r).clamp(-1.0, 1.0).acos()).ceil() as usize).clamp(24, 720);
                    while n < 720 && fit(n).1 > dev {
                        n += 1;
                    }
                    let rr = fit(n).0;
                    let h = *half_h as f64;
                    let ring: Vec<(f64, f64)> = (0..n).map(|i| {
                        let a = std::f64::consts::TAU * (i as f64 + phase) / n as f64;
                        (rr * a.cos(), rr * a.sin())
                    }).collect();
                    let at = |(x, z): (f64, f64), y: f64| DVec3::new(x, y, z);
                    let mut f = Vec::with_capacity(n + 2);
                    // Seen from +y the ring (x, z) goes clockwise: the top
                    // reversed, the bottom as is.
                    f.push(ring.iter().rev().map(|&q| at(q, h)).collect());
                    f.push(ring.iter().map(|&q| at(q, -h)).collect());
                    for i in 0..n {
                        let j = (i + 1) % n;
                        f.push(vec![at(ring[i], h), at(ring[j], h), at(ring[j], -h), at(ring[i], -h)]);
                    }
                    f
                }
                Prim::Extrude { poly, half_d, round } if *round == 0.0 => {
                    let mut pts = poly.corners()?;
                    let area: f32 = (0..pts.len()).map(|i| pts[i].perp_dot(pts[(i + 1) % pts.len()])).sum();
                    if area < 0.0 {
                        pts.reverse();
                    }
                    let caps = crate::ear_clip(&pts)?;
                    let h = *half_d as f64;
                    let at = |p: Vec2, z: f64| DVec3::new(p.x as f64, p.y as f64, z);
                    let mut f = Vec::new();
                    for &[a, b, c] in &caps {
                        f.push(vec![at(pts[a], h), at(pts[b], h), at(pts[c], h)]);
                        f.push(vec![at(pts[a], -h), at(pts[c], -h), at(pts[b], -h)]);
                    }
                    for i in 0..pts.len() {
                        let j = (i + 1) % pts.len();
                        f.push(vec![at(pts[i], -h), at(pts[j], -h), at(pts[j], h), at(pts[i], h)]);
                    }
                    f
                }
                // A revolved outline: each edge a band of `n` flat sides round
                // the axis, its radii stretched as a cylinder's prism's are.
                Prim::Revolve { poly } if rdev > 0.0 => {
                    let mut pts: Vec<(f64, f64)> = poly.points().iter().map(|p| (p.x.max(0.0) as f64, p.y as f64)).collect();
                    if pts.len() > 200 {
                        return None;
                    }
                    let area: f64 = (0..pts.len()).map(|i| {
                        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                        a.0 * b.1 - b.0 * a.1
                    }).sum();
                    if area < 0.0 {
                        pts.reverse();
                    }
                    let m = xf.matrix3;
                    let dev = rdev / m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length());
                    let r = pts.iter().map(|p| p.0).fold(0.0, f64::max);
                    if !(r > 0.0) {
                        return None;
                    }
                    let pi = std::f64::consts::PI;
                    let fit = |n: usize| {
                        let k = (2.0 * pi / (n as f64 * (2.0 * pi / n as f64).sin())).sqrt();
                        (k, (r * k - r).max(r - r * k * (pi / n as f64).cos()))
                    };
                    let mut n = 32;
                    while n < 720 && fit(n).1 > dev {
                        n += 1;
                    }
                    let k = fit(n).0;
                    slack = rdev;
                    let at = |(pr, py): (f64, f64), a: f64| DVec3::new(pr * k * a.cos(), py, pr * k * a.sin());
                    let mut f = Vec::with_capacity(n * pts.len());
                    for i in 0..pts.len() {
                        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                        if a.0 == 0.0 && b.0 == 0.0 {
                            continue;
                        }
                        // Outward: the outline goes counter-clockwise in (r, y).
                        let (dr, dy) = (b.0 - a.0, b.1 - a.1);
                        for j in 0..n {
                            let (t0, t1) = (std::f64::consts::TAU * (j as f64 + phase) / n as f64, std::f64::consts::TAU * (j as f64 + 1.0 + phase) / n as f64);
                            let mut q = vec![at(a, t0), at(b, t0), at(b, t1), at(a, t1)];
                            q.dedup();
                            if q.len() < 3 {
                                continue;
                            }
                            let mid = 0.5 * (t0 + t1);
                            let want = DVec3::new(dy * mid.cos(), -dr, dy * mid.sin());
                            let got = (q[1] - q[0]).cross(q[2] - q[0]) + if q.len() > 3 { (q[2] - q[0]).cross(q[3] - q[0]) } else { DVec3::ZERO };
                            if got.dot(want) < 0.0 {
                                q.reverse();
                            }
                            f.push(q);
                        }
                    }
                    f
                }
                _ => return None,
            };
            let flip = xf.matrix3.determinant() < 0.0;
            let mut out = Vec::with_capacity(local.len());
            for f in local {
                let mut v: Vec<DVec3> = f.into_iter().map(|p| xf.transform_point3(p)).collect();
                if flip {
                    v.reverse();
                }
                let mut q = Poly::new(v)?;
                q.slack = slack;
                out.push(q);
            }
            *count += out.len();
            out
        }
        _ => return None,
    };
    (*count <= MOST_FACES && out.len() <= MOST_FACES * 4).then_some(out)
}

/// The exact mesh of a flat-sided shape made of several pieces (see `faces`),
/// each side colored as the shape is just inside it (a piece's own color, a
/// cut's the base's), sides of different colors apart (`regions`: as color
/// regions), when it closes up, every face
/// lies on the shape's surface with the shape behind it, and it has no more
/// triangles than `mesh` or than `MOST_TRIANGLES` (the grid's mesh can be
/// wrong where it is simpler: a hidden hollow behind a skin thinner than a
/// cell came out as a hole through). None otherwise.
pub(crate) fn exact(shape: &Sdf, mesh: &Mesh, field: &Field, regions: bool) -> Option<Mesh> {
    // Cylinders' corners turned half a side if the first try does not close
    // up (10 posts on a slab: a corner a hair across a cut's line).
    exact_turned(shape, mesh, field, regions, 0.0).or_else(|| {
        fn round(s: &Sdf) -> bool {
            match s {
                Sdf::Named { child, .. } | Sdf::Transform { child, .. } | Sdf::Picture { base: child, .. } | Sdf::Slice { child, .. } => round(child),
                Sdf::Mirror { child, .. } | Sdf::Repeat { child, .. } | Sdf::RadialRepeat { child, .. } => round(child),
                Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(round),
                Sdf::Subtract { base, cut, .. } => round(base) || round(cut),
                Sdf::Paint { base, region, .. } => round(base) || round(region),
                Sdf::Prim { prim: Prim::Cylinder { .. } | Prim::Revolve { .. }, .. } => true,
                _ => false,
            }
        }
        round(shape).then(|| exact_turned(shape, mesh, field, regions, 0.5)).flatten()
    })
}

fn exact_turned(shape: &Sdf, mesh: &Mesh, field: &Field, regions: bool, phase: f64) -> Option<Mesh> {
    // Only for joined or cut pieces: a single outline is `exact_prism`'s.
    fn joined(s: &Sdf) -> bool {
        match s {
            Sdf::Named { child, .. } | Sdf::Transform { child, .. } | Sdf::Picture { base: child, .. } => joined(child),
            Sdf::Slice { .. } => true,
            Sdf::Union { .. } | Sdf::Intersect { .. } | Sdf::Subtract { .. } | Sdf::Paint { .. } => true,
            // Copies are pieces joined too.
            Sdf::Mirror { .. } | Sdf::Repeat { .. } | Sdf::RadialRepeat { .. } => true,
            _ => false,
        }
    }
    if !joined(shape) {
        return None;
    }
    let b = crate::bounds::bounds(shape);
    let size = (b.max - b.min).length() as f64;
    if !(size > 0.0 && size.is_finite()) {
        return None;
    }
    // Corners closer to a plane than this count as on it (much less and the
    // cutting leaves slivers that do not close up: an axe 3 edges open).
    let eps = size * 1e-7;
    let cell = field.cell_size();
    // (Within a tenth and a quarter of the thinnest piece: a step in from a
    // wire 7 mm thick must not come out its far side.)
    let thin = thinnest(shape, 1.0);
    let tol = (cell * 0.02).min((thin * 0.1) as f32).max(size as f32 * 1e-5);
    let step = (cell * 0.05).min((thin * 0.25) as f32).max(tol * 3.0);
    // Whether it has a flat-sided piece (then cylinders are made as prisms).
    fn flat(s: &Sdf) -> bool {
        match s {
            Sdf::Named { child, .. } | Sdf::Transform { child, .. } | Sdf::Picture { base: child, .. } | Sdf::Slice { child, .. } => flat(child),
            Sdf::Mirror { child, .. } | Sdf::Repeat { child, .. } | Sdf::RadialRepeat { child, .. } => flat(child),
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().any(flat),
            Sdf::Subtract { base, cut, .. } => flat(base) || flat(cut),
            Sdf::Paint { base, region, .. } => flat(base) || flat(region),
            Sdf::Prim { prim: Prim::Box { .. } | Prim::Extrude { .. }, .. } => true,
            _ => false,
        }
    }
    // The cylinders' axes (world directions).
    fn axes(s: &Sdf, xf: DAffine3, out: &mut Vec<DVec3>) {
        match s {
            Sdf::Named { child, .. } | Sdf::Picture { base: child, .. } | Sdf::Slice { child, .. } => axes(child, xf, out),
            Sdf::Transform { t, rot, s, child, .. } => {
                let local = DAffine3::from_scale_rotation_translation(s.as_dvec3(), DQuat::from_array(rot.to_array().map(f64::from)), t.as_dvec3());
                axes(child, xf * local, out)
            }
            Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().for_each(|c| axes(c, xf, out)),
            Sdf::Mirror { child, .. } | Sdf::Repeat { child, .. } | Sdf::RadialRepeat { child, .. } => match copies(s) {
                Some((places, _)) => places.iter().for_each(|p| axes(child, xf * *p, out)),
                None => axes(child, xf, out),
            },
            Sdf::Subtract { base, cut, .. } => {
                axes(base, xf, out);
                axes(cut, xf, out);
            }
            Sdf::Paint { base, region, .. } => {
                axes(base, xf, out);
                axes(region, xf, out);
            }
            Sdf::Prim { prim: Prim::Cylinder { .. } | Prim::Revolve { .. }, .. } => out.push(xf.matrix3.y_axis.normalize_or_zero()),
            _ => {}
        }
    }
    // Cylinders made as prisms this close to round: with a flat piece, or
    // with only cylinders all one way (a stool of a round seat on four legs,
    // a cup, stacked coins: the grid's legs were lumpy, the seat's edge a
    // zigzag). Not round pipes crossing (a tee, an elbow): where their sides
    // meet nearly level the prisms' shading showed a stripe down each pipe
    // and rings where three cross; the grid's is smoother there.
    let one_way = || {
        let mut a = Vec::new();
        axes(shape, DAffine3::IDENTITY, &mut a);
        a.windows(2).all(|w| w[0].dot(w[1]).abs() > 1.0 - 1e-9)
    };
    let dev = if flat(shape) || one_way() { tol as f64 * 0.8 } else { 0.0 };
    // Revolved outlines as rings of flat sides within the simplifying
    // tolerance (a cone roof of 9 rows of shingles: 12 thousand triangles
    // from the grid after 10 s of work, about 2 thousand so).
    let rdev = if dev > 0.0 { (cell * crate::DEFAULT_TOLERANCE) as f64 * 0.8 } else { 0.0 };
    // How far a flat cut's half-space reaches each way (made as a box past
    // all of the shape).
    let far = (b.min.abs().max(b.max.abs()).length() as f64 + size) * 2.0;
    // Deep trees for some shapes: their own stack.
    let polys = std::thread::scope(|sc| std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(sc, || faces(shape, DAffine3::IDENTITY, eps, regions, dev, rdev, phase, far, &mut 0)).ok()?.join().ok()?)?;
    if polys.is_empty() {
        return None;
    }
    // One corner for points closer than this.
    let weld = size * 1e-6;
    let mut verts: Vec<DVec3> = Vec::new();
    let mut grid: std::collections::HashMap<[i64; 3], Vec<u32>> = Default::default();
    let key = |p: DVec3| (p / (weld * 4.0)).floor().as_i64vec3().to_array();
    let mut index = |p: DVec3, verts: &mut Vec<DVec3>| -> u32 {
        let k = key(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(l) = grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]) {
                        for &i in l {
                            if verts[i as usize].distance(p) <= weld {
                                return i;
                            }
                        }
                    }
                }
            }
        }
        verts.push(p);
        let i = verts.len() as u32 - 1;
        grid.entry(k).or_default().push(i);
        i
    };
    let mut loops: Vec<(Vec<u32>, DVec3)> = Vec::new();
    let mut loop_slack: Vec<f64> = Vec::new();
    for p in &polys {
        let mut l: Vec<u32> = p.v.iter().map(|&v| index(v, &mut verts)).collect();
        l.dedup();
        while l.len() > 1 && l.first() == l.last() {
            l.pop();
        }
        if l.len() >= 3 {
            loops.push((l, p.plane.n));
            loop_slack.push(p.slack);
        }
    }
    // Corners of one face lying on the edge of another (where one face was
    // cut and its neighbour not): put into that edge, so the faces meet.
    let on = weld * 4.0;
    // Corners in buckets, so each edge looks only at those near it.
    let bucket = (size / 128.0).max(on * 4.0);
    let bkey = |p: DVec3| (p / bucket).floor().as_i64vec3();
    let mut buckets: std::collections::HashMap<glam::I64Vec3, Vec<u32>> = Default::default();
    for (i, &v) in verts.iter().enumerate() {
        buckets.entry(bkey(v)).or_default().push(i as u32);
    }
    let mut near: Vec<u32> = Vec::new();
    for (l, _) in &mut loops {
        let mut out = Vec::with_capacity(l.len());
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            out.push(a);
            let (pa, pb) = (verts[a as usize], verts[b as usize]);
            let d = pb - pa;
            let dd = d.length_squared();
            if dd == 0.0 {
                continue;
            }
            let (lo, hi) = (pa.min(pb) - DVec3::splat(on), pa.max(pb) + DVec3::splat(on));
            let mut mid: Vec<(f64, u32)> = Vec::new();
            let (blo, bhi) = (bkey(lo), bkey(hi));
            let span = (bhi - blo + glam::I64Vec3::ONE).as_dvec3();
            near.clear();
            if span.x * span.y * span.z < verts.len() as f64 * 0.25 {
                for x in blo.x..=bhi.x {
                    for y in blo.y..=bhi.y {
                        for z in blo.z..=bhi.z {
                            if let Some(b) = buckets.get(&glam::I64Vec3::new(x, y, z)) {
                                near.extend_from_slice(b);
                            }
                        }
                    }
                }
            } else {
                near.extend(0..verts.len() as u32);
            }
            for &vi in &near {
                let v = verts[vi as usize];
                if vi == a || vi == b || v.cmplt(lo).any() || v.cmpgt(hi).any() {
                    continue;
                }
                let t = (v - pa).dot(d) / dd;
                if t > 0.0 && t < 1.0 && (pa + d * t).distance(v) <= on {
                    mid.push((t, vi));
                }
            }
            mid.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            out.extend(mid.into_iter().map(|x| x.1));
        }
        *l = out;
    }
    // Each face cut into triangles (in its own plane). Slivers the cutting
    // left with no area (corners on one line) are left out: their edges come
    // in pairs, each way once.
    let flat = size * size * 1e-12;
    let area = |l: &[u32]| -> f64 {
        let o = verts[l[0] as usize];
        (1..l.len() - 1).map(|i| (verts[l[i] as usize] - o).cross(verts[l[i + 1] as usize] - o)).sum::<DVec3>().length() * 0.5
    };
    // A spike (out to a corner and straight back) left by the cutting: gone.
    for (l, _) in &mut loops {
        let mut i = 0;
        while l.len() >= 3 && i < l.len() {
            let n = l.len();
            if l[(i + n - 1) % n] == l[(i + 1) % n] {
                let (a, b) = (i, (i + 1) % n);
                l.remove(a.max(b));
                l.remove(a.min(b));
                i = 0;
            } else if l[i] == l[(i + 1) % n] {
                l.remove(i);
                i = 0;
            } else {
                i += 1;
            }
        }
    }
    let keep: Vec<bool> = loops.iter().map(|(l, _)| l.len() >= 3 && area(l) > flat).collect();
    let (mut k1, mut k2) = (keep.iter(), keep.iter());
    loops.retain(|_| *k1.next().unwrap_or(&false));
    loop_slack.retain(|_| *k2.next().unwrap_or(&false));
    let tri_loop = |l: &[u32], n: DVec3| -> Option<Vec<[u32; 3]>> {
        let u = n.any_orthonormal_vector();
        let v = n.cross(u);
        let o = verts[l[0] as usize];
        let pts: Vec<Vec2> = l
            .iter()
            .map(|&i| {
                let d = verts[i as usize] - o;
                Vec2::new(d.dot(u) as f32, d.dot(v) as f32)
            })
            .collect();
        let mut out = Vec::new();
        for [a, b, c] in crate::ear_clip(&pts)? {
            let t = [l[a], l[b], l[c]];
            let [pa, pb, pc] = t.map(|i| verts[i as usize]);
            let m = (pb - pa).cross(pc - pa);
            if m.length() * 0.5 <= flat {
                continue;
            }
            if m.dot(n) <= 0.0 {
                return None;
            }
            out.push(t);
        }
        Some(out)
    };
    // The pieces of each flat side the cutting left, joined again into the
    // side's outline (a bar of 20 boxes joined end to end: 316 triangles
    // -> 12): the edges between pieces cancel, the rest go round. Kept in
    // pieces when that is not one or more plain outlines (a hole, or two
    // outlines meeting at a corner).
    // Each piece's color and material: the shape's, a hair inside it.
    let inside: Vec<Vec3> = loops
        .iter()
        .map(|(l, n)| (l.iter().map(|&i| verts[i as usize]).sum::<DVec3>() / l.len() as f64).as_vec3() - n.as_vec3() * step)
        .collect();
    let mut looks: Vec<([f32; 3], u32)> = Vec::new();
    let look: Vec<usize> = field
        .sample_whole(&inside)
        .into_iter()
        .map(|s| {
            let c = s.c.to_array();
            match looks.iter().position(|&(k, m)| m == s.m && crate::simplify::same_color(k, c)) {
                Some(i) => i,
                None => {
                    looks.push((c, s.m));
                    looks.len() - 1
                }
            }
        })
        .collect();
    let mut groups: Vec<(DVec3, f64, usize, Vec<usize>, f64)> = Vec::new();
    for (i, (l, n)) in loops.iter().enumerate() {
        let w = n.dot(verts[l[0] as usize]);
        match groups.iter_mut().find(|g| g.2 == look[i] && g.4 == loop_slack[i] && g.0.dot(*n) > 1.0 - 1e-9 && (g.1 - w).abs() < weld * 4.0) {
            Some(g) => g.3.push(i),
            None => groups.push((*n, w, look[i], vec![i], loop_slack[i])),
        }
    }
    let mut sides: Vec<(Vec<u32>, DVec3)> = Vec::new();
    let mut side_look: Vec<usize> = Vec::new();
    let mut side_slack: Vec<f64> = Vec::new();
    for (n, _, lk, members, sl) in &groups {
        let before = sides.len();
        let joined = (members.len() > 1)
            .then(|| {
                let mut dir: std::collections::BTreeSet<(u32, u32)> = Default::default();
                for &m in members {
                    let l = &loops[m].0;
                    for i in 0..l.len() {
                        dir.insert((l[i], l[(i + 1) % l.len()]));
                    }
                }
                let mut next: std::collections::BTreeMap<u32, u32> = Default::default();
                for &(a, b) in &dir {
                    if !dir.contains(&(b, a)) && next.insert(a, b).is_some() {
                        return None;
                    }
                }
                let (mut outers, mut holes) = (Vec::new(), Vec::new());
                while let Some(&first) = next.keys().next() {
                    let mut l = vec![first];
                    let mut at = next.remove(&first)?;
                    while at != first {
                        l.push(at);
                        at = next.remove(&at)?;
                    }
                    // A hole goes round the other way.
                    let o = verts[l[0] as usize];
                    let turn: DVec3 = (1..l.len() - 1).map(|i| (verts[l[i] as usize] - o).cross(verts[l[i + 1] as usize] - o)).sum();
                    if l.len() < 3 || turn.length() * 0.5 <= flat {
                        return None;
                    }
                    if turn.dot(*n) > 0.0 {
                        outers.push(l);
                    } else {
                        holes.push(l);
                    }
                }
                // Each hole joined to the outline round it by a cut there and
                // back (a frame's face), from its corner farthest one way to
                // the nearest corner it sees.
                let u = n.any_orthonormal_vector();
                let v = n.cross(u);
                let at2 = |i: u32| glam::DVec2::new(verts[i as usize].dot(u), verts[i as usize].dot(v));
                let inside = |l: &[u32], p: glam::DVec2| {
                    let mut c = false;
                    for i in 0..l.len() {
                        let (a, b) = (at2(l[i]), at2(l[(i + 1) % l.len()]));
                        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                            c = !c;
                        }
                    }
                    c
                };
                let cross = |p: glam::DVec2, q: glam::DVec2, a: glam::DVec2, b: glam::DVec2| {
                    let d = |x: glam::DVec2, y: glam::DVec2, z: glam::DVec2| (y - x).perp_dot(z - x);
                    d(p, q, a) * d(p, q, b) < 0.0 && d(a, b, p) * d(a, b, q) < 0.0
                };
                holes.sort_by(|a, b| {
                    let m = |l: &Vec<u32>| l.iter().map(|&i| at2(i).x).fold(f64::MIN, f64::max);
                    m(b).total_cmp(&m(a))
                });
                for (k, h) in holes.iter().enumerate() {
                    let hi = (0..h.len()).max_by(|&a, &b| at2(h[a]).x.total_cmp(&at2(h[b]).x))?;
                    let hp = at2(h[hi]);
                    let oi = outers.iter().position(|o| inside(o, hp))?;
                    let o = &outers[oi];
                    let mut cand: Vec<usize> = (0..o.len()).collect();
                    cand.sort_by(|&a, &b| at2(o[a]).distance_squared(hp).total_cmp(&at2(o[b]).distance_squared(hp)));
                    let edges_of = |l: &Vec<u32>| (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])).collect::<Vec<_>>();
                    let mut all: Vec<(u32, u32)> = edges_of(o);
                    for h2 in &holes[k..] {
                        all.extend(edges_of(h2));
                    }
                    // Into the corner's opening toward the hole (a corner
                    // already joined to a hole is in the outline twice: the
                    // wrong one crosses it, 4 columns on a slab), and out of
                    // the hole's corner into the open (not along its edge:
                    // 10 columns, a cut through the next corner).
                    let opening = |o: &[u32], c: usize, to: glam::DVec2, clear: f64| {
                        let m = o.len();
                        let p = at2(o[c]);
                        let (e1, e2, d) = (at2(o[(c + 1) % m]) - p, at2(o[(c + m - 1) % m]) - p, to - p);
                        // (Clear of each edge: one along an edge to a hair is
                        // through the corner after, one at a sliver's angle
                        // left the sliver unmatched, 10 columns.)
                        let hair = |e: glam::DVec2| clear * e.length() * d.length();
                        if e1.perp_dot(e2) >= 0.0 {
                            e1.perp_dot(d) > hair(e1) && d.perp_dot(e2) > hair(e2)
                        } else {
                            !(e2.perp_dot(d) >= -hair(e2) && d.perp_dot(e1) >= -hair(e1))
                        }
                    };
                    let ok = |c: usize, clear: f64| {
                        let op = at2(o[c]);
                        // (Nor through a corner on the way: holes in a row.)
                        let through = |q: glam::DVec2| {
                            let d = op - hp;
                            let t = (q - hp).dot(d) / d.length_squared();
                            t > 0.0 && t < 1.0 && (q - hp).perp_dot(d).abs() <= 1e-7 * d.length_squared()
                        };
                        opening(o, c, hp, clear) && opening(h, hi, op, clear)
                            && all.iter().all(|&(a, _)| a == o[c] || a == h[hi] || !through(at2(a)))
                            && all.iter().all(|&(a, b)| a == o[c] || b == o[c] || a == h[hi] || b == h[hi] || !cross(hp, op, at2(a), at2(b)))
                            && holes[k..].iter().all(|h2| !inside(h2, (hp + op) * 0.5))
                    };
                    // Half a degree clear of the edges if it can be.
                    let seen = cand.iter().copied().find(|&c| ok(c, 1e-2)).or_else(|| cand.iter().copied().find(|&c| ok(c, 1e-7)))?;
                    let mut l: Vec<u32> = o[..=seen].to_vec();
                    l.extend(h[hi..].iter().chain(&h[..=hi]));
                    l.extend(&o[seen..]);
                    outers[oi] = l;
                }
                Some(outers.into_iter().map(|l| (l, *n)).collect::<Vec<_>>())
            })
            .flatten();
        match joined {
            Some(l) => sides.extend(l),
            None => sides.extend(members.iter().map(|&m| loops[m].clone())),
        }
        side_look.resize(side_look.len() + sides.len() - before, *lk);
        side_slack.resize(side_look.len(), *sl);
    }
    // A corner on a straight edge between two sides only (where pieces met,
    // now joined): left out of both.
    let straight = |a: u32, v: u32, b: u32| {
        let (pa, pv, pb) = (verts[a as usize], verts[v as usize], verts[b as usize]);
        let d = pb - pa;
        let t = (pv - pa).dot(d) / d.length_squared();
        t > 0.0 && t < 1.0 && (pa + d * t).distance(pv) <= on
    };
    let mut uses: std::collections::HashMap<u32, (u32, bool)> = Default::default();
    for (l, _) in &sides {
        for i in 0..l.len() {
            let n = l.len();
            let e = uses.entry(l[i]).or_insert((0, true));
            e.0 += 1;
            e.1 &= straight(l[(i + n - 1) % n], l[i], l[(i + 1) % n]);
        }
    }
    for (l, _) in &mut sides {
        l.retain(|v| !matches!(uses.get(v), Some(&(2, true))));
    }
    let mut idx: Vec<u32> = Vec::new();
    let mut tri_look: Vec<usize> = Vec::new();
    let mut tri_slack: Vec<f32> = Vec::new();
    for (((l, n), &lk), &sl) in sides.iter().zip(&side_look).zip(&side_slack) {
        if l.len() < 3 {
            return None;
        }
        let t = tri_loop(l, *n)?;
        tri_look.resize(tri_look.len() + t.len(), lk);
        tri_slack.resize(tri_look.len(), sl as f32);
        idx.extend(t.into_iter().flatten());
    }
    // Closed, and each edge between two faces only (not two boxes meeting
    // along an edge: four faces there): every edge once each way.
    let mut edges: std::collections::HashMap<(u32, u32), u32> = Default::default();
    for t in idx.chunks_exact(3) {
        for i in 0..3 {
            *edges.entry((t[i], t[(i + 1) % 3])).or_default() += 1;
        }
    }
    if edges.iter().any(|(&(a, b), &c)| c != 1 || edges.get(&(b, a)) != Some(&1)) {
        return None;
    }
    let new_nt = idx.len() / 3;
    let most = if thin < cell as f64 * 1.5 { MOST_TRIANGLES_THIN } else { MOST_TRIANGLES };
    if new_nt > mesh.triangle_count().max(most) {
        return None;
    }
    // On the shape's surface, with the shape behind each face: a hair out
    // from each face's middle is outside, a hair in is inside, both no
    // farther than that from the surface. (Not at the face itself: on a face
    // level with an outline's edge the outline's inside test can tip either
    // way, 3 cm off on a mirrored L's top.)
    let mid_dir: Vec<(Vec3, Vec3)> = idx
        .chunks_exact(3)
        .map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| verts[i as usize]);
            (((a + b + c) / 3.0).as_vec3(), (b - a).cross(c - a).normalize_or_zero().as_vec3())
        })
        .collect();
    // In a narrow crack (a cylinder touching a box's side along a line: the
    // gap there thinner than a step) the point out is in the other part:
    // such faces tried again closer, down to a sixteenth of a step. There a
    // face of a round part's prism, up to `dev` inside or outside the round,
    // may stay in or out at every step: closer, the face's middle within
    // `tol` of the surface and the shape deeper in and shallower out, or the
    // point a step in in, is enough (a face the wrong way round, or inside
    // the shape, is neither).
    let slack = tri_slack.iter().fold(0.0f32, |a, &b| a.max(b));
    let mut left: Vec<usize> = (0..new_nt).collect();
    let mut in_at_step = vec![false; new_nt];
    let mut s_at = step;
    for _ in 0..5 {
        let pts: Vec<Vec3> = left.iter().flat_map(|&i| [mid_dir[i].0 + mid_dir[i].1 * s_at, mid_dir[i].0 - mid_dir[i].1 * s_at, mid_dir[i].0]).collect();
        let mut d = vec![0.0f32; pts.len()];
        field.eval_whole(&pts, &mut d);
        let mut next = Vec::new();
        for (&i, k) in left.iter().zip(d.chunks_exact(3)) {
            if s_at == step {
                in_at_step[i] = k[1] < 0.0 && k[1] >= -(s_at + tol);
            }
            let along = s_at < step && k[2].abs() <= tol && ((k[0] > k[2] && k[1] < k[2]) || in_at_step[i]);
            // With a revolved outline's rings of sides (each face of them,
            // and of what was cut where they meet, up to their slack off the
            // true shape): near the surface, the shape deeper in and
            // shallower out.
            let loose = slack > 0.0 && k[2].abs() <= slack + tol && k[0] > k[2] && k[1] < k[2];
            if !along && !loose && !(k[0] > 0.0 && k[0] <= s_at + tol && k[1] < 0.0 && k[1] >= -(s_at + tol)) {
                // Only where the point in is in, the one out at most a step in.
                if s_at == step && !(k[1] < 0.0 && k[0] >= -(s_at + tol)) {
                    return None;
                }
                next.push(i);
            }
        }
        left = next;
        if left.is_empty() {
            break;
        }
        s_at *= 0.5;
    }
    if !left.is_empty() {
        return None;
    }
    // Only the corners in use, each with the look of a side it is on (on a
    // border between colors export takes each side's own).
    let mut new = vec![u32::MAX; verts.len()];
    let mut used = Vec::new();
    let mut vlook = Vec::new();
    for (k, i) in idx.iter_mut().enumerate() {
        if new[*i as usize] == u32::MAX {
            new[*i as usize] = used.len() as u32;
            used.push(verts[*i as usize]);
            vlook.push(tri_look[k / 3]);
        }
        *i = new[*i as usize];
    }
    let nv = used.len();
    // Color regions: one per color (only when there are several).
    let colors: Vec<[f32; 3]> = {
        let mut c: Vec<[f32; 3]> = Vec::new();
        for &(k, _) in &looks {
            if !c.iter().any(|&x| crate::simplify::same_color(x, k)) {
                c.push(k);
            }
        }
        c
    };
    let region = |lk: usize| colors.iter().position(|&x| crate::simplify::same_color(x, looks[lk].0)).unwrap_or(0) as u32;
    Some(Mesh {
        positions: used.iter().map(|p| p.as_vec3().to_array()).collect(),
        normals: vec![[0.0, 1.0, 0.0]; nv],
        colors: vlook.iter().map(|&l| looks[l].0).collect(),
        materials: vlook.iter().map(|&l| looks[l].1).collect(),
        indices: idx,
        face_materials: tri_look.iter().map(|&l| looks[l].1).collect(),
        face_regions: if regions && colors.len() > 1 { tri_look.iter().map(|&l| region(l)).collect() } else { Vec::new() },
    })
}
