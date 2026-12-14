//! Spatial questions about shapes: how far apart two are, whether and where they
//! overlap, where a ray hits, and the nearest surface point. This is the base the
//! placement tools (and later posing and ropes) are built on, so every answer says
//! how sure it is.
//!
//! Fields are only exact distances for plain primitives. Smooth joins, bends,
//! twists, noise and stretched scales give a field that can be off, by a known
//! factor: it may overstate distance by up to its Lipschitz bound `lip` and
//! understate it by up to `stretch`. So:
//! - a lower bound on a gap comes from a branch-and-bound search over
//!   `fa / lip_a + fb / lip_b` with interval arithmetic (certified);
//! - an upper bound comes from two real surface points found by projecting onto
//!   each surface (their distance is a gap that surely exists).
//!   When the two agree within the tolerance, the gap is exact.
//! - "overlapping" means some point lies deeper than half the tolerance inside
//!   both shapes, found by the same kind of search on `min(-fa, -fb)`.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc as Rc;

use glam::Vec3;

use crate::bounds::{self, Aabb};
use crate::interval::Interval;
use crate::sdf::Sdf;
use crate::tape::{Evaluator, IntervalScratch, PointScratch, Tape};

/// One shape that questions can be asked about: an object's own shape (without its
/// children) or a named part, in world space.
#[derive(Clone)]
pub struct Body {
    /// "room/floor", or "people/boy#hand" for a named part.
    pub path: String,
    /// The object path this body belongs to.
    pub object: String,
    /// The part name, for a named part.
    pub part: Option<String>,
    pub tape: Rc<Tape>,
    /// Tight world bounds of the surface (may be empty).
    pub bounds: Aabb,
    /// The field may overstate distance outside the shape by this factor (1 for
    /// exact fields).
    pub lip: f32,
    /// The same for depth inside the shape (an ellipsoid's field overstates depth
    /// inside by up to its axis ratio, though never distance outside).
    pub lip_in: f32,
    /// The field may understate distance by this factor (1 for exact fields).
    pub stretch: f32,
    /// The object's voxel size in world units: sets the default tolerance.
    pub voxel: f32,
}

impl Body {
    pub fn new(path: String, object: String, part: Option<String>, sdf: &Sdf, voxel: f32) -> Body {
        // Only the shape: paint and pictures never move a surface, and a
        // painted pattern (a barrel's 22 staves) cost every distance asked of
        // it (a keg onTop a painted barrel: minutes).
        let sdf = &sdf.shape_only();
        let tape = Rc::new(Tape::compile(sdf));
        let m = measures(sdf, &tape);
        Body {
            path,
            object,
            part,
            tape,
            bounds: Aabb { min: Vec3::new(m[0], m[1], m[2]), max: Vec3::new(m[3], m[4], m[5]) },
            lip: m[6],
            lip_in: m[7],
            stretch: m[8],
            voxel,
        }
    }

    /// Whether the field is an exact distance (so gaps and depths are exact too).
    pub fn exact(&self) -> bool {
        self.lip <= 1.0 + 1e-4 && self.lip_in <= 1.0 + 1e-4 && self.stretch <= 1.0 + 1e-4
    }
}

/// A body's box (min, max), how much its field overstates distance outside
/// and depth inside, and how much it understates. Its box and how exact its
/// field is take most of making a body (a second or more for a big scene's
/// 300 objects): kept on disk under what its field works out, for the next
/// command, and here for this one. A shape only moved (its outermost move
/// taken off) is measured once wherever it is: the 40 copies of a scattered
/// fern were each measured again (4.6 s), though each is the pattern moved.
fn measures(sdf: &Sdf, tape: &Tape) -> [f32; 9] {
    static HERE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, [f32; 9]>>> = std::sync::OnceLock::new();
    let (core, shift) = match sdf {
        Sdf::Transform { t, rot, inv_rot, s, s_min, child } if *t != Vec3::ZERO => {
            (Some(Sdf::Transform { t: Vec3::ZERO, rot: *rot, inv_rot: *inv_rot, s: *s, s_min: *s_min, child: child.clone() }), *t)
        }
        _ => (None, Vec3::ZERO),
    };
    let core_tape = core.as_ref().map(Tape::compile);
    let (sdf, tape) = match (&core, &core_tape) {
        (Some(c), Some(t)) => (c, t),
        _ => (sdf, tape),
    };
    let print = {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        tape.fingerprint(None, &mut h);
        h.finish()
    };
    let here = HERE.get_or_init(Default::default);
    let found = here.lock().unwrap().get(&print).copied();
    let mut m = found.unwrap_or_else(|| {
        let at = crate::kept::key(&[b"body measures 2", &print.to_le_bytes()]);
        let kept: Option<[f32; 9]> = at.as_deref().and_then(crate::kept::load_bytes).and_then(|b| {
            (b.len() == 36).then(|| std::array::from_fn(|k| f32::from_le_bytes([b[4 * k], b[4 * k + 1], b[4 * k + 2], b[4 * k + 3]])))
        });
        let m = kept.unwrap_or_else(|| {
            let b = bounds::tight_bounds(sdf, 6);
            let reach = if b.is_empty() { 1.0 } else { b.size().max_element().max(1e-6) };
            let m = [
                b.min.x,
                b.min.y,
                b.min.z,
                b.max.x,
                b.max.y,
                b.max.z,
                lipschitz(sdf, false).max(1.0),
                lipschitz(sdf, true).max(1.0),
                bounds::stretch(sdf, reach).max(1.0),
            ];
            if let Some(at) = &at {
                crate::kept::save_bytes(at, &m.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
            }
            m
        });
        here.lock().unwrap().insert(print, m);
        m
    });
    // (An empty box stays empty.)
    if m[0] <= m[3] {
        for k in 0..3 {
            m[k] += shift[k];
            m[k + 3] += shift[k];
        }
    }
    m
}

/// How much a field can overstate distance, on the side that counts: outside the
/// shape (`inside` false) or depth inside it (`inside` true). Like
/// [`bounds::lipschitz`], plus the ellipsoid's field, which is a safe distance
/// outside but overstates depth inside by up to its axis ratio (measured). Hollowing
/// and cutting turn a part's inside into the outside, so they look at both sides.
pub fn lipschitz(sdf: &Sdf, inside: bool) -> f32 {
    let one = |s: &Sdf, i: bool| lipschitz(s, i);
    match sdf {
        Sdf::Empty => 1.0,
        Sdf::Prim { prim: crate::prim::Prim::Ellipsoid { radii }, .. } => {
            if inside { radii.max_element() / radii.min_element() } else { 1.0 }
        }
        Sdf::Prim { .. } => 1.0,
        Sdf::Union { children, .. } | Sdf::Intersect { children, .. } => children.iter().map(|c| one(c, inside)).fold(1.0, f32::max),
        // A cut's inside becomes the outside of what is left, and its outside the inside.
        Sdf::Subtract { base, cut, .. } => one(base, inside).max(one(cut, !inside)),
        // A shell's wall is near the child's surface on both sides.
        Sdf::Shell { child, .. } => one(child, false).max(one(child, true)),
        Sdf::Twist { k, child } => {
            let b = bounds::bounds(child);
            let r = if b.is_empty() { 0.0 } else { b.corners().iter().map(|c| (c.x * c.x + c.z * c.z).sqrt()).fold(0.0, f32::max) };
            (1.0 + (k * r).powi(2)).sqrt() * one(child, inside)
        }
        Sdf::Bend { k, child } => {
            let b = bounds::bounds(child);
            let r = if b.is_empty() { 0.0 } else { b.corners().iter().map(|c| c.truncate().length()).fold(0.0, f32::max) };
            (1.0 + (k * r).powi(2)).sqrt() * one(child, inside)
        }
        Sdf::Lift { map, child } => map.stretch() * one(child, inside),
        Sdf::Warp { warp, child } => warp.lipschitz(one(child, inside)),
        Sdf::Displace { amp, freq, child, .. } => one(child, inside) + amp.abs() * freq * 2.5,
        Sdf::Band { child, .. } => (one(child, inside).powi(2) + 1.0).sqrt(),
        Sdf::Paint { base, .. } | Sdf::Picture { base, .. } => one(base, inside),
        Sdf::Named { child, .. }
        | Sdf::Transform { child, .. }
        | Sdf::Mirror { child, .. }
        | Sdf::Repeat { child, .. }
        | Sdf::RadialRepeat { child, .. }
        | Sdf::Slice { child, .. }
        | Sdf::Round { child, .. } => one(child, inside),
    }
}

/// A point evaluator for one body, moved by `off`.
struct Probe<'a> {
    ev: Evaluator<'a>,
    off: Vec3,
}

