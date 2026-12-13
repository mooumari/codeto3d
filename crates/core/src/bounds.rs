//! Conservative axis-aligned bounds of an SDF tree.

use glam::Vec3;

use crate::prim::Prim;
use crate::sdf::Sdf;

#[derive(Clone, Copy, Debug)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb { min: Vec3::splat(f32::INFINITY), max: Vec3::splat(f32::NEG_INFINITY) };

    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }
    pub fn centered(half: Vec3) -> Self {
        Self { min: -half, max: half }
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y || self.min.z > self.max.z
    }
    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    pub fn intersect(&self, o: &Aabb) -> Aabb {
        Aabb { min: self.min.max(o.min), max: self.max.min(o.max) }
    }
    pub fn expand(&self, r: f32) -> Aabb {
        if self.is_empty() { *self } else { Aabb { min: self.min - r, max: self.max + r } }
    }
    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
    pub fn corners(&self) -> [Vec3; 8] {
        let (a, b) = (self.min, self.max);
        [
            Vec3::new(a.x, a.y, a.z),
            Vec3::new(b.x, a.y, a.z),
            Vec3::new(a.x, b.y, a.z),
            Vec3::new(b.x, b.y, a.z),
            Vec3::new(a.x, a.y, b.z),
            Vec3::new(b.x, a.y, b.z),
            Vec3::new(a.x, b.y, b.z),
            Vec3::new(b.x, b.y, b.z),
        ]
    }
    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Aabb {
        points.into_iter().fold(Aabb::EMPTY, |b, p| Aabb { min: b.min.min(p), max: b.max.max(p) })
    }
}

pub fn bounds(sdf: &Sdf) -> Aabb {
    match sdf {
        Sdf::Empty => Aabb::EMPTY,
        Sdf::Prim { prim, .. } => prim_bounds(prim),
        Sdf::Union { children, k } => {
            let reach = k * 0.25;
            let st = children.iter().map(|c| stretch(c, reach)).fold(1.0, f32::max);
            children.iter().fold(Aabb::EMPTY, |acc, c| acc.union(&bounds(c))).expand(reach * st)
        }
        Sdf::Intersect { children, .. } => {
            let mut it = children.iter();
            match it.next() {
                Some(first) => it.fold(bounds(first), |acc, c| acc.intersect(&bounds(c))),
                None => Aabb::EMPTY,
            }
        }
        Sdf::Subtract { base, .. } => bounds(base),
        _ => {
            let child = single_child(sdf).expect("remaining variants have one child");
            map_up(sdf, bounds(child))
        }
    }
}

/// How much a field can understate true distance out to `reach` (in field units)
/// from its surface: where the field reads `reach`, the true surface may lie up to
/// `stretch * reach` away. 1 for exact fields. Non-uniform scale multiplies it by
/// largest / smallest scale (exactly). The ellipsoid's field is nearly exact close
/// to its surface and drifts toward its axis ratio farther out, so its factor grows
/// with `reach` relative to its smallest radius (a heuristic; meshing still grows
/// its grid if the surface reaches past the bounds). Bounds that grow a child's box
/// by a distance (round, displace, smooth union) multiply by it.
pub fn stretch(sdf: &Sdf, reach: f32) -> f32 {
    match sdf {
        Sdf::Empty => 1.0,
        Sdf::Prim { prim: Prim::Ellipsoid { radii }, .. } => {
            let ratio = radii.max_element() / radii.min_element();
            1.0 + (ratio - 1.0) * (reach / radii.min_element()).min(1.0)
        }
        Sdf::Prim { .. } => 1.0,
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => {
            children.iter().map(|c| stretch(c, reach)).fold(1.0, f32::max)
        }
        Sdf::Subtract { base, cut, .. } => stretch(base, reach).max(stretch(cut, reach)),
        Sdf::Transform { s, child, .. } => {
            let s = s.abs();
            let f = s.max_element() / s.min_element();
            // The child sees distances divided by its smallest scale.
            f * stretch(child, reach / s.min_element())
        }
        Sdf::Warp { warp, child } => warp.stretch(|r| stretch(child, r), reach),
        _ => stretch(single_child(sdf).expect("remaining variants have one child"), reach),
    }
}

