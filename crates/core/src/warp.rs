//! Soft push and pull of a shape (`warp`): brushes that move, scale or swell
//! the surface inside a soft ball, like a sculptor's soft move and inflate
//! brushes.
//!
//! **The deformation.** Each brush has a middle, a radius (one, or one per
//! axis: an egg-shaped ball, turned by `turn`) and a weight `w` that is 1 in
//! the middle and fades to 0 at the edge with the "smootherstep" curve, so
//! the surface keeps its curvature where a brush starts. Brushes act one
//! after the other, each on what the ones before it made:
//!
//! - move: a point `q` goes to `q + by * w(q)`;
//! - scale: a point goes away from (or toward) the middle, by `by` (one
//!   factor, or one per brush axis) where `w` is 1, less toward the edge;
//! - swell: the surface moves out along its own normal by `by * w` meters
//!   (in, for a negative amount): a dent or hollow fills, a bump grows.
//!
//! **The field.** Move and scale say where each point goes. The field at a
//! point `p` must ask the shape where `p` came from: the inverse. Each brush
//! moves points along one line (move: along `by`; scale: along the line from
//! the middle), so finding where a point came from is a search along one
//! number, the weight `t` the point had: `t = w(p - t * by)` for a move. While
//! a brush does not fold space over (checked: see `fold`) that has exactly
//! one answer between 0 and 1, found by Newton steps kept inside a shrinking
//! bracket. The same steps every time: the same answer, bit for bit.
//!
//! **Safe distances.** The warped field is not an exact distance: stretched
//! space makes it change faster than distance does. `lipschitz` bounds how
//! much faster, from the brushes alone (their sizes against their radii), so
//! the sphere tracer, the simplifier and the searches step safely. Boxes of
//! points (interval evaluation) map through each brush conservatively: the
//! weight over a box is the weight at its middle give or take its slope times
//! the box's half size.

use glam::{Mat3, Vec3};

use crate::bounds::Aabb;
use crate::interval::Interval;

/// The steepest the weight curve gets: |d/ds (1 - smootherstep(s))| at s = 1/2.
const SLOPE: f32 = 1.875;
/// The most |s * d/ds| of the weight curve gets (at s = 0.6): how hard a
/// scale brush can pull its own weight around.
const SLOPE_S: f32 = 1.0368;
/// Above this the warp is treated as unbounded (folded space).
pub const MOST: f32 = 50.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Moves points by this much where the weight is 1.
    Move(Vec3),
    /// Scales away from the middle by this much (per brush axis) where the weight is 1.
    Scale(Vec3),
    /// Moves the surface out along its normal by this many meters where the weight is 1.
    Swell(f32),
}

/// One brush (see the module's notes).
#[derive(Clone, Debug, PartialEq)]
pub struct Brush {
    pub kind: Kind,
    pub center: Vec3,
    pub radius: Vec3,
    /// World to brush axes.
    pub rot: Mat3,
    /// How far from the middle it reaches (the largest radius).
    reach: f32,
    /// The steepest the weight gets, per meter.
    grad: f32,
    /// How close the brush comes to folding space over: below 1 it does not.
    pub fold: f32,
    /// Move and scale: how much faster than before the field can change after
    /// this brush. Swell: how much it adds.
    pub lip: f32,
    /// How much farther apart two points can end up after this brush (move
    /// and scale), or how far a swell reaches out (the amount when positive).
    pub stretch: f32,
}

impl Brush {
    pub fn new(kind: Kind, center: Vec3, radius: Vec3, rot: Mat3) -> Brush {
        let reach = radius.max_element();
        let rmin = radius.min_element();
        let grad = SLOPE / rmin;
        let (fold, lip, stretch) = match &kind {
            Kind::Move(v) => {
                // Along the move, the weight changes at most this fast (per
                // unit of `t`): space folds when that reaches 1.
                let k = SLOPE * ((rot * *v) / radius).length();
                let x = v.length() * grad;
                let lip = if k < 1.0 { (1.0 + x) / (1.0 - k) } else { MOST };
                (k, lip.min(MOST), 1.0 + x)
            }
            Kind::Scale(s) => {
                let e = *s - Vec3::ONE;
                let k = SLOPE_S * e.max_element().max(0.0);
                let smin = s.min_element().min(1.0);
                let ratio = reach / rmin;
                let worst = (0..3).map(|i| e[i].abs() / s[i].min(1.0)).fold(0.0, f32::max);
                let x = SLOPE_S * ratio * worst;
                let lip = if k < 1.0 && smin > 0.0 { (1.0 + x) / ((1.0 - k) * smin) } else { MOST };
                (k, lip.min(MOST), s.max_element().max(1.0) + SLOPE_S * ratio * e.abs().max_element())
            }
            // A swell steeper than this turns the field's slope around: the
            // surface folds into ridges and loose bubbles.
            Kind::Swell(a) => (a.abs() * grad, a.abs() * grad, a.max(0.0)),
        };
        Brush { kind, center, radius, rot, reach, grad, fold, lip, stretch }
    }