impl<'a> Probe<'a> {
    fn new(b: &'a Body, off: Vec3) -> Self {
        Probe { ev: Evaluator::new(&b.tape), off }
    }
    fn f(&mut self, p: Vec3) -> f32 {
        self.ev.eval(p - self.off)
    }
    fn grad(&mut self, p: Vec3, eps: f32) -> Vec3 {
        self.ev.gradient(p - self.off, eps)
    }
    /// The nearest surface point, by Newton steps along the field's gradient (one
    /// step for an exact field). `None` if it does not settle on the surface.
    fn project(&mut self, start: Vec3, tol: f32) -> Option<Vec3> {
        let eps = (tol * 0.05).max(1e-6);
        let mut p = start;
        for _ in 0..40 {
            let f = self.f(p);
            if f.abs() <= tol * 0.02 {
                return Some(p);
            }
            let g = self.grad(p, eps);
            let g2 = g.length_squared();
            if !(g2 > 1e-12) || !f.is_finite() {
                return None;
            }
            // Never step further than the field allows (it may overstate).
            let step = g * (f / g2);
            p -= step;
        }
        (self.f(p).abs() <= tol * 0.1).then_some(p)
    }
}

/// Points on `b`'s surface about `spacing` apart (grid points near the surface,
/// each walked onto it), and the middle of its volume (the average of grid
/// points inside; its center of weight for an even material).
pub fn surface_and_middle(b: &Body, spacing: f32) -> (Vec<Vec3>, Vec3) {
    let bx = b.bounds;
    if bx.is_empty() {
        return (Vec::new(), Vec3::NAN);
    }
    let n = (bx.size() / spacing).ceil().max(Vec3::ONE).as_uvec3();
    let step = bx.size() / n.as_vec3();
    let mut pr = Probe::new(b, Vec3::ZERO);
    let (mut surface, mut sum, mut count) = (Vec::new(), Vec3::ZERO, 0u32);
    for i in 0..=n.x {
        for j in 0..=n.y {
            for k in 0..=n.z {
                let p = bx.min + step * Vec3::new(i as f32, j as f32, k as f32);
                let f = pr.f(p);
                if f < 0.0 {
                    sum += p;
                    count += 1;
                }
                if f.abs() < spacing * 0.75 {
                    if let Some(q) = pr.project(p, spacing * 0.01) {
                        surface.push(q);
                    }
                }
            }
        }
    }
    let middle = if count > 0 { sum / count as f32 } else { bx.center() };
    (surface, middle)
}

/// Where `a` and `b` (moved by `off`) touch: centers of small boxes (about `leaf`
/// wide, down to a quarter of that near the edge of a contact) where the two
/// surfaces are at most `band` apart (or overlap; in the smallest boxes: could
/// be), at most `most` of them. A box search, so a contact
/// along a thin edge or at a corner is not missed.
pub fn contact_points(a: &Body, b: &Body, off: Vec3, band: f32, leaf: f32, most: usize) -> Vec<Vec3> {
    let bb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    let region = a.bounds.expand(band).intersect(&bb.expand(band));
    let mut out = Vec::new();
    if region.is_empty() {
        return out;
    }
    let (la, lb) = (a.lip, b.lip);
    let mut sa = Side::new(a, Vec3::ZERO);
    let mut sb = Side::new(b, off);
    let mut stack = vec![(region, a.tape.clone(), b.tape.clone())];
    let mut seen = 0usize;
    while let Some((bx, ta, tb)) = stack.pop() {
        seen += 1;
        if seen > MAX_BOXES / 4 || out.len() >= most {
            break;
        }
        let (ia, na) = sa.iv(&ta, &bx);
        let (ib, nb) = sb.iv(&tb, &bx);
        // Certainly farther than the band from one of them.
        if ia.lo / la > band || ib.lo / lb > band {
            continue;
        }
        if bx.size().max_element() <= leaf {
            let c = bx.center();
            let slack = bx.size().length() * 0.5;
            // Near both, and the two surfaces at most `band` apart here (between
            // them, or inside both, the two distances add up to that). Close to
            // that, look in smaller boxes (along an edge, the rim of a round patch).
            let (pa, pb) = (sa.pt(&na, c) / la, sb.pt(&nb, c) / lb);
            if pa <= band + slack && pb <= band + slack {
                // The finest boxes: kept if a touch could be in them.
                let finest = bx.size().max_element() <= leaf * 0.25;
                if pa + pb <= band || (finest && pa + pb <= band + 2.0 * slack) {
                    out.push(c);
                    continue;
                }
                if finest || pa + pb > band + 2.0 * slack {
                    continue;
                }
            } else {
                continue;
            }
        }
        // In two across its longest side (the search region is often a thin slab).
        let sz = bx.size();
        let k = if sz.x >= sz.y && sz.x >= sz.z { 0 } else if sz.y >= sz.z { 1 } else { 2 };
        let mid = (bx.min[k] + bx.max[k]) * 0.5;
        let (mut lo, mut hi) = (bx, bx);
        lo.max[k] = mid;
        hi.min[k] = mid;
        stack.push((lo, na.clone(), nb.clone()));
        stack.push((hi, na, nb));
    }
    out
}

/// `b`'s field at each point (b moved by `off`): about the distance to its
/// surface, below 0 inside.
pub fn field_at(b: &Body, off: Vec3, points: &[Vec3]) -> Vec<f32> {
    // A big scene's whole program at every point is slow: points close together
    // share one program cut down to their little box (only the parts that can
    // matter there), and the boxes run on all cores.
    if points.len() < 256 || b.tape.ops.len() <= 64 {
        let mut pr = Probe::new(b, off);
        return points.iter().map(|&p| pr.f(p)).collect();
    }
    let all = Aabb::from_points(points.iter().copied());
    let cell = (all.size().max_element() / 24.0).max(b.voxel * 4.0).max(1e-6);
    let mut groups: std::collections::HashMap<[i32; 3], Vec<u32>> = std::collections::HashMap::new();
    for (i, &p) in points.iter().enumerate() {
        let k = ((p - all.min) / cell).floor().as_ivec3().to_array();
        groups.entry(k).or_default().push(i as u32);
    }
    let groups: Vec<([i32; 3], Vec<u32>)> = groups.into_iter().collect();
    let found = crate::par::par_map_init(
        &groups,
        || (Side::new(b, off), PointScratch::default()),
        |(side, ps), (k, list)| {
            let lo = all.min + glam::IVec3::from_array(*k).as_vec3() * cell;
            let bx = Aabb { min: lo, max: lo + Vec3::splat(cell) };
            let (_, t) = side.iv(&b.tape, &bx);
            list.iter().map(|&i| t.eval_point(points[i as usize] - off, ps)).collect::<Vec<f32>>()
        },
    );
    let mut out = vec![0.0; points.len()];
    for ((_, list), d) in groups.iter().zip(found) {
        for (&i, v) in list.iter().zip(d) {
            out[i as usize] = v;
        }
    }
    out
}

/// A body's field measured again and again in one region (a rope settling over
/// thousands of steps): the program cut down to each small box is made once,
/// the first time a point falls in that box, and used from then on.
pub struct CellTapes<'a> {
    tape: Rc<Tape>,
    cell: f32,
    tapes: std::cell::RefCell<std::collections::HashMap<[i32; 3], Rc<Tape>>>,
    side: std::cell::RefCell<Side>,
    ps: std::cell::RefCell<PointScratch>,
    _body: std::marker::PhantomData<&'a Body>,
}

impl<'a> CellTapes<'a> {
    pub fn new(body: &'a Body, cell: f32) -> Self {
        Self::of_tape(body.tape.clone(), cell)
    }
    /// The same for a bare tape (no body measured: its box and how exact it is
    /// are not read here).
    pub fn of_tape(tape: Rc<Tape>, cell: f32) -> Self {
        CellTapes {
            tape,
            cell: cell.max(1e-6),
            tapes: Default::default(),
            side: std::cell::RefCell::new(Side { off: Vec3::ZERO, sweep: Vec3::ZERO, exact: false, is: IntervalScratch::default(), ps: PointScratch::default() }),
            ps: Default::default(),
            _body: std::marker::PhantomData,
        }
    }
    /// The tape narrowed to cell `k` (made once).
    fn cell_tape(&self, k: [i32; 3]) -> Rc<Tape> {
        let mut tapes = self.tapes.borrow_mut();
        tapes
            .entry(k)
            .or_insert_with(|| {
                if self.tape.ops.len() <= 64 {
                    return self.tape.clone();
                }
                let lo = glam::IVec3::from_array(k).as_vec3() * self.cell;
                self.side.borrow_mut().iv(&self.tape, &Aabb { min: lo, max: lo + Vec3::splat(self.cell) }).1
            })
            .clone()
    }
    pub fn field_at(&self, points: &[Vec3]) -> Vec<f32> {
        let mut ps = self.ps.borrow_mut();
        let mut last: Option<([i32; 3], Rc<Tape>)> = None;
        points
            .iter()
            .map(|&p| {
                let k = (p / self.cell).floor().as_ivec3().to_array();
                let t = match &last {
                    Some((lk, t)) if *lk == k => t.clone(),
                    _ => {
                        let t = self.cell_tape(k);
                        last = Some((k, t.clone()));
                        t
                    }
                };
                t.eval_point(p, &mut ps)
            })
            .collect()
    }
    /// The cells asked about so far (sorted).
    pub fn cells(&self) -> Vec<[i32; 3]> {
        let mut c: Vec<[i32; 3]> = self.tapes.borrow().keys().copied().collect();
        c.sort_unstable();
        c
    }
    /// A fingerprint of the field in `cells`: the narrowed tape each one is
    /// worked out with. The same fingerprint gives the same answer for every
    /// point in them, whatever changed elsewhere.
    pub fn cells_sig(&self, cells: &[[i32; 3]]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.cell.to_bits().hash(&mut h);
        let mut seen: std::collections::HashMap<*const Tape, u64> = std::collections::HashMap::new();
        let mut alive = Vec::new();
        for &k in cells {
            // (A small tape is used whole for speed; narrowed here all the same,
            // so a part far away does not count. Narrowing drops only what
            // cannot change the value there.)
            let t = if self.tape.ops.len() <= 64 {
                let lo = glam::IVec3::from_array(k).as_vec3() * self.cell;
                let hi = lo + Vec3::splat(self.cell);
                let mut side = self.side.borrow_mut();
                self.tape.eval_interval([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], &mut side.is);
                self.tape.specialize(&side.is.choices).map(Rc::new).unwrap_or_else(|| self.tape.clone())
            } else {
                self.cell_tape(k)
            };
            // Many cells share one tape: fingerprinted once.
            let f = *seen.entry(Rc::as_ptr(&t)).or_insert_with(|| {
                let mut th = std::collections::hash_map::DefaultHasher::new();
                t.fingerprint(None, &mut th);
                th.finish()
            });
            k.hash(&mut h);
            f.hash(&mut h);
            // (Held, so its address is not used again by another while here.)
            alive.push(t);
        }
        h.finish()
    }
}