/// How much a field can overstate true distance (its Lipschitz bound): stepping
/// along a ray by `d / lipschitz` never jumps past the surface. 1 for exact fields;
/// twist, bend and displace raise it. Used by the sphere tracer.
pub fn lipschitz(sdf: &Sdf) -> f32 {
    match sdf {
        Sdf::Empty | Sdf::Prim { .. } => 1.0,
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().map(lipschitz).fold(1.0, f32::max),
        Sdf::Subtract { base, cut, .. } => lipschitz(base).max(lipschitz(cut)),
        Sdf::Twist { k, child } => {
            let b = bounds(child);
            let r = if b.is_empty() { 0.0 } else { b.corners().iter().map(|c| (c.x * c.x + c.z * c.z).sqrt()).fold(0.0, f32::max) };
            (1.0 + (k * r).powi(2)).sqrt() * lipschitz(child)
        }
        Sdf::Lift { map, child } => map.stretch() * lipschitz(child),
        Sdf::Warp { warp, child } => warp.lipschitz(lipschitz(child)),
        Sdf::Bend { k, child } => {
            // The bend turns points in the XY plane only.
            let b = bounds(child);
            let r = if b.is_empty() { 0.0 } else { b.corners().iter().map(|c| c.truncate().length()).fold(0.0, f32::max) };
            (1.0 + (k * r).powi(2)).sqrt() * lipschitz(child)
        }
        // Gradient noise changes by at most about 2.5 per unit.
        Sdf::Displace { amp, freq, child, .. } => lipschitz(child) + amp.abs() * freq * 2.5,
        // Across the shell and along it: two distances joined at the rounded edge.
        Sdf::Band { child, .. } => (lipschitz(child).powi(2) + 1.0).sqrt(),
        _ => lipschitz(single_child(sdf).expect("remaining variants have one child")),
    }
}

/// Where `lipschitz` is more than 1, piece by piece: the boxes of the parts
/// whose fields change faster than true distance, each with its own bound
/// (outside all of them the bound is 1). A union's field is its nearest
/// child's, so one strongly displaced rock only slows rays near that rock.
pub fn lipschitz_regions(sdf: &Sdf) -> Vec<(Aabb, f32)> {
    let mut out = Vec::new();
    collect_lipschitz(sdf, &mut out);
    out
}

fn collect_lipschitz(sdf: &Sdf, out: &mut Vec<(Aabb, f32)>) {
    let l = lipschitz(sdf);
    if l <= 1.0 + 1e-4 {
        return;
    }
    match sdf {
        Sdf::Named { child, .. } => collect_lipschitz(child, out),
        Sdf::Union { children, k } => {
            // A smooth blend reaches a little past its children's surfaces
            // (as `bounds` grows the union's box).
            let reach = k * 0.25;
            let st = children.iter().map(|c| stretch(c, reach)).fold(1.0, f32::max);
            let start = out.len();
            for c in children {
                collect_lipschitz(c, out);
            }
            for r in &mut out[start..] {
                r.0 = r.0.expand(reach * st);
            }
        }
        Sdf::Transform { .. } => {
            let child = single_child(sdf).expect("a transform has a child");
            let start = out.len();
            collect_lipschitz(child, out);
            for r in &mut out[start..] {
                r.0 = map_up(sdf, r.0);
            }
        }
        _ => out.push((bounds(sdf), l)),
    }
}

pub(crate) fn single_child(sdf: &Sdf) -> Option<&Sdf> {
    match sdf {
        Sdf::Named { child, .. }
        | Sdf::Transform { child, .. }
        | Sdf::Mirror { child, .. }
        | Sdf::Repeat { child, .. }
        | Sdf::RadialRepeat { child, .. }
        | Sdf::Slice { child, .. }
        | Sdf::Twist { child, .. }
        | Sdf::Bend { child, .. }
        | Sdf::Lift { child, .. }
        | Sdf::Warp { child, .. }
        | Sdf::Round { child, .. }
        | Sdf::Shell { child, .. }
        | Sdf::Displace { child, .. }
        | Sdf::Band { child, .. } => Some(child),
        // Paint never changes the shape: only the base counts.
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => Some(base),
        _ => None,
    }
}