    /// Where `p` is in the brush's axes, divided by its radii (length 1 on the edge).
    #[inline]
    fn local(&self, p: Vec3) -> (Vec3, Vec3) {
        let u = self.rot * (p - self.center);
        (u, u / self.radius)
    }

    /// The weight at `p` (1 in the middle, 0 from the edge out).
    #[inline]
    pub fn weight(&self, p: Vec3) -> f32 {
        let (_, n) = self.local(p);
        let s2 = n.length_squared();
        if s2 >= 1.0 {
            return 0.0;
        }
        let s = s2.sqrt();
        1.0 - s * s * s * (10.0 + s * (6.0 * s - 15.0))
    }

    /// The weight and how it changes with `p` (world axes).
    #[inline]
    pub fn weight_grad(&self, p: Vec3) -> (f32, Vec3) {
        let (_, n) = self.local(p);
        let s2 = n.length_squared();
        if s2 >= 1.0 {
            return (0.0, Vec3::ZERO);
        }
        let s = s2.sqrt();
        let w = 1.0 - s * s * s * (10.0 + s * (6.0 * s - 15.0));
        // d/ds = -30 s^2 (1-s)^2; ds/du = n / (r s): no division by s.
        let g = n / self.radius * (-30.0 * s * (1.0 - s) * (1.0 - s));
        (w, self.rot.transpose() * g)
    }

    /// How far out it can reach around its middle, in the world (move: the
    /// ball and where it moves to).
    fn sweep(&self) -> (Vec3, f32) {
        match &self.kind {
            Kind::Move(v) => (self.center + *v * 0.5, self.reach + v.length() * 0.5),
            Kind::Scale(s) => (self.center, self.reach * s.max_element().max(1.0)),
            Kind::Swell(_) => (self.center, self.reach),
        }
    }

    /// Where the brush sends `q` (move and scale; a swell moves no points).
    pub fn forward(&self, q: Vec3) -> Vec3 {
        match &self.kind {
            Kind::Move(v) => q + *v * self.weight(q),
            Kind::Scale(s) => {
                let w = self.weight(q);
                if w == 0.0 {
                    return q;
                }
                let u = self.rot * (q - self.center);
                self.center + self.rot.transpose() * (u * (Vec3::ONE + (*s - Vec3::ONE) * w))
            }
            Kind::Swell(_) => q,
        }
    }

    /// How the brush stretches space at `q` (its Jacobian: column j is how the
    /// sent point moves as `q` moves along axis j).
    pub fn jacobian(&self, q: Vec3) -> Mat3 {
        match &self.kind {
            Kind::Move(v) => {
                let (_, g) = self.weight_grad(q);
                Mat3::IDENTITY + outer(*v, g)
            }
            Kind::Scale(s) => {
                let (w, g) = self.weight_grad(q);
                if w == 0.0 {
                    return Mat3::IDENTITY;
                }
                let e = *s - Vec3::ONE;
                let u = self.rot * (q - self.center);
                // In brush axes: diag(1 + e w) + (e u) (grad_u w)^T.
                let gu = self.rot * g;
                let local = Mat3::from_diagonal(Vec3::ONE + e * w) + outer(e * u, gu);
                self.rot.transpose() * local * self.rot
            }
            Kind::Swell(_) => Mat3::IDENTITY,
        }
    }

    /// The weight `t` the point that lands on `p` had (0 when nothing lands
    /// here from inside the brush): where `p` came from follows from it.
    fn solve(&self, p: Vec3) -> f32 {
        let (c, r) = self.sweep();
        if (p - c).length_squared() >= r * r {
            return 0.0;
        }
        match &self.kind {
            Kind::Move(v) => {
                let v = *v;
                newton(|t| {
                    let (w, g) = self.weight_grad(p - v * t);
                    (t - w, 1.0 + g.dot(v))
                })
            }
            Kind::Scale(s) => {
                let e = *s - Vec3::ONE;
                let u1 = self.rot * (p - self.center);
                newton(|t| {
                    let f = Vec3::ONE + e * t;
                    let u = u1 / f;
                    let n = u / self.radius;
                    let s2 = n.length_squared();
                    if s2 >= 1.0 {
                        return (t, 1.0);
                    }
                    let s = s2.sqrt();
                    let w = 1.0 - s * s * s * (10.0 + s * (6.0 * s - 15.0));
                    let gu = n / self.radius * (-30.0 * s * (1.0 - s) * (1.0 - s));
                    // du/dt = -u e / f.
                    (t - w, 1.0 + gu.dot(u * e / f))
                })
            }
            Kind::Swell(_) => 0.0,
        }
    }