/// One body in a box search: interval and point evaluation on tapes specialized
/// to each box (dropping the parts that cannot matter there), body moved by `off`.
struct Side {
    off: Vec3,
    /// For a swept body: it is anywhere from `off` to `off + sweep` (intervals only).
    sweep: Vec3,
    /// The body's field is an exact distance (its intervals are tight).
    exact: bool,
    is: IntervalScratch,
    ps: PointScratch,
}

impl Side {
    fn new(b: &Body, off: Vec3) -> Side {
        Side { off, sweep: Vec3::ZERO, exact: b.exact(), is: IntervalScratch::default(), ps: PointScratch::default() }
    }
    /// The field's range over `bx`, and the tape narrowed to it.
    fn iv(&mut self, t: &Rc<Tape>, bx: &Aabb) -> (Interval, Rc<Tape>) {
        let (lo, hi) = (bx.min - self.off - self.sweep.max(Vec3::ZERO), bx.max - self.off - self.sweep.min(Vec3::ZERO));
        let i = t.eval_interval([Interval::new(lo.x, hi.x), Interval::new(lo.y, hi.y), Interval::new(lo.z, hi.z)], &mut self.is);
        let n = if t.worth_narrowing() { t.specialize(&self.is.choices).map(Rc::new) } else { None };
        (i, n.unwrap_or_else(|| t.clone()))
    }
    fn pt(&mut self, t: &Tape, p: Vec3) -> f32 {
        t.eval_point(p - self.off, &mut self.ps)
    }
}