/// Maps a box in a single-child node's child space to the node's own space.
fn map_up(sdf: &Sdf, b: Aabb) -> Aabb {
    if b.is_empty() {
        return b;
    }
    match sdf {
        Sdf::Transform { t, rot, s, .. } => Aabb::from_points(b.corners().iter().map(|c| *rot * (*c * *s) + *t)),
        Sdf::Mirror { axes, .. } => {
            let mut out = b;
            for i in 0..3 {
                if axes[i] {
                    let m = b.min[i].abs().max(b.max[i].abs());
                    out.min[i] = -m;
                    out.max[i] = m;
                }
            }
            out
        }
        Sdf::Repeat { spacing, count, .. } => {
            let ext = *spacing * (*count - Vec3::ONE).max(Vec3::ZERO) * 0.5;
            Aabb::new(b.min - ext, b.max + ext)
        }
        // Both sweep the child around the Y axis.
        Sdf::Twist { .. } | Sdf::RadialRepeat { .. } => {
            let r = b.corners().iter().map(|c| (c.x * c.x + c.z * c.z).sqrt()).fold(0.0, f32::max);
            Aabb::new(Vec3::new(-r, b.min.y, -r), Vec3::new(r, b.max.y, r))
        }
        Sdf::Slice { n, off, .. } => clip_box(b, *n, *off),
        // A bend turns each point around the Z axis (by an angle that depends on
        // its x), so its distance from that axis and its z stay the same.
        Sdf::Lift { map, .. } => map.lifted_bounds(b),
        Sdf::Warp { warp, child } => warp.forward_box(b, |r| stretch(child, r)),
        Sdf::Bend { .. } => {
            let r = b.corners().iter().map(|c| c.truncate().length()).fold(0.0, f32::max);
            Aabb::new(Vec3::new(-r, -r, b.min.z), Vec3::new(r, r, b.max.z))
        }
        Sdf::Round { r, child } => b.expand(*r * stretch(child, *r)),
        // The noise peaks slightly above 1 (measured 1.0092).
        Sdf::Displace { amp, child, .. } => {
            let reach = amp.abs() * 1.05;
            b.expand(reach * stretch(child, reach))
        }
        Sdf::Named { .. } | Sdf::Shell { .. } | Sdf::Paint { .. } | Sdf::Picture { .. } => b,
        // Within its gap and thickness off the child's surface.
        Sdf::Band { band, child } => {
            let reach = band.gap.max(0.0) + band.thickness;
            b.expand(reach * stretch(child, reach))
        }
        _ => unreachable!("not a single-child node"),
    }
}

/// The bounds of the part of box `b` where dot(p, n) <= off.
fn clip_box(b: Aabb, n: Vec3, off: f32) -> Aabb {
    let c = b.corners();
    let side: Vec<f32> = c.iter().map(|p| p.dot(n) - off).collect();
    if side.iter().all(|&s| s <= 0.0) {
        return b;
    }
    // The kept corners, plus where the box edges cross the plane.
    let mut pts: Vec<Vec3> = (0..8).filter(|&i| side[i] <= 0.0).map(|i| c[i]).collect();
    for i in 0..8 {
        for bit in [1, 2, 4] {
            let j = i | bit;
            if j != i && (side[i] <= 0.0) != (side[j] <= 0.0) {
                let t = side[i] / (side[i] - side[j]);
                pts.push(c[i].lerp(c[j], t));
            }
        }
    }
    // Rounding in the crossing points must not cut the kept part.
    let clipped = Aabb::from_points(pts);
    let e = 1e-5 * (b.size().max_element() + 1.0);
    clipped.expand(e).intersect(&b)
}

/// Bounds of every named part, in the space of `sdf`. A part used several
/// times (through reuse or repetition operators) is listed once per use.
pub fn named_parts(sdf: &Sdf) -> Vec<(String, Aabb)> {
    match sdf {
        Sdf::Empty | Sdf::Prim { .. } => Vec::new(),
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().flat_map(named_parts).collect(),
        Sdf::Subtract { base, cut, .. } => {
            let mut v = named_parts(base);
            v.extend(named_parts(cut));
            v
        }
        _ => {
            let child = single_child(sdf).expect("remaining variants have one child");
            let mut v: Vec<(String, Aabb)> = named_parts(child).into_iter().map(|(n, b)| (n, map_up(sdf, b))).collect();
            if let Sdf::Named { name, .. } = sdf {
                v.push((name.clone(), bounds(child)));
            }
            v
        }
    }
}