    /// Where the point that lands on `p` came from.
    pub fn back(&self, p: Vec3) -> Vec3 {
        match &self.kind {
            Kind::Move(v) => {
                let t = self.solve(p);
                if t == 0.0 { p } else { p - *v * t }
            }
            Kind::Scale(s) => {
                let t = self.solve(p);
                if t == 0.0 {
                    return p;
                }
                let u = self.rot * (p - self.center);
                self.center + self.rot.transpose() * (u / (Vec3::ONE + (*s - Vec3::ONE) * t))
            }
            Kind::Swell(_) => p,
        }
    }

    /// The range of weights over a box of points (in the brush's input space).
    fn weight_range(&self, b: [Interval; 3]) -> Interval {
        let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
        let h = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius()).length();
        if (c - self.center).length() >= self.reach + h {
            return Interval::point(0.0);
        }
        let w = self.weight(c);
        let e = self.grad * h + 1e-6;
        Interval::new((w - e).max(0.0), (w + e).min(1.0))
    }

    /// A box holding where every point of the box `b` came from.
    fn back_interval(&self, b: [Interval; 3]) -> [Interval; 3] {
        if matches!(self.kind, Kind::Swell(_)) {
            return b;
        }
        if b.iter().any(|i| !i.is_finite()) {
            // Points far out are left where they are; inside, anywhere the brush reaches.
            return b;
        }
        let c = Vec3::new(b[0].mid(), b[1].mid(), b[2].mid());
        let h = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius()).length();
        let (sc, sr) = self.sweep();
        if (c - sc).length() >= sr + h {
            return b;
        }
        // The weight the points had: at the middle, give or take its slope
        // (the weight's own times how much the inverse stretches) over the box.
        let t = if self.fold < 1.0 {
            let tc = self.solve(c);
            let e = self.grad * self.lip * h + 1e-5;
            Interval::new((tc - e).max(0.0), (tc + e).min(1.0))
        } else {
            Interval::new(0.0, 1.0)
        };
        match &self.kind {
            Kind::Move(v) => [b[0] - t.scale(v.x), b[1] - t.scale(v.y), b[2] - t.scale(v.z)],
            Kind::Scale(s) => {
                // Into the brush's axes, divided by 1 + e t, and back.
                let lc = self.rot * (c - self.center);
                let hv = Vec3::new(b[0].radius(), b[1].radius(), b[2].radius());
                let lh = abs3(self.rot) * hv;
                let mut out = Vec3::ZERO;
                let mut mid = Vec3::ZERO;
                for i in 0..3 {
                    let u = Interval::new(lc[i] - lh[i], lc[i] + lh[i]);
                    let e = s[i] - 1.0;
                    let f = Interval::new(1.0 + e * t.lo, 1.0 + e * t.hi);
                    let f = Interval::new(f.lo.min(f.hi), f.lo.max(f.hi));
                    let q = u.div(f);
                    mid[i] = q.mid();
                    out[i] = q.radius();
                }
                let wc = self.center + self.rot.transpose() * mid;
                let wh = abs3(self.rot.transpose()) * out * 1.000_01 + Vec3::splat(1e-6);
                [Interval::new(wc.x - wh.x, wc.x + wh.x), Interval::new(wc.y - wh.y, wc.y + wh.y), Interval::new(wc.z - wh.z, wc.z + wh.z)]
            }
            Kind::Swell(_) => b,
        }
    }

    /// A box around where the box `b` goes.
    fn forward_box(&self, b: Aabb) -> Aabb {
        if b.is_empty() {
            return b;
        }
        let near = Aabb::new(self.center - Vec3::splat(self.reach), self.center + Vec3::splat(self.reach));
        if near.intersect(&b).is_empty() {
            return b;
        }
        match &self.kind {
            Kind::Move(v) => b.union(&Aabb::new(b.min + *v, b.max + *v)),
            Kind::Scale(s) => {
                let r = self.reach * s.max_element().max(1.0);
                b.union(&Aabb::new(self.center - Vec3::splat(r), self.center + Vec3::splat(r)))
            }
            Kind::Swell(a) => b.expand(a.max(0.0)),
        }
    }
}