/// f32 ordered for the search heaps (smallest first).
#[derive(PartialEq)]
struct Key(f32, u32);
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Key {
    fn cmp(&self, o: &Self) -> Ordering {
        // Reverse for a min-heap; ties by insertion order keep results repeatable.
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

/// Split in halves along each side at least half the longest (2, 4 or 8
/// boxes): a flat box is not halved across its thin side until the long
/// sides are as thin. (In eight every time, the 2 cm deep overlap of a
/// cobble 12 cm wide set into the ground was cut into 0.3 mm slabs, 64^3
/// of them where 64 x 10 x 55 cubes do: a market of 900 cobbles took 50 s
/// to check.)
fn split_cubic(b: &Aabb, out: &mut impl FnMut(Aabb)) {
    let s = b.size();
    let half = s.max_element() * 0.5;
    let c = b.center();
    let cut = [s.x >= half, s.y >= half, s.z >= half];
    for i in 0..8usize {
        if (0..3).any(|a| !cut[a] && i >> a & 1 == 1) {
            continue;
        }
        let pick = |a: usize| if !cut[a] { (b.min[a], b.max[a]) } else if i >> a & 1 == 0 { (b.min[a], c[a]) } else { (c[a], b.max[a]) };
        let (x, y, z) = (pick(0), pick(1), pick(2));
        out(Aabb::new(Vec3::new(x.0, y.0, z.0), Vec3::new(x.1, y.1, z.1)));
    }
}

/// Longest-side split in two: keeps boxes from getting thin in one direction.
fn split2(b: &Aabb) -> [Aabb; 2] {
    let s = b.size();
    let a = if s.x >= s.y && s.x >= s.z { 0 } else if s.y >= s.z { 1 } else { 2 };
    let m = b.center()[a];
    let (mut lo, mut hi) = (*b, *b);
    lo.max[a] = m;
    hi.min[a] = m;
    [lo, hi]
}

/// `b` cut in half across `axis`.
fn split_at(b: &Aabb, axis: usize) -> [Aabb; 2] {
    let m = b.center()[axis];
    let (mut lo, mut hi) = (*b, *b);
    lo.max[axis] = m;
    hi.min[axis] = m;
    [lo, hi]
}

/// Where to cut `bx`: mostly across `n`, the way the two surfaces face each other
/// there (the difference of their slopes), and otherwise across the longest side.
/// Between two flat faces close together, boxes then become thin wide slabs that
/// the intervals settle at once, instead of a carpet of tiny cubes along the
/// faces. `bend`: how much (radians) the way they face turns across the box. A
/// slab may be about 1 / bend wide for its thickness before the curved surface
/// sags out of it: from 100 to 1 (flat) down to 20 to 1.
fn cut_across(bx: &Aabb, n: Vec3, bend: f32) -> [Aabb; 2] {
    let s = bx.size();
    let n = if n.is_finite() && n.length_squared() > 1e-12 { n.normalize().abs() } else { Vec3::ONE };
    let w = s * (n + Vec3::splat(bend.clamp(0.01, 0.05)));
    split_at(bx, if w.x >= w.y && w.x >= w.z { 0 } else if w.y >= w.z { 1 } else { 2 })
}

/// How to cut `bx` for a search over two bodies: [`cut_across`] the way their
/// surfaces face each other at its center, bent by how much that way turned from
/// `parent` (the same at its parent box's center, a quarter of that box away;
/// NAN at the start). Returns the cut and the way, for the halves to compare with.
fn cut_box(sa: &mut Side, ta: &Tape, sb: &mut Side, tb: &Tape, bx: &Aabb, parent: Vec3) -> ([Aabb; 2], Vec3) {
    let (c, e) = (bx.center(), bx.size().max_element() * 0.01);
    let n = sa.slope(ta, c, e) - sb.slope(tb, c, e);
    // Only exact fields have intervals tight enough to settle a wide slab.
    let bend = if sa.exact && sb.exact && n.length_squared() > 1e-12 && parent.is_finite() && parent.length_squared() > 1e-12 {
        // Across the parent's quarter: twice that across this box's half.
        2.0 * n.normalize().dot(parent.normalize()).clamp(-1.0, 1.0).acos()
    } else {
        1.0
    };
    (cut_across(bx, n, bend), n)
}

impl Side {
    /// The field's slope at `p` (forward differences, step `e`).
    fn slope(&mut self, t: &Tape, p: Vec3, e: f32) -> Vec3 {
        let f = self.pt(t, p);
        Vec3::new(self.pt(t, p + Vec3::X * e) - f, self.pt(t, p + Vec3::Y * e) - f, self.pt(t, p + Vec3::Z * e) - f) / e
    }
}


/// Most boxes a single search may look at, so a hard case stays quick (the answer
/// then carries a wider range instead).
const MAX_BOXES: usize = 400_000;

/// The gap between two bodies (`b` moved by `off`).
#[derive(Debug, Clone, Copy)]
pub struct Gap {
    /// Certified: the shapes are at least this far apart. Below 0: they may touch
    /// or overlap.
    pub lower: f32,
    /// Two real surface points this far apart exist: the gap is at most this.
    /// Infinite when no surface points could be found.
    pub upper: f32,
    /// The surface points behind `upper` (on a, on b).
    pub point_a: Vec3,
    pub point_b: Vec3,
}

/// How far apart `a` and `b` (moved by `off`) are, within `tol`.
pub fn gap(a: &Body, b: &Body, off: Vec3, tol: f32) -> Gap {
    gap_with(a, b, off, tol, 0.0, f32::INFINITY)
}

/// [`gap`] with a rougher lower bound: at least about half the gap (it stops
/// once every box left is at least half the best). Enough for a safe step, and
/// much quicker on slow shapes. Touching is still told apart within `tol`.
pub fn gap_rough(a: &Body, b: &Body, off: Vec3, tol: f32) -> Gap {
    gap_with(a, b, off, tol, 0.5, f32::INFINITY)
}

/// `far`: once the gap is surely more than this, it is not worked out closer
/// (the lower bound is then only more than `far`).
fn gap_with(a: &Body, b: &Body, off: Vec3, tol: f32, rel: f32, far: f32) -> Gap {
    let bb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    let none = Gap { lower: f32::INFINITY, upper: f32::INFINITY, point_a: Vec3::NAN, point_b: Vec3::NAN };
    if a.bounds.is_empty() || bb.is_empty() {
        return none;
    }
    let mut pa = Probe::new(a, Vec3::ZERO);
    let mut pb = Probe::new(b, off);
    // A first pair of real surface points (from between the centers): the closest
    // pair is no further apart, which keeps the search near b.
    let reach = quick_pair(&mut pa, &mut pb, (a.bounds.center() + bb.center()) * 0.5, tol).map_or(f32::INFINITY, |(x, y)| x.distance(y));
    let (lower, _, best_p) = gap_search(a, b, off, tol, far * 0.5, f32::NEG_INFINITY, reach, rel);

    // Real surface points: project the best spot onto each surface, then walk the
    // pair toward each other (each the nearest point to the other).
    let mut out = Gap { lower, ..none };
    let (mut ca, mut cb) = (pa.project(best_p, tol), pb.project(best_p, tol));
    for _ in 0..8 {
        let (Some(x), Some(y)) = (ca, cb) else { break };
        let d = x.distance(y);
        if d < out.upper {
            out.upper = d;
            out.point_a = x;
            out.point_b = y;
        }
        let ny = pb.project(x, tol);
        let nx = ny.and_then(|y| pa.project(y, tol));
        match (nx, ny) {
            (Some(nx), Some(ny)) if nx.distance(ny) < d - tol * 0.01 => {
                ca = Some(nx);
                cb = Some(ny);
            }
            _ => break,
        }
    }
    // Overlapping shapes have no gap: their surfaces cross.
    if out.lower < 0.0 && out.upper.is_finite() && pa.f(out.point_b) < 0.0 {
        out.upper = 0.0;
    }
    out
}

/// Two real surface points (on a, on b) found by walking from `start` to each
/// surface in turn: the closest of a few rounds.
fn quick_pair(pa: &mut Probe, pb: &mut Probe, start: Vec3, tol: f32) -> Option<(Vec3, Vec3)> {
    let mut best: Option<(Vec3, Vec3)> = None;
    let mut x = pa.project(start, tol);
    for _ in 0..3 {
        let Some(p) = x else { break };
        let Some(q) = pb.project(p, tol) else { break };
        if best.is_none_or(|(a, b)| p.distance(q) < a.distance(b)) {
            best = Some((p, q));
        }
        x = pa.project(q, tol);
    }
    best
}

/// Whether `a` and `b` (moved by `off`) are certainly at least `want` apart (less
/// the tolerance). Quicker than [`gap`]: it stops as soon as that is proven, or a
/// spot within reach of both shows it is not. Unsure counts as no.
pub fn at_least(a: &Body, b: &Body, off: Vec3, want: f32, tol: f32) -> bool {
    let bb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    if a.bounds.is_empty() || bb.is_empty() {
        return true;
    }
    let need = want - tol;
    if need <= 0.0 {
        return !overlapping(a, b, off, tol);
    }
    // A spot where max(fa / la, fb / lb) = h is within h·la·stretch of a's surface
    // (and likewise b's): the gap is at most twice the larger.
    // Quick no: two real surface points closer than that (walk from between the
    // centers to each surface in turn).
    let mut pa = Probe::new(a, Vec3::ZERO);
    let mut pb = Probe::new(b, off);
    let reach = match quick_pair(&mut pa, &mut pb, (a.bounds.center() + bb.center()) * 0.5, tol) {
        Some((x, y)) if x.distance(y) < need => return false,
        Some((x, y)) => x.distance(y),
        None => f32::INFINITY,
    };
    let k = (a.lip * a.stretch).max(b.lip * b.stretch);
    let (lower, best, _) = gap_search(a, b, off, tol, need * 0.5, need * 0.5 / k, reach, 0.0);
    lower >= need && !(best * k < need * 0.5)
}

/// The box search behind [`gap`]: (certified lower bound on the gap, lowest
/// max(fa / la, fb / lb) found, where). Stops early once every box left is at least
/// `enough` (the gap is then at least twice that), or a spot below `short` is found.
/// `reach`: the gap is known to be at most this (from two real surface points).
/// `rel`: also stop once every box left is at least `rel` times the best (0: exact).
#[allow(clippy::too_many_arguments)]
fn gap_search(a: &Body, b: &Body, off: Vec3, tol: f32, enough: f32, short: f32, reach: f32, rel: f32) -> (f32, f32, Vec3) {
    let bb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    // The search is over midpoints of pairs: the closest pair's midpoint lies in
    // the box around both, and within half of `reach` of b's box.
    let mut region = a.bounds.union(&bb).expand(tol);
    if reach.is_finite() {
        let near = region.intersect(&bb.expand(reach * 0.5 + tol));
        if !near.is_empty() {
            region = near;
        }
    }
    {
        let (la, lb) = (a.lip, b.lip);
        let mut sa = Side::new(a, Vec3::ZERO);
        let mut sb = Side::new(b, off);
        // h = max(fa, fb) is lowest halfway between the closest points, where it
        // is half the gap; it rises in every direction from there, so the search
        // narrows to one spot (fa + fb is flat all along the line between them).
        // Fields divided by their Lipschitz bound never overstate distance, and
        // their max moves at most 1 per meter: a box's lowest value is at least
        // its center's minus its half diagonal, and at least the intervals' max.
        let leaf = (tol * 0.1).max(1e-7);
        let root = (a.tape.clone(), b.tape.clone());
        let c0 = region.center();
        let mut best = (sa.pt(&root.0, c0) / la).max(sb.pt(&root.1, c0) / lb);
        let mut best_p = c0;
        let mut nodes = vec![(region, root.0, root.1, Vec3::NAN)];
        let mut heap = BinaryHeap::new();
        heap.push(Key(f32::NEG_INFINITY, 0));
        let mut floor = f32::INFINITY; // lowest bound among boxes left unsplit
        let mut seen = 0usize;
        while let Some(Key(lo, i)) = heap.pop() {
            // Precision: a tenth of the tolerance, or 0.5% of the gap for wide gaps.
            let eps = leaf.max(best * 0.0025);
            // Within the tolerance of both surfaces: they touch, no need to go on.
            if lo >= best - eps || seen > MAX_BOXES || best <= tol * 0.25 || lo >= enough || best < short || (rel > 0.0 && lo >= best * rel) {
                floor = floor.min(lo);
                break;
            }
            seen += 1;
            let (bx, ta, tb, pn) = nodes[i as usize].clone();
            if bx.size().max_element() <= leaf {
                floor = floor.min(lo);
                continue;
            }
            // The cut whose worse half has the highest floor.
            // Each half rated by the same floor the search uses: the intervals, and
            // the center's value less the half diagonal.
            let (cut, n) = cut_box(&mut sa, &ta, &mut sb, &tb, &bx, pn);
            for ch in cut {
                let (ia, na) = sa.iv(&ta, &ch);
                let (ib, nb) = sb.iv(&tb, &ch);
                let c = ch.center();
                let hc = (sa.pt(&na, c) / la).max(sb.pt(&nb, c) / lb);
                if hc < best {
                    best = hc;
                    best_p = c;
                }
                let l = (ia.lo / la).max(ib.lo / lb).max(hc - ch.size().length() * 0.5);
                if l < best - eps {
                    nodes.push((ch, na, nb, n));
                    heap.push(Key(l, nodes.len() as u32 - 1));
                } else {
                    // Not worth a closer look, but its floor still bounds the answer.
                    floor = floor.min(l);
                }
            }
        }
        // Twice the lowest max(fa, fb): a certified lower bound on the gap.
        (2.0 * floor.min(best), best, best_p)
    }
}

/// Where two bodies overlap.
#[derive(Debug, Clone, Copy)]
pub struct Overlap {
    /// How thick the shared region is at its thickest (twice the deepest point's
    /// depth inside both): how far they reach into each other along the short way.
    pub thickness: f32,
    /// The deepest point inside both.
    pub deepest: Vec3,
    /// Volume of the shared region (m³), and its box.
    pub volume: f32,
    pub bounds: Aabb,
}

/// The deepest point inside both `a` and `b` (moved by `off`): returns
/// (certified upper bound on depth, depth found, point). Stops as soon as a point
/// deeper than `stop` is found (pass infinity for the true deepest).
fn deepest(a: &Body, b: &Body, off: Vec3, tol: f32, stop: f32) -> (f32, f32, Vec3) {
    let bb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    let region = a.bounds.intersect(&bb);
    if region.is_empty() {
        return (f32::NEG_INFINITY, f32::NEG_INFINITY, Vec3::NAN);
    }
    let (la, lb) = (a.lip_in, b.lip_in);
    let mut sa = Side::new(a, Vec3::ZERO);
    let mut sb = Side::new(b, off);
    // Depth inside both, never more than the true depth (divided by lip). Only
    // depths past `floor` matter: shallower is touching, not overlapping.
    let floor = tol * 0.5;
    let leaf = (tol * 0.25).max(1e-7);
    let root = (a.tape.clone(), b.tape.clone());
    let c0 = region.center();
    let mut best = (-sa.pt(&root.0, c0) / la).min(-sb.pt(&root.1, c0) / lb);
    let mut best_p = c0;
    let mut nodes = vec![(region, root.0, root.1, Vec3::NAN)];
    let mut heap = BinaryHeap::new();
    // Max-heap on the upper bound: store it negated in the min-heap key.
    heap.push(Key(f32::NEG_INFINITY, 0));
    let mut ceiling = f32::NEG_INFINITY;
    let mut seen = 0usize;
    while let Some(Key(neg_hi, i)) = heap.pop() {
        let hi = -neg_hi;
        if hi <= best + leaf || best > stop || seen > MAX_BOXES {
            ceiling = ceiling.max(hi);
            break;
        }
        seen += 1;
        let (bx, ta, tb, pn) = nodes[i as usize].clone();
        if bx.size().max_element() <= leaf {
            ceiling = ceiling.max(hi);
            continue;
        }
        // The cut whose deeper half has the lowest ceiling (scores negated: higher is better).
        let (cut, n) = cut_box(&mut sa, &ta, &mut sb, &tb, &bx, pn);
        for ch in cut {
            let (ia, na) = sa.iv(&ta, &ch);
            // Not deep enough inside a: no need to look at b here.
            if !(-ia.lo / la > floor) {
                continue;
            }
            let (ib, nb) = sb.iv(&tb, &ch);
            let h = (-ia.lo / la).min(-ib.lo / lb);
            if !(h > floor) {
                continue;
            }
            if h <= best + leaf {
                // Not worth a closer look, but it may still be that deep.
                ceiling = ceiling.max(h);
                continue;
            }
            let c = ch.center();
            let v = (-sa.pt(&na, c) / la).min(-sb.pt(&nb, c) / lb);
            if v > best {
                best = v;
                best_p = c;
            }
            // A box's depth is at most its center's plus its half diagonal.
            let h = h.min(v + ch.size().length() * 0.5);
            if h > best + leaf && h > floor {
                nodes.push((ch, na, nb, n));
                heap.push(Key(-h, nodes.len() as u32 - 1));
            }
        }
    }
    (ceiling.max(best), best, best_p)
}

/// Whether `a` and `b` (moved by `off`) reach more than `tol / 2` into each other.
pub fn overlapping(a: &Body, b: &Body, off: Vec3, tol: f32) -> bool {
    deepest(a, b, off, tol, tol * 0.5).1 > tol * 0.5
}

/// The shared region of `a` and `b` (moved by `off`), if they reach more than
/// `tol / 2` into each other.
pub fn overlap(a: &Body, b: &Body, off: Vec3, tol: f32) -> Option<Overlap> {
    let (_, depth, at) = deepest(a, b, off, tol, f32::INFINITY);
    if !(depth > tol * 0.5) {
        return None;
    }
    let (mut volume, mut bounds) = shared_volume(a, b, off, tol);
    if bounds.is_empty() {
        (volume, bounds) = shared_near(a, b, off, tol, at, depth * 2.0);
    }
    Some(Overlap { thickness: depth * 2.0, deepest: at, volume, bounds: if bounds.is_empty() { Aabb::new(at, at) } else { bounds } })
}

/// Whether `b`, moved anywhere from `off` to `off + step`, never reaches more than
/// `tol / 20` into `a` (depth inside both). Strict on purpose: at a sharp edge a
/// shape can cut in several times deeper than the depth inside both, so a looser
/// limit lets a ball sink into a slot a little narrower than it. Only `true` is
/// certain: `false` means it does, or the search could not prove it does not.
/// One box search over the swept region; flat faces touching sideways settle in
/// thin slabs, so a box can be proven to slide along a wall in one go.
pub fn clear_sweep(a: &Body, b: &Body, off: Vec3, step: Vec3, tol: f32) -> bool {
    let swept = Aabb::new(b.bounds.min + off + step.min(Vec3::ZERO), b.bounds.max + off + step.max(Vec3::ZERO));
    let region = a.bounds.intersect(&swept);
    if region.is_empty() {
        return true;
    }
    let (la, lb) = (a.lip_in, b.lip_in);
    let mut sa = Side::new(a, Vec3::ZERO);
    let mut sb = Side::new(b, off);
    sb.sweep = step;
    let floor = tol * 0.05;
    let leaf = (tol * 0.025).max(1e-7);
    let mut stack = vec![(region, a.tape.clone(), b.tape.clone(), Vec3::NAN)];
    let mut seen = 0usize;
    while let Some((bx, ta, tb, pn)) = stack.pop() {
        seen += 1;
        if seen > MAX_BOXES / 8 || bx.size().max_element() <= leaf {
            return false;
        }
        let (cut, n) = cut_box(&mut sa, &ta, &mut sb, &tb, &bx, pn);
        for ch in cut {
            let (ia, na) = sa.iv(&ta, &ch);
            if !(-ia.lo / la > floor) {
                continue;
            }
            let (ib, nb) = sb.iv(&tb, &ch);
            if (-ia.lo / la).min(-ib.lo / lb) > floor {
                stack.push((ch, na, nb, n));
            }
        }
    }
    true
}

/// Volume and box of the region inside both: an octree down to about `tol`, whole
/// boxes where intervals prove it, 8 samples per smallest box elsewhere. With
/// cores to spare, the top of the tree is split out and its branches run on all.
fn shared_volume(a: &Body, b: &Body, off: Vec3, tol: f32) -> (f32, Aabb) {
    let bb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    let region = a.bounds.intersect(&bb);
    if region.is_empty() {
        return (0.0, Aabb::EMPTY);
    }
    // Leaf size: about tol, but no more than ~260k leaves over the region.
    // (A 128th: a keyboard's keys, white into black, took 12 s; the volume
    // and box are told to a few percent, which a 64th still is.)
    let leaf = tol.max(region.size().max_element() / 64.0);
    shared_volume_in(a, b, off, region, leaf)
}

/// The shared region of `a` and `b` near `at` (a point inside both), told
/// finer: for an overlap too thin for the whole-region count to see (a rod
/// through a wall seen in a big box), which read as "0 mm x 0 mm x 0 mm".
/// Grows the box around `at` while the region reaches its sides.
fn shared_near(a: &Body, b: &Body, off: Vec3, tol: f32, at: Vec3, thickness: f32) -> (f32, Aabb) {
    let bb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    let whole = a.bounds.intersect(&bb);
    let mut half = (thickness * 4.0).max(tol * 16.0);
    let mut best = (0.0, Aabb::EMPTY);
    for _ in 0..6 {
        let region = Aabb::new(at - Vec3::splat(half), at + Vec3::splat(half)).intersect(&whole);
        if region.is_empty() {
            break;
        }
        let leaf = tol.max(region.size().max_element() / 64.0);
        best = shared_volume_in(a, b, off, region, leaf);
        let reaches = !best.1.is_empty() && (0..3).any(|k| (best.1.min[k] <= region.min[k] + leaf && region.min[k] > whole.min[k]) || (best.1.max[k] >= region.max[k] - leaf && region.max[k] < whole.max[k]));
        if !reaches {
            break;
        }
        half *= 4.0;
    }
    best
}

fn shared_volume_in(a: &Body, b: &Body, off: Vec3, region: Aabb, leaf: f32) -> (f32, Aabb) {
    type Node = (Aabb, Rc<Tape>, Rc<Tape>);
    // One box: counted, dropped, or split (its eight halves go to `more`).
    #[allow(clippy::too_many_arguments)]
    fn visit(sa: &mut Side, sb: &mut Side, (bx, ta, tb): Node, leaf: f32, thin: glam::BVec3, vol: &mut f64, out: &mut Aabb, more: &mut Vec<Node>) {
        let (ia, na) = sa.iv(&ta, &bx);
        if ia.lo > 0.0 {
            return;
        }
        let (ib, nb) = sb.iv(&tb, &bx);
        if ib.lo > 0.0 {
            return;
        }
        if ia.hi < 0.0 && ib.hi < 0.0 {
            let s = bx.size();
            *vol += (s.x * s.y * s.z) as f64;
            *out = out.union(&bx);
            return;
        }
        if bx.size().max_element() <= leaf {
            let s = bx.size() * 0.25;
            let c = bx.center();
            // Across the region's thin sides (under two smallest boxes, so
            // hardly cut), a point inside stands for its whole eighth of the
            // box: the point alone told a 2 mm thin overlap as 1.5 mm. (Along
            // the other sides, the points alone, as always.)
            let grow = Vec3::select(thin, s, Vec3::ZERO);
            let mut n = 0;
            for i in 0..8 {
                let d = Vec3::new(if i & 1 == 0 { -s.x } else { s.x }, if i & 2 == 0 { -s.y } else { s.y }, if i & 4 == 0 { -s.z } else { s.z });
                let p = c + d;
                // (A side whose bounds prove the box inside is inside at every point.)
                if (ia.hi < 0.0 || sa.pt(&na, p) < 0.0) && (ib.hi < 0.0 || sb.pt(&nb, p) < 0.0) {
                    n += 1;
                    *out = out.union(&Aabb::new(p - grow, p + grow));
                }
            }
            let sz = bx.size();
            *vol += (sz.x * sz.y * sz.z) as f64 * n as f64 / 8.0;
            return;
        }
        split_cubic(&bx, &mut |ch| more.push((ch, na.clone(), nb.clone())));
    }
    let (mut sa, mut sb) = (Side::new(a, Vec3::ZERO), Side::new(b, off));
    let (mut vol, mut out) = (0.0f64, Aabb::EMPTY);
    let thin = region.size().cmplt(Vec3::splat(leaf * 2.0));
    // The top levels here, until there are enough branches to share out.
    let mut todo: Vec<Node> = vec![(region, a.tape.clone(), b.tape.clone())];
    let want = if crate::par::spare_cores() { 256 } else { 0 };
    while !todo.is_empty() && todo.len() < want {
        let mut next = Vec::new();
        for node in todo {
            visit(&mut sa, &mut sb, node, leaf, thin, &mut vol, &mut out, &mut next);
        }
        todo = next;
    }
    let parts = crate::par::par_map_init(
        &todo,
        || (Side::new(a, Vec3::ZERO), Side::new(b, off)),
        |(sa, sb), node| {
            let (mut vol, mut out) = (0.0f64, Aabb::EMPTY);
            let mut stack = vec![node.clone()];
            while let Some(n) = stack.pop() {
                visit(sa, sb, n, leaf, thin, &mut vol, &mut out, &mut stack);
            }
            (vol, out)
        },
    );
    for (v, o) in parts {
        vol += v;
        out = out.union(&o);
    }
    (vol as f32, out)
}

/// The shortest move of `b` along `dir` (a unit vector) that takes it out of `a`
/// (just touching, within `tol`), starting from `off`. Assumes the shapes come apart
/// once and stay apart along the way (true for most real placements).
pub fn separate_along(a: &Body, b: &Body, off: Vec3, dir: Vec3, tol: f32) -> f32 {
    if !overlapping(a, b, off, tol) {
        return 0.0;
    }
    separate_within(a, b, off, dir, tol, f32::INFINITY).unwrap_or(f32::INFINITY)
}

/// How far `b` may have to go along `dir` before the boxes no longer meet.
fn separate_reach(a: &Body, b: &Body, off: Vec3, dir: Vec3, tol: f32) -> f32 {
    let amax = a.bounds.corners().iter().map(|c| c.dot(dir)).fold(f32::NEG_INFINITY, f32::max);
    let bmin = b.bounds.corners().iter().map(|c| (*c + off).dot(dir)).fold(f32::INFINITY, f32::min);
    (amax - bmin).max(0.0) + tol
}

/// [`separate_along`] for shapes known to overlap at `off`, giving up (None) once
/// it is sure the move is longer than `most`.
fn separate_within(a: &Body, b: &Body, off: Vec3, dir: Vec3, tol: f32, most: f32) -> Option<f32> {
    // Far enough that the boxes no longer meet along dir.
    let mut hi = separate_reach(a, b, off, dir, tol);
    let mut lo = 0.0;
    // Check the limit first: past it is no use.
    if most < hi {
        if overlapping(a, b, off + dir * most, tol) {
            return None;
        }
        hi = most;
    }
    // Halving: each step asks whether they still overlap halfway. On several cores
    // with cores to spare, the next three steps' questions are asked at once (all seven that could come
    // up), which ends at the same answer in a third of the time.
    let stop = tol * 0.25;
    while hi - lo > stop {
        let levels = if crate::par::spare_cores() { 3 } else { 1 };
        // The midpoints the next `levels` steps could ask about.
        fn mids(lo: f32, hi: f32, stop: f32, levels: u32, out: &mut Vec<f32>) {
            if levels == 0 || hi - lo <= stop {
                return;
            }
            let m = 0.5 * (lo + hi);
            out.push(m);
            mids(m, hi, stop, levels - 1, out);
            mids(lo, m, stop, levels - 1, out);
        }
        let mut ms = Vec::new();
        mids(lo, hi, stop, levels, &mut ms);
        let over = crate::par::par_map(&ms, |&m| overlapping(a, b, off + dir * m, tol));
        for _ in 0..levels {
            if hi - lo <= stop {
                break;
            }
            let m = 0.5 * (lo + hi);
            let k = ms.iter().position(|&x| x.to_bits() == m.to_bits()).expect("asked ahead");
            if over[k] {
                lo = m;
            } else {
                hi = m;
            }
        }
    }
    // "Not overlapping" allows up to `tol` of overlap; go that much further so the
    // shapes end up just touching, not still sunk in (overshoots by at most tol).
    Some(hi + tol)
}

/// Ways apart, shortest first: the field's own push at the deepest point, then the
/// six axes (nearest that push first). A way more than twice as long as the best
/// one found is left out. `a` and `b` overlap at `off`.
pub fn push_options(a: &Body, b: &Body, off: Vec3, tol: f32, at: Vec3) -> Vec<(Vec3, f32)> {
    let eps = (tol * 0.05).max(1e-6);
    let mut pa = Probe::new(a, Vec3::ZERO);
    let mut pb = Probe::new(b, off);
    // Out of a, or into b reversed: whichever is shallower is the natural way out.
    let n = (pa.grad(at, eps) - pb.grad(at, eps)).normalize_or_zero();
    let mut dirs = vec![Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
    dirs.sort_by(|x, y| y.dot(n).total_cmp(&x.dot(n)));
    if n != Vec3::ZERO && dirs.iter().all(|d| d.dot(n) < 0.999) {
        dirs.insert(0, n);
    }
    let limit = |out: &[(Vec3, f32)]| out.iter().map(|x| x.1).fold(f32::INFINITY, f32::min) * 2.0 + tol;
    // Each way's search is cut short by the best found before it. With cores to
    // spare: the first way alone, then all the others at once, cut short by that
    // one; a way whose limit turns out different (a shorter way came before it,
    // and the limit matters for it) is searched again, so the answer is the same
    // as one at a time.
    let ahead: Vec<Option<(f32, Option<f32>)>> = if crate::par::spare_cores() && dirs.len() > 1 {
        let first = separate_within(a, b, off, dirs[0], tol, f32::INFINITY);
        let most = limit(&first.map(|t| (dirs[0], t)).into_iter().collect::<Vec<_>>());
        let rest = crate::par::par_map(&dirs[1..], |&d| (most, separate_within(a, b, off, d, tol, most)));
        std::iter::once(Some((f32::INFINITY, first))).chain(rest.into_iter().map(Some)).collect()
    } else {
        vec![None; dirs.len()]
    };
    let mut out: Vec<(Vec3, f32)> = Vec::new();
    for (d, pre) in dirs.into_iter().zip(ahead) {
        let most = limit(&out);
        let reach = separate_reach(a, b, off, d, tol);
        let found = match pre {
            Some((m, r)) if m.to_bits() == most.to_bits() || (m >= reach && most >= reach) => r,
            _ => separate_within(a, b, off, d, tol, most),
        };
        if let Some(t) = found {
            out.push((d, t));
        }
    }
    out.sort_by(|x, y| x.1.total_cmp(&y.1));
    out
}

/// Where a ray first meets a body's surface.
#[derive(Debug, Clone, Copy)]
pub struct Hit {
    /// Distance along the ray.
    pub t: f32,
    pub point: Vec3,
    /// Surface normal there (pointing out of the shape).
    pub normal: Vec3,
    /// The ray started inside the shape (t = 0).
    pub inside: bool,
}

/// The first hit of the ray `origin + t * dir` (dir: unit vector, 0 <= t <= max_t).
/// Steps by the field divided by its Lipschitz bound, so it never skips a surface
/// thicker than `tol`.
pub fn ray(b: &Body, origin: Vec3, dir: Vec3, max_t: f32, tol: f32) -> Option<Hit> {
    let (t0, t1) = ray_box(&b.bounds.expand(tol), origin, dir)?;
    let t1 = t1.min(max_t);
    if t0 > t1 {
        return None;
    }
    let eps = (tol * 0.05).max(1e-6);
    let mut p = Probe::new(b, Vec3::ZERO);
    let mut t = t0.max(0.0);
    let f0 = p.f(origin + dir * t);
    if t == 0.0 && f0 < 0.0 {
        let n = p.grad(origin, eps).normalize_or_zero();
        return Some(Hit { t: 0.0, point: origin, normal: n, inside: true });
    }
    let stop = (tol * 0.02).max(1e-7);
    let mut steps = 0;
    while t <= t1 && steps < 100_000 {
        let q = origin + dir * t;
        let f = p.f(q);
        if f <= stop {
            // Back up onto the surface (a tiny overshoot below zero).
            let n = p.grad(q, eps).normalize_or_zero();
            return Some(Hit { t, point: q, normal: n, inside: false });
        }
        t += (f / b.lip).max(stop * 0.5);
        steps += 1;
    }
    None
}

/// A quick slide for bumpy shapes (see `check::slide_placing`): rays along `dir`
/// from spots on `b`'s leading side (`b` moved by `off`), on a grid about two
/// tolerances apart (at most 48 a side), each to where it enters `a`. Returns how
/// far `b` can go before its first spot enters `a` (inner None: none does within
/// `max`). Rays step by the fields over their Lipschitz bounds and count a hit
/// only where they cross into the shape, so a face sliding past another
/// sideways does not stop them. Outer None: not decided this way (a spot starts
/// inside `a`, or a ray creeps along a surface too long): ask the exact search.
///
/// Proven only along the rays: something of `a` thinner than the spacing can
/// come between them, so the caller checks the end for overlap. The exact
/// search proves every point of the way clear, which near two bumpy surfaces
/// (whose intervals stay loose) splits boxes down to a fortieth of the
/// tolerance: a pebble scattered onto a heap of 45 bumpy stones took 0.2 s a
/// try that way.
pub fn slide_rays(a: &Body, b: &Body, off: Vec3, dir: Vec3, max: f32, tol: f32) -> Option<Option<f32>> {
    use crate::interval::Interval as I;
    let dir = dir.normalize_or_zero();
    if dir == Vec3::ZERO || !(tol > 0.0) {
        return None;
    }
    let mb = Aabb::new(b.bounds.min + off, b.bounds.max + off);
    if a.bounds.is_empty() || mb.is_empty() {
        return Some(None);
    }
    let reach = if max.is_finite() { max.max(0.0) } else { (a.bounds.union(&mb)).size().length() };
    let swept = mb.union(&Aabb::new(mb.min + dir * reach, mb.max + dir * reach)).expand(tol);
    let region = swept.intersect(&a.bounds.expand(tol));
    if region.is_empty() {
        return Some(None);
    }
    // `a` cut down to where the slide goes (a heap of stones: the few under it).
    let mut scratch = IntervalScratch::default();
    let iv = a.tape.eval_interval([I::new(region.min.x, region.max.x), I::new(region.min.y, region.max.y), I::new(region.min.z, region.max.z)], &mut scratch);
    if iv.lo > 0.0 {
        return Some(None);
    }
    let ta = a.tape.specialize(&scratch.choices).unwrap_or_else(|| (*a.tape).clone());
    let e1 = dir.any_orthonormal_vector();
    let e2 = dir.cross(e1);
    let corners = mb.corners();
    let span = |e: Vec3| corners.iter().map(|c| c.dot(e)).fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
    let ((u0, u1), (v0, v1), (s0, s1)) = (span(e1), span(e2), span(dir));
    let spacing = (tol * 2.0).max((u1 - u0).max(v1 - v0) / 48.0);
    let (nu, nv) = (((u1 - u0) / spacing).ceil() as usize + 1, ((v1 - v0) / spacing).ceil() as usize + 1);
    let step_u = (u1 - u0) / (nu - 1).max(1) as f32;
    let step_v = (v1 - v0) / (nv - 1).max(1) as f32;
    let min_step = tol * 0.05;
    let (la, lb) = (a.lip.max(1.0), b.lip.max(1.0));
    // The last spot before `f` turns negative between `lo` (outside) and `hi`.
    fn entry(f: &mut dyn FnMut(f32) -> f32, mut lo: f32, mut hi: f32) -> f32 {
        for _ in 0..10 {
            let m = 0.5 * (lo + hi);
            if f(m) < 0.0 {
                hi = m;
            } else {
                lo = m;
            }
        }
        lo
    }
    /// Along a ray from 0 to `len`: where `f` first turns negative (its last
    /// spot outside), None when it never does, Err when it starts inside or
    /// creeps too long.
    fn march(f: &mut dyn FnMut(f32) -> f32, len: f32, lip: f32, min_step: f32) -> Result<Option<f32>, ()> {
        let mut t = 0.0f32;
        let mut prev = 0.0f32;
        for k in 0..4000 {
            let v = f(t);
            if v < 0.0 {
                if k == 0 {
                    return Err(());
                }
                return Ok(Some(entry(f, prev, t)));
            }
            if t >= len {
                return Ok(None);
            }
            prev = t;
            t = (t + (v / lip).max(min_step)).min(len);
        }
        Err(())
    }
    let rows: Vec<usize> = (0..nv).collect();
    let found: Vec<Result<Option<f32>, ()>> = crate::par::par_map_init(&rows, || (Evaluator::new(&ta), Evaluator::new(&b.tape)), |(ea, eb), &j| {
        let mut best: Option<f32> = None;
        for i in 0..nu {
            let base = e1 * (u0 + step_u * i as f32) + e2 * (v0 + step_v * j as f32);
            // b's leading side here: from in front of it, back until inside b.
            let start = base + dir * (s1 + tol);
            let lead = match march(&mut |t| eb.eval(start - dir * t - off), s1 - s0 + 2.0 * tol, lb, min_step) {
                Ok(Some(t)) => start - dir * t,
                // The front starts inside b only past its box: cannot be.
                Ok(None) | Err(()) => continue,
            };
            match march(&mut |s| ea.eval(lead + dir * s), reach + tol, la, min_step)? {
                Some(s) => best = Some(best.map_or(s, |x: f32| x.min(s))),
                None => {}
            }
        }
        Ok(best)
    });
    let mut best: Option<f32> = None;
    for f in found {
        if let Some(s) = f.ok()? {
            best = Some(best.map_or(s, |x: f32| x.min(s)));
        }
    }
    Some(best.filter(|&s| s <= reach))
}

/// Entry and exit distances of a ray through a box.
pub fn ray_box(b: &Aabb, o: Vec3, d: Vec3) -> Option<(f32, f32)> {
    if b.is_empty() {
        return None;
    }
    let mut t0 = f32::NEG_INFINITY;
    let mut t1 = f32::INFINITY;
    for a in 0..3 {
        if d[a].abs() < 1e-12 {
            if o[a] < b.min[a] || o[a] > b.max[a] {
                return None;
            }
            continue;
        }
        let (x, y) = ((b.min[a] - o[a]) / d[a], (b.max[a] - o[a]) / d[a]);
        t0 = t0.max(x.min(y));
        t1 = t1.min(x.max(y));
    }
    (t0 <= t1 && t1 >= 0.0).then_some((t0.max(0.0), t1))
}

/// The surface point of `b` nearest `p`, and the signed distance to it (negative
/// when `p` is inside), within `tol`. A best-first search over boxes: the nearest
/// point of the shape's other side (inside, seen from outside, and the other way
/// round) is on its surface. It finds it even where the field's slope says
/// nothing (the middle of a box, the center of a ball). `None` for an empty shape.
pub fn closest(b: &Body, p: Vec3, tol: f32) -> Option<(Vec3, f32)> {
    if b.bounds.is_empty() {
        return None;
    }
    let mut pr = Probe::new(b, Vec3::ZERO);
    let mut side = Side::new(b, Vec3::ZERO);
    let fp = pr.f(p);
    let outside = fp >= 0.0;
    // The field never overstates distance by more than its bound on that side.
    let floor = fp.abs() / if outside { b.lip } else { b.lip_in };
    let leaf = (tol * 0.1).max(1e-7);
    let dist = |bx: &Aabb| (p.clamp(bx.min, bx.max) - p).length();
    let region = b.bounds.expand(tol);
    let mut best = f32::INFINITY;
    let mut best_x = Vec3::NAN;
    let consider = |x: Vec3, pr: &mut Probe, best: &mut f32, best_x: &mut Vec3| {
        // A point on the surface (or on the other side, whose segment to p crosses it).
        if let Some(s) = pr.project(x, tol) {
            let d = s.distance(p);
            if d < *best {
                *best = d;
                *best_x = s;
            }
        }
    };
    // Every box is at least `floor` away, so many tie (all of a ball, seen from its
    // center): among ties the newest goes first, diving to one spot instead of
    // widening everywhere (the second key counts down).
    let mut nodes = vec![(region, b.tape.clone())];
    let mut heap = BinaryHeap::new();
    heap.push(Key(dist(&region).max(floor), u32::MAX));
    let mut seen = 0usize;
    while let Some(Key(lo, k)) = heap.pop() {
        let i = u32::MAX - k;
        let eps = if best.is_finite() { leaf.max(best * 0.0025) } else { leaf };
        if lo >= best - eps || best <= floor + eps || seen > MAX_BOXES {
            break;
        }
        seen += 1;
        let (bx, tape) = nodes[i as usize].clone();
        if bx.size().max_element() <= leaf {
            consider(bx.center(), &mut pr, &mut best, &mut best_x);
            continue;
        }
        for ch in split2(&bx) {
            let (iv, t) = side.iv(&tape, &ch);
            // Only boxes that reach the other side can hold the nearest surface point.
            let reaches = if outside { iv.lo <= 0.0 } else { iv.hi >= 0.0 };
            let d = dist(&ch);
            if !reaches || d >= best - eps {
                continue;
            }
            let whole = if outside { iv.hi < 0.0 } else { iv.lo > 0.0 };
            if whole {
                // Wholly on the other side: no surface inside it, but the surface is
                // crossed on the way to it. Try from its nearest point.
                consider(p.clamp(ch.min, ch.max), &mut pr, &mut best, &mut best_x);
                continue;
            }
            nodes.push((ch, t));
            heap.push(Key(d.max(floor), u32::MAX - (nodes.len() as u32 - 1)));
        }
    }
    if !best.is_finite() {
        return None;
    }
    Some((best_x, if outside { best } else { -best }))
}

/// What two bodies are to each other, within a tolerance.
#[derive(Debug, Clone)]
pub enum Relation {
    /// They are apart: the gap is between `lower` and `upper` (equal when exact).
    Apart { gap: Gap },
    /// They touch: closer than the tolerance, or overlapping by less than it.
    Touching { gap: Gap, at: Vec3 },
    /// They reach into each other by more than the tolerance.
    Overlapping { overlap: Overlap, push: Vec<(Vec3, f32)> },
}

/// How `a` and `b` (moved by `off`) relate. `with_push`: also work out the
/// shortest moves that separate them (slower).
pub fn relate(a: &Body, b: &Body, off: Vec3, tol: f32, with_push: bool) -> Relation {
    relate_timed(a, b, off, tol, with_push).0
}

/// Seconds [`relate`] spent on each step: the gap, the deepest point, the shared
/// volume, and the ways apart.
pub type RelateTimes = [f64; 4];

/// [`relate`], and how long each of its steps took.
pub fn relate_timed(a: &Body, b: &Body, off: Vec3, tol: f32, with_push: bool) -> (Relation, RelateTimes) {
    relate_within(a, b, off, tol, with_push, f32::INFINITY)
}

/// [`relate_timed`], with gaps worked out exactly only up to `far` (more
/// than that is only said to be more: a gap no one reports).
pub fn relate_within(a: &Body, b: &Body, off: Vec3, tol: f32, with_push: bool, far: f32) -> (Relation, RelateTimes) {
    relate_within_if(a, b, off, tol, &|_| with_push, far)
}

/// [`relate_within`], with the ways apart worked out only for overlaps
/// `with_push` asks them for (not for a frame plainly set into a wall: the
/// ways apart were most of a windmill's check).
pub fn relate_within_if(a: &Body, b: &Body, off: Vec3, tol: f32, with_push: &(dyn Fn(&Overlap) -> bool + Sync), far: f32) -> (Relation, RelateTimes) {
    let mut times = [0.0; 4];
    let w = crate::Watch::start();
    let g = gap_with(a, b, off, tol, 0.0, far.max(tol * 2.0));
    times[0] = w.secs();
    if g.lower > tol {
        return (Relation::Apart { gap: g }, times);
    }
    let w = crate::Watch::start();
    let (_, depth, at) = deepest(a, b, off, tol, f32::INFINITY);
    times[1] = w.secs();
    if depth > tol * 0.5 {
        let w = crate::Watch::start();
        let (mut volume, mut bounds) = shared_volume(a, b, off, tol);
        if bounds.is_empty() {
            (volume, bounds) = shared_near(a, b, off, tol, at, depth * 2.0);
        }
        times[2] = w.secs();
        let ov = Overlap { thickness: depth * 2.0, deepest: at, volume, bounds: if bounds.is_empty() { Aabb::new(at, at) } else { bounds } };
        if ov.thickness > tol {
            let w = crate::Watch::start();
            let push = if with_push(&ov) { push_options(a, b, off, tol, ov.deepest) } else { Vec::new() };
            times[3] = w.secs();
            return (Relation::Overlapping { overlap: ov, push }, times);
        }
        return (Relation::Touching { gap: g, at: ov.deepest }, times);
    }
    if g.upper <= tol || (g.lower <= tol && !g.upper.is_finite()) {
        let at = if g.point_a.is_finite() { (g.point_a + g.point_b) * 0.5 } else { a.bounds.intersect(&b.bounds).center() };
        return (Relation::Touching { gap: g, at }, times);
    }
    (Relation::Apart { gap: g }, times)
}

/// "3 mm", "4.2 cm", "1.25 m", "0.035 mm": lengths as people say them.
pub fn fmt_len(m: f32) -> String {
    let a = m.abs();
    // Pick the unit after rounding, so 9.996 mm reads "1 cm", not "10 mm".
    let mm = (a * 10000.0).round() / 10.0;
    let cm = (a * 1000.0).round() / 10.0;
    let s = if a < 0.001 {
        format!("{} mm", trim(format!("{:.3}", a * 1000.0)))
    } else if mm < 10.0 {
        format!("{} mm", trim(format!("{:.1}", mm)))
    } else if cm < 100.0 {
        format!("{} cm", trim(format!("{:.1}", cm)))
    } else {
        format!("{} m", trim(format!("{:.2}", a)))
    };
    if m < 0.0 { format!("-{s}") } else { s }
}

/// "1.50" -> "1.5", "2.0" -> "2".
fn trim(s: String) -> String {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// A direction in words when it is an axis ("up", "+X"), else its numbers.
pub fn fmt_dir(d: Vec3) -> String {
    let named = [
        (Vec3::Y, "up"),
        (-Vec3::Y, "down"),
        (Vec3::X, "toward +X"),
        (-Vec3::X, "toward -X"),
        (Vec3::Z, "toward +Z (front)"),
        (-Vec3::Z, "toward -Z (back)"),
    ];
    for (v, s) in named {
        if d.dot(v) > 0.999 {
            return s.to_string();
        }
    }
    format!("along [{:.2}, {:.2}, {:.2}]", d.x, d.y, d.z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prim::Prim;

    fn sphere(r: f32, at: Vec3) -> Body {
        let s = Sdf::transform(at, [0.0; 3], Vec3::ONE, Sdf::Prim { prim: Prim::Sphere { r }, c: Vec3::ONE, m: 0 });
        Body::new("s".into(), "s".into(), None, &s, 0.01)
    }

    #[test]
    fn two_spheres_gap_is_exact() {
        let a = sphere(1.0, Vec3::ZERO);
        let b = sphere(0.5, Vec3::new(3.0, 0.0, 0.0));
        let g = gap(&a, &b, Vec3::ZERO, 1e-3);
        assert!(g.lower <= 1.5 && 1.5 - g.lower < 0.0075 && (g.upper - 1.5).abs() < 2e-3, "{g:?}");
        assert!((g.point_a - Vec3::X).length() < 1e-2, "{g:?}");
    }

    #[test]
    fn overlapping_spheres_report_thickness_and_push() {
        let a = sphere(1.0, Vec3::ZERO);
        let b = sphere(1.0, Vec3::new(1.8, 0.0, 0.0));
        let ov = overlap(&a, &b, Vec3::ZERO, 1e-3).expect("they overlap");
        assert!((ov.thickness - 0.2).abs() < 3e-3, "{ov:?}");
        let push = push_options(&a, &b, Vec3::ZERO, 1e-3, ov.deepest);
        assert!(push[0].0.dot(Vec3::X) > 0.99 && (push[0].1 - 0.2).abs() < 4e-3, "{push:?}");
    }

    fn cube(half: f32) -> Body {
        let s = Sdf::Prim { prim: Prim::Box { half: Vec3::splat(half), round: 0.0 }, c: Vec3::ONE, m: 0 };
        Body::new("c".into(), "c".into(), None, &s, 0.01)
    }

    #[test]
    fn closest_from_outside_inside_and_dead_center() {
        let c = cube(0.1);
        let (x, d) = closest(&c, Vec3::new(0.0, 0.0, 0.5), 1e-3).unwrap();
        assert!((d - 0.4).abs() < 1e-3 && (x.z - 0.1).abs() < 1e-3, "{x} {d}");
        let (x, d) = closest(&c, Vec3::new(0.05, 0.0, 0.0), 1e-3).unwrap();
        assert!((d + 0.05).abs() < 1e-3 && (x.x - 0.1).abs() < 1e-3, "{x} {d}");
        // The middle: every face is 10 cm away; any one will do.
        let (x, d) = closest(&c, Vec3::ZERO, 1e-3).unwrap();
        assert!((d + 0.1).abs() < 1e-3 && (x.abs().max_element() - 0.1).abs() < 1e-3, "{x} {d}");
        // A ball's center: all of it is equally near.
        let b = sphere(0.2, Vec3::new(1.0, 0.0, 0.0));
        let (x, d) = closest(&b, Vec3::new(1.0, 0.0, 0.0), 1e-3).unwrap();
        assert!((d + 0.2).abs() < 1e-3 && (x.distance(Vec3::X) - 0.2).abs() < 1e-3, "{x} {d}");
    }

    #[test]
    fn flat_faces_close_together_are_quick() {
        let bx = |size: Vec3, at: Vec3| {
            let s = Sdf::transform(at, [0.0; 3], Vec3::ONE, Sdf::Prim { prim: Prim::Box { half: size * 0.5, round: 0.0 }, c: Vec3::ONE, m: 0 });
            Body::new("b".into(), "b".into(), None, &s, 0.01)
        };
        let board = bx(Vec3::new(0.8, 0.025, 0.25), Vec3::new(1.0, 1.4, -1.775));
        let book = bx(Vec3::new(0.03, 0.22, 0.17), Vec3::new(0.88, 1.5235, -1.8));
        let t = std::time::Instant::now();
        let g = gap(&board, &book, Vec3::ZERO, 1e-3);
        assert!((g.upper - 0.001).abs() < 1e-4 && g.lower > 0.0008, "{g:?}");
        assert!(t.elapsed().as_millis() < 50, "{:?}", t.elapsed());
    }

    #[test]
    fn ray_hits_sphere() {
        let a = sphere(1.0, Vec3::new(0.0, 0.0, 5.0));
        let h = ray(&a, Vec3::ZERO, Vec3::Z, 100.0, 1e-3).unwrap();
        assert!((h.t - 4.0).abs() < 1e-3 && h.normal.dot(-Vec3::Z) > 0.99, "{h:?}");
    }
}