/// The solid primitives of a shape (not holes, cutters or paint regions), each
/// with its bounds, how thick it is at its thinnest, and its own shape, in the
/// space of `sdf`: for finding a small part that came out with nothing there
/// (a ring on a desk, much thinner than the desk's cells). Intersections are
/// left out (a part cut down by another has no size of its own); drawings and
/// revolved profiles too.
pub fn solid_parts(sdf: &Sdf) -> Vec<(Aabb, f32, Sdf)> {
    match sdf {
        Sdf::Empty => Vec::new(),
        Sdf::Prim { prim, .. } => {
            let t = match *prim {
                Prim::Sphere { r } => 2.0 * r,
                Prim::Box { half, .. } => 2.0 * half.min_element(),
                Prim::Cylinder { r, half_h, .. } => 2.0 * r.min(half_h),
                Prim::Capsule { r, .. } => 2.0 * r,
                Prim::Cone { r1, r2, half_h } => 2.0 * r1.max(r2).min(half_h),
                Prim::Torus { minor, .. } | Prim::CappedTorus { minor, .. } => 2.0 * minor,
                Prim::Ellipsoid { radii } => 2.0 * radii.min_element(),
                Prim::RoundCone { r1, r2, .. } => 2.0 * r1.max(r2),
                Prim::Extrude { ref poly, half_d, .. } => (2.0 * half_d).min((poly.max - poly.min).min_element()),
                Prim::Sheet { ref sheet } => 2.0 * sheet.r,
                Prim::Drawing { .. } | Prim::Revolve { .. } | Prim::HalfSpace { .. } | Prim::Sticker { .. } | Prim::Mesh { .. } => return Vec::new(),
            };
            vec![(prim_bounds(prim), t, sdf.clone())]
        }
        Sdf::Union { children, .. } => children.iter().flat_map(solid_parts).collect(),
        Sdf::Intersect { .. } => Vec::new(),
        Sdf::Subtract { base, .. } => solid_parts(base),
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => solid_parts(base),
        Sdf::Named { child, .. } => solid_parts(child),
        _ => {
            let child = single_child(sdf).expect("remaining variants have one child");
            let grow = |t: f32| match sdf {
                Sdf::Transform { s_min, .. } => t * s_min,
                Sdf::Round { r, .. } => t + 2.0 * r,
                Sdf::Shell { t: wall, .. } => t.min(*wall),
                _ => t,
            };
            solid_parts(child).into_iter().map(|(b, t, part)| (map_up(sdf, b), grow(t), sdf.with_child(part))).collect()
        }
    }
}

pub fn prim_bounds(prim: &Prim) -> Aabb {
    match *prim {
        Prim::Sphere { r } => Aabb::centered(Vec3::splat(r)),
        Prim::Box { half, .. } => Aabb::centered(half),
        Prim::Cylinder { r, half_h, .. } => Aabb::centered(Vec3::new(r, half_h, r)),
        Prim::Capsule { a, b, r } => Aabb::new(a.min(b) - r, a.max(b) + r),
        Prim::Cone { r1, r2, half_h } => {
            let r = r1.max(r2);
            Aabb::centered(Vec3::new(r, half_h, r))
        }
        Prim::Torus { major, minor } => {
            let r = major + minor;
            Aabb::centered(Vec3::new(r, minor, r))
        }
        Prim::Ellipsoid { radii } => Aabb::centered(radii),
        Prim::RoundCone { a, axis, h, r1, r2, .. } => {
            let b = a + axis * h;
            Aabb::new((a - r1).min(b - r2), (a + r1).max(b + r2))
        }
        Prim::CappedTorus { major, minor, sc } => {
            // The center line spans angles -h..h around +Z, where (sin h, cos h) = sc.
            let x = if sc.y <= 0.0 { major } else { major * sc.x };
            Aabb::new(Vec3::new(-x - minor, -minor, major * sc.y - minor), Vec3::new(x + minor, minor, major + minor))
        }
        Prim::Extrude { ref poly, half_d, .. } => {
            Aabb::new(poly.min.extend(-half_d), poly.max.extend(half_d))
        }
        Prim::Drawing { ref art, half_d } => Aabb::new(art.min.extend(-half_d), art.max.extend(half_d)),
        Prim::Sticker { ref map } => map.bounds(),
        Prim::Sheet { ref sheet } => Aabb::new(sheet.min, sheet.max),
        Prim::Mesh { ref src } => Aabb::new(src.min, src.max),
        Prim::Revolve { ref poly } => {
            let r = poly.max.x;
            Aabb::new(Vec3::new(-r, poly.min.y, -r), Vec3::new(r, poly.max.y, r))
        }
        // Unbounded; only used inside tapes, never as a shape of its own.
        Prim::HalfSpace { .. } => Aabb::new(Vec3::NEG_INFINITY, Vec3::INFINITY),
    }
}