fn outer(a: Vec3, b: Vec3) -> Mat3 {
    Mat3::from_cols(a * b.x, a * b.y, a * b.z)
}

fn abs3(m: Mat3) -> Mat3 {
    Mat3::from_cols(m.x_axis.abs(), m.y_axis.abs(), m.z_axis.abs())
}

/// The `t` in [0, 1] where `g(t)` (value, slope) is 0, for a `g` that rises
/// from at most 0 at t = 0 to at least 0 at t = 1: Newton steps inside a
/// bracket that halves when a step would leave it.
#[inline]
fn newton(g: impl Fn(f32) -> (f32, f32)) -> f32 {
    let (g0, _) = g(0.0);
    if g0 >= 0.0 {
        return 0.0;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    // One plain step first: the weight where the point is now.
    let mut t = (-g0).min(1.0);
    for _ in 0..40 {
        let (v, d) = g(t);
        if v == 0.0 {
            return t;
        }
        if v < 0.0 {
            lo = t;
        } else {
            hi = t;
        }
        if hi - lo <= 1e-7 || v.abs() <= 1e-7 {
            return t;
        }
        let n = t - v / d;
        t = if n > lo && n < hi && n.is_finite() { n } else { 0.5 * (lo + hi) };
    }
    t
}

/// The brushes of one `warp`, in the order they act.
#[derive(Clone, Debug, PartialEq)]
pub struct Warp {
    pub brushes: Vec<Brush>,
    /// The first brush that is a swell (none: `brushes.len()`).
    first_swell: usize,
}

impl Warp {
    pub fn new(brushes: Vec<Brush>) -> Warp {
        let first_swell = brushes.iter().position(|b| matches!(b.kind, Kind::Swell(_))).unwrap_or(brushes.len());
        Warp { brushes, first_swell }
    }

    pub fn moves_points(&self) -> bool {
        self.brushes.iter().any(|b| !matches!(b.kind, Kind::Swell(_)))
    }

    pub fn swells(&self) -> bool {
        self.first_swell < self.brushes.len()
    }

    /// The same warp without its swells (only where points go).
    pub fn without_swells(&self) -> Warp {
        Warp::new(self.brushes.iter().filter(|b| !matches!(b.kind, Kind::Swell(_))).cloned().collect())
    }

    /// Where the shape's own point `q` ends up.
    pub fn forward(&self, q: Vec3) -> Vec3 {
        self.brushes.iter().fold(q, |q, b| b.forward(q))
    }

    /// How a small arrow at the shape's own point `q` turns and stretches.
    pub fn jacobian(&self, q: Vec3) -> Mat3 {
        let mut m = Mat3::IDENTITY;
        let mut x = q;
        for b in &self.brushes {
            m = b.jacobian(x) * m;
            x = b.forward(x);
        }
        m
    }

    /// Where in the shape's own space the point `p` came from.
    pub fn back(&self, p: Vec3) -> Vec3 {
        self.brushes.iter().rev().fold(p, |p, b| b.back(p))
    }

    /// How far the swells move the surface out at the world point `p`
    /// (subtracted from the shape's distance).
    pub fn swell(&self, p: Vec3) -> f32 {
        let mut x = p;
        let mut s = 0.0;
        for b in self.brushes[self.first_swell..].iter().rev() {
            match b.kind {
                Kind::Swell(a) => s += a * b.weight(x),
                _ => x = b.back(x),
            }
        }
        s
    }

    /// `back` and `swell` at once.
    pub fn back_and_swell(&self, p: Vec3) -> (Vec3, f32) {
        let mut x = p;
        let mut s = 0.0;
        for b in self.brushes.iter().rev() {
            match b.kind {
                Kind::Swell(a) => s += a * b.weight(x),
                _ => x = b.back(x),
            }
        }
        (x, s)
    }

    /// `back`, and a world direction `n` (a surface normal) turned into the
    /// shape's own space (normals turn by the transposed stretch).
    pub fn back_normal(&self, p: Vec3, n: Vec3) -> (Vec3, Vec3) {
        let mut x = p;
        let mut n = n;
        for b in self.brushes.iter().rev() {
            if matches!(b.kind, Kind::Swell(_)) {
                continue;
            }
            x = b.back(x);
            n = (b.jacobian(x).transpose() * n).normalize_or(n);
        }
        (x, n)
    }

    /// A normal in the shape's own space at its point `q`, turned back into the world.
    pub fn normal_out(&self, q: Vec3, n: Vec3) -> Vec3 {
        (self.jacobian(q).inverse().transpose() * n).normalize_or(n)
    }

    /// `back` over a box of points.
    pub fn back_interval(&self, b: [Interval; 3]) -> [Interval; 3] {
        self.brushes.iter().rev().fold(b, |b, br| br.back_interval(b))
    }

    /// `swell` over a box of points: a range holding it.
    pub fn swell_interval(&self, b: [Interval; 3]) -> Interval {
        let mut x = b;
        let mut s = Interval::point(0.0);
        for br in self.brushes[self.first_swell..].iter().rev() {
            match br.kind {
                Kind::Swell(a) => s = s + br.weight_range(x).scale(a),
                _ => x = br.back_interval(x),
            }
        }
        s
    }

    /// A box around the warped shape, from a box around the shape.
    /// `stretch(reach)`: the shape's own `bounds::stretch`.
    pub fn forward_box(&self, b: Aabb, stretch: impl Fn(f32) -> f32) -> Aabb {
        self.brushes.iter().fold(b, |b, br| match br.kind {
            Kind::Swell(a) if a > 0.0 => br.forward_box(b).expand(a * (stretch(a) - 1.0).max(0.0)),
            _ => br.forward_box(b),
        })
    }

    /// How much faster than the shape's own (`child`) the warped field can change.
    /// Swells one after another add their slopes, but only where their balls
    /// overlap: a run of them adds, at most, the most any one ball and those
    /// overlapping it add (a ring of small swells round an eye adds a few,
    /// not all of them).
    pub fn lipschitz(&self, child: f32) -> f32 {
        let mut l = child;
        let mut i = 0;
        while i < self.brushes.len() {
            let b = &self.brushes[i];
            if !matches!(b.kind, Kind::Swell(_)) {
                l *= b.lip;
                i += 1;
                continue;
            }
            let end = self.brushes[i..].iter().position(|c| !matches!(c.kind, Kind::Swell(_))).map_or(self.brushes.len(), |k| i + k);
            let run = &self.brushes[i..end];
            let most = run
                .iter()
                .map(|b| run.iter().filter(|c| (c.center - b.center).length() < c.reach + b.reach).map(|c| c.lip).sum::<f32>())
                .fold(0.0, f32::max);
            l += most;
            i = end;
        }
        l.min(MOST * child.max(1.0))
    }

    /// How much farther the warped surface can be than its field reads (see
    /// `bounds::stretch`): the brushes' stretches times the shape's own.
    pub fn stretch(&self, child: impl Fn(f32) -> f32, reach: f32) -> f32 {
        let fwd: f32 = self.brushes.iter().filter(|b| !matches!(b.kind, Kind::Swell(_))).map(|b| b.stretch).product();
        let lip: f32 = self.brushes.iter().filter(|b| !matches!(b.kind, Kind::Swell(_))).map(|b| b.lip).product();
        let swell: f32 = self.brushes.iter().filter(|b| matches!(b.kind, Kind::Swell(_))).map(|b| 1.0 / (1.0 - b.fold.min(0.9))).product();
        (fwd * swell * child(reach * lip)).min(MOST)
    }

    /// Feeds what the warp does into a hash.
    pub(crate) fn digest_into(&self, h: &mut impl std::hash::Hasher) {
        for b in &self.brushes {
            let (tag, v) = match &b.kind {
                Kind::Move(v) => (1u8, *v),
                Kind::Scale(s) => (2, *s),
                Kind::Swell(a) => (3, Vec3::splat(*a)),
            };
            h.write_u8(tag);
            for x in v.to_array().into_iter().chain(b.center.to_array()).chain(b.radius.to_array()).chain(b.rot.to_cols_array()) {
                h.write_u32(x.to_bits());
            }
        }
    }

    /// What `inspect` says about it.
    pub fn report(&self) -> serde_json::Value {
        use serde_json::json;
        let round = |x: f32| (x as f64 * 1e5).round() / 1e5;
        let v3 = |v: Vec3| json!([round(v.x), round(v.y), round(v.z)]);
        let brushes: Vec<serde_json::Value> = self
            .brushes
            .iter()
            .map(|b| {
                let (kind, by) = match &b.kind {
                    Kind::Move(v) => ("move", v3(*v)),
                    Kind::Scale(s) => ("scale", v3(*s)),
                    Kind::Swell(a) => ("swell", json!(round(*a))),
                };
                json!({ "kind": kind, "at": v3(b.center), "radius": v3(b.radius), "by": by, "fold": round(b.fold) })
            })
            .collect();
        json!({ "brushes": brushes, "stretch": round(self.lipschitz(1.0)), "folds": self.brushes.iter().any(|b| b.fold >= 1.0) })
    }
}