/// Tight bounds of the actual surface, within `size / 2^depth` (and never outside
/// [`bounds`]). [`bounds`] is safe but can be loose (smooth joins, stretched fields,
/// twists); this splits that box into cells and keeps only those whose interval
/// range of the field can contain 0. Used where a loose box would change results:
/// the scene's voxel size and preview framing.
pub fn tight_bounds(sdf: &Sdf, depth: u32) -> Aabb {
    use crate::interval::Interval;
    use crate::tape::{IntervalScratch, Tape};
    let outer = bounds(sdf);
    if outer.is_empty() {
        return outer;
    }
    // A little room past the outer box: a face lying exactly on it may round to
    // just outside (tight interval ranges would then miss it).
    let far = outer.min.abs().max(outer.max.abs()).max_element();
    let outer = outer.expand(far * 1e-6 + outer.size().max_element() * 1e-5);
    // Paint and pictures never change the shape: leave them out (a painted
    // scene measures many times quicker).
    let tape = Tape::compile(&sdf.shape_only());
    // Whether a box may hold surface.
    let may_hold = |b: &Aabb, scratch: &mut IntervalScratch| {
        let iv = tape.eval_interval(
            [Interval::new(b.min.x, b.max.x), Interval::new(b.min.y, b.max.y), Interval::new(b.min.z, b.max.z)],
            scratch,
        );
        !(iv.lo > 0.0 || iv.hi < 0.0)
    };
    let eighths = |b: Aabb| {
        let c = b.center();
        (0..8).map(move |i| {
            let pick = |bit: usize, axis: usize| if i >> bit & 1 == 0 { (b.min[axis], c[axis]) } else { (c[axis], b.max[axis]) };
            let (x, y, z) = (pick(0, 0), pick(1, 1), pick(2, 2));
            Aabb::new(Vec3::new(x.0, y.0, z.0), Vec3::new(x.1, y.1, z.1))
        })
    };
    // The answer is the union of every deepest box that may hold surface (and
    // whose larger boxes all may): the same whatever order they are found in.
    // So the first three levels are split here, and their boxes searched at once.
    let mut scratch = IntervalScratch::default();
    let mut out = Aabb::EMPTY;
    let mut front = vec![outer];
    let mut level = 0;
    while level < depth.min(3) {
        front = front.iter().filter(|b| may_hold(b, &mut scratch)).flat_map(|&b| eighths(b)).collect();
        level += 1;
    }
    // What all of them found so far, shared now and then: a cell inside it
    // cannot grow the answer, whoever found it.
    let shared = std::sync::Mutex::new(Aabb::EMPTY);
    let found = crate::par::par_map(&front, |&start| {
        let mut scratch = IntervalScratch::default();
        let mut out = *shared.lock().unwrap();
        // Depth-first over cells that may hold surface.
        let mut stack = vec![(start, level)];
        let mut asked = 0u32;
        while let Some((b, level)) = stack.pop() {
            asked += 1;
            if asked % 256 == 0 {
                let mut all = shared.lock().unwrap();
                *all = all.union(&out);
                out = *all;
            }
            // Skip cells already inside what we found: they cannot grow the result.
            if !out.is_empty() && (b.min.cmpge(out.min) & b.max.cmple(out.max)).all() {
                continue;
            }
            if !may_hold(&b, &mut scratch) {
                continue;
            }
            if level == depth {
                out = out.union(&b);
                continue;
            }
            stack.extend(eighths(b).map(|c| (c, level + 1)));
        }
        let mut all = shared.lock().unwrap();
        *all = all.union(&out);
        out
    });
    for b in found {
        out = out.union(&b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prim::Prim;
    use glam::{Quat, Vec3};

    #[test]
    fn lipschitz_counts_only_near_the_part_that_needs_it() {
        let ball = |x: f32, child: Sdf| Sdf::Transform { t: Vec3::new(x, 0.0, 0.0), rot: Quat::IDENTITY, inv_rot: Quat::IDENTITY, s: Vec3::ONE, s_min: 1.0, child: Box::new(child) };
        let sphere = || Sdf::Prim { prim: Prim::Sphere { r: 1.0 }, c: Vec3::ONE, m: 0 };
        let bumpy = Sdf::Displace { amp: 0.1, freq: 40.0, seed: 1, child: Box::new(sphere()) };
        let scene = Sdf::Union { children: vec![ball(-5.0, sphere()), ball(5.0, bumpy)], k: 0.0 };
        let regions = lipschitz_regions(&scene);
        assert_eq!(regions.len(), 1, "{regions:?}");
        let (b, l) = regions[0];
        assert!((l - lipschitz(&scene)).abs() < 1e-6 && l > 5.0, "{l}");
        // Around the bumpy ball (moved to x = 5), not the plain one.
        assert!(b.min.x > 3.0 && b.max.x < 7.0, "{b:?}");
        assert!(lipschitz_regions(&sphere()).is_empty());
    }

    /// `tight_bounds` as it was, one box after another: the boxes searched at
    /// once must find exactly the same.
    fn one_by_one(sdf: &Sdf, depth: u32) -> Aabb {
        use crate::interval::Interval;
        use crate::tape::{IntervalScratch, Tape};
        let outer = bounds(sdf);
        if outer.is_empty() {
            return outer;
        }
        let far = outer.min.abs().max(outer.max.abs()).max_element();
        let outer = outer.expand(far * 1e-6 + outer.size().max_element() * 1e-5);
        let tape = Tape::compile(&sdf.shape_only());
        let mut scratch = IntervalScratch::default();
        let mut out = Aabb::EMPTY;
        let mut stack = vec![(outer, 0u32)];
        while let Some((b, level)) = stack.pop() {
            if !out.is_empty() && (b.min.cmpge(out.min) & b.max.cmple(out.max)).all() {
                continue;
            }
            let iv = tape.eval_interval([Interval::new(b.min.x, b.max.x), Interval::new(b.min.y, b.max.y), Interval::new(b.min.z, b.max.z)], &mut scratch);
            if iv.lo > 0.0 || iv.hi < 0.0 {
                continue;
            }
            if level == depth {
                out = out.union(&b);
                continue;
            }
            let c = b.center();
            for i in 0..8 {
                let pick = |bit: usize, axis: usize| if i >> bit & 1 == 0 { (b.min[axis], c[axis]) } else { (c[axis], b.max[axis]) };
                let (x, y, z) = (pick(0, 0), pick(1, 1), pick(2, 2));
                stack.push((Aabb::new(Vec3::new(x.0, y.0, z.0), Vec3::new(x.1, y.1, z.1)), level + 1));
            }
        }
        out
    }

    #[test]
    fn searching_at_once_finds_the_same_box() {
        let node: crate::ir::Node = serde_json::from_value(serde_json::json!({
            "op": "union", "k": 0.05, "children": [
                { "op": "transform", "translate": [0.3, 0.1, -0.2], "rotate": [20, 30, 40], "child": { "op": "box", "size": [0.4, 0.2, 0.3] } },
                { "op": "transform", "translate": [-0.4, 0.5, 0.1], "child": { "op": "torus", "majorRadius": 0.2, "minorRadius": 0.05 } },
                { "op": "transform", "translate": [0.0, -0.3, 0.6], "child": { "op": "ellipsoid", "radii": [0.3, 0.1, 0.2] } }
            ]
        }))
        .unwrap();
        let sdf = crate::sdf::compile_standalone(&node, Vec3::ONE).unwrap();
        for depth in 0..=7 {
            let (a, b) = (tight_bounds(&sdf, depth), one_by_one(&sdf, depth));
            assert_eq!((a.min.to_array(), a.max.to_array()), (b.min.to_array(), b.max.to_array()), "depth {depth}");
        }
    }
}
